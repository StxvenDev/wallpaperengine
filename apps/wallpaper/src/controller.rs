//! Coordina el escritorio, la biblioteca y una ventana de vista previa en el hilo de winit.

use crate::{
    engine::{Engine, PreparedScene},
    selection::{Choice, Command},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use wallpaper_core::{Config, Layout, config_path};
use wallpaper_media::Playback;
use wallpaper_platform::{Tray, TrayAction};
use wallpaper_ui::{Action, Settings};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};

const MONITOR_INTERVAL: Duration = Duration::from_secs(3);

enum Event {
    Tray(TrayAction),
    Completed(Box<Completed>),
}

enum Job {
    Apply {
        choice: Option<Choice>,
        validate: BTreeSet<PathBuf>,
        previous: Config,
    },
    Preview(u64, PathBuf),
}

struct PreparedDesktop {
    scene: Option<PreparedScene>,
    missing: Vec<PathBuf>,
}

enum Completed {
    Apply(Result<PreparedDesktop>),
    Preview(u64, Result<PreparedScene>),
}

struct PendingApply {
    next: Config,
    desired: Option<Choice>,
    rebuild: bool,
}

fn start_worker(proxy: EventLoopProxy<Event>, latest: Arc<AtomicU64>) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let result = match job {
                Job::Preview(id, file) => {
                    if id != latest.load(Ordering::Relaxed) {
                        continue;
                    }
                    Completed::Preview(id, Engine::prepare(Choice::Preview(file)))
                }
                Job::Apply {
                    choice,
                    validate,
                    previous,
                } => Completed::Apply((|| {
                    for file in validate {
                        Playback::open(&file)
                            .with_context(|| format!("No se pudo validar {}", file.display()))?;
                    }
                    let (choice, missing) = available_scene(choice, &previous)?;
                    let scene = choice.map(Engine::prepare).transpose()?;
                    Ok(PreparedDesktop { scene, missing })
                })()),
            };
            if proxy
                .send_event(Event::Completed(Box::new(result)))
                .is_err()
            {
                break;
            }
        }
    });
    tx
}

// Omitir una asignación guardada solo del motor temporal. Las asignaciones nuevas
// siempre pasan por la apertura normal y un error impide guardar el cambio.
fn available_scene(
    choice: Option<Choice>,
    previous: &Config,
) -> Result<(Option<Choice>, Vec<PathBuf>)> {
    let Some(Choice::Assigned(mut map)) = choice else {
        return Ok((choice, Vec::new()));
    };
    let mut missing = Vec::new();
    map.retain(|id, path| {
        if previous.assignments.get(id) == Some(path) && !path.is_file() {
            missing.push(path.clone());
            false
        } else {
            true
        }
    });
    ensure!(
        !map.is_empty(),
        "Los archivos de los monitores no están disponibles. Conéctalos y pulsa Reintentar fondo."
    );
    Ok((Some(Choice::Assigned(map)), missing))
}

fn desired_scene(previous: &Config, next: &Config, active: Option<&Choice>) -> Option<Choice> {
    let desired = desktop_choice(next);
    if desired == desktop_choice(previous) {
        active.cloned().or(desired)
    } else {
        desired
    }
}

fn files_to_validate(
    previous: &Config,
    next: &Config,
    opening: Option<&Choice>,
) -> BTreeSet<PathBuf> {
    let mut files: BTreeSet<_> = referenced_files(next)
        .difference(&referenced_files(previous))
        .map(|p| p.to_path_buf())
        .collect();
    for (id, file) in &next.assignments {
        if previous.assignments.get(id) != Some(file) {
            files.insert(file.clone());
        }
    }
    if next.span != previous.span
        && let Some(file) = &next.span
    {
        files.insert(file.clone());
    }
    match opening {
        Some(Choice::Assigned(map)) => {
            for file in map.values() {
                files.remove(file);
            }
        }
        Some(Choice::Primary(file) | Choice::Span(file) | Choice::Preview(file)) => {
            files.remove(file);
        }
        None => (),
    }
    files
}

fn desktop_choice(config: &Config) -> Option<Choice> {
    match config.layout {
        Layout::Span => config.span.clone().map(Choice::Span),
        Layout::PerMonitor if !config.assignments.is_empty() => {
            Some(Choice::Assigned(config.assignments.clone()))
        }
        Layout::PerMonitor => None,
    }
}

fn referenced_files(config: &Config) -> BTreeSet<&Path> {
    config
        .library
        .iter()
        .chain(config.assignments.values())
        .chain(config.span.iter())
        .map(PathBuf::as_path)
        .collect()
}

fn missing_files(config: &Config) -> Option<String> {
    let missing: Vec<_> = referenced_files(config)
        .into_iter()
        .filter(|file| !file.is_file())
        .collect();
    if missing.is_empty() {
        return None;
    }
    let names = missing
        .iter()
        .take(3)
        .map(|file| file.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "Archivos no disponibles ({}): {names}. Puedes quitarlos o volver a conectarlos.",
        missing.len()
    ))
}

fn monitor_choices() -> Result<Vec<(String, String)>> {
    Ok(wallpaper_platform::enumerate_monitors()?
        .into_iter()
        .map(|m| {
            let name = if m.primary {
                format!("{} (principal)", m.name)
            } else {
                m.name
            };
            (m.id, name)
        })
        .collect())
}

struct Controller {
    jobs: mpsc::Sender<Job>,
    latest_preview: Arc<AtomicU64>,
    pending_apply: Option<PendingApply>,
    partial_scene: bool,
    managed: bool,
    tray: Option<Tray>,
    manual_paused: bool,
    active_choice: Option<Choice>,
    config: Config,
    path: Option<PathBuf>,
    desktop: Option<Engine>,
    preview: Option<Engine>,
    settings: Option<Settings>,
    show_on_start: bool,
    initial_message: Option<String>,
    refresh_monitors: Option<Instant>,
    initialized: bool,
    error: Option<anyhow::Error>,
}

impl Controller {
    fn new(
        command: Command,
        jobs: mpsc::Sender<Job>,
        latest_preview: Arc<AtomicU64>,
    ) -> Result<Self> {
        let mut app = Self {
            jobs,
            latest_preview,
            pending_apply: None,
            partial_scene: false,
            managed: false,
            tray: None,
            manual_paused: false,
            active_choice: None,
            config: Config::default(),
            path: None,
            desktop: None,
            preview: None,
            settings: None,
            show_on_start: false,
            initial_message: None,
            refresh_monitors: None,
            initialized: false,
            error: None,
        };
        match command {
            Command::Run(Choice::Preview(file)) => {
                app.load_catalog(false);
                app.queue_preview(file)?;
            }
            Command::Run(choice) => {
                app.load_catalog(false);
                app.desktop = Some(Engine::new(choice.clone())?);
                app.active_choice = Some(choice);
            }
            Command::Library | Command::Background => {
                app.managed = true;
                app.show_on_start = matches!(command, Command::Library);
                app.load_catalog(true);
                if let Some(choice) = desktop_choice(&app.config) {
                    let restore = available_scene(Some(choice.clone()), &app.config).and_then(
                        |(playable, missing)| {
                            app.partial_scene = !missing.is_empty();
                            Engine::new(playable.context("No hay un fondo para restaurar")?)
                        },
                    );
                    match restore {
                        Ok(engine) => {
                            app.active_choice = Some(choice);
                            app.desktop = Some(engine);
                        }
                        Err(error) => {
                            app.initial_message =
                                Some(format!("No se pudo restaurar el fondo: {error:#}"))
                        }
                    }
                }
                app.show_on_start |= app.initial_message.is_some() || app.desktop.is_none();
            }
            Command::Help | Command::Monitors => {
                bail!("El comando informativo no utiliza la ventana de escritorio")
            }
        }
        Ok(app)
    }

    fn load_catalog(&mut self, check_files: bool) {
        let result = config_path().and_then(|path| {
            self.path = Some(path.clone());
            Config::load(&path)
        });
        match result {
            Ok(mut config) => {
                if check_files {
                    self.initial_message = missing_files(&config);
                }
                let assigned: Vec<_> = config
                    .assignments
                    .values()
                    .chain(config.span.iter())
                    .cloned()
                    .collect();
                for file in assigned {
                    config.add(file);
                }
                self.config = config;
            }
            Err(error) => {
                self.initial_message = Some(format!(
                    "No se pudo cargar la configuración: {error:#}. Se muestran valores iniciales. Aplicar cambios guardará una configuración nueva."
                ))
            }
        }
    }

    fn show_settings(&mut self, events: &ActiveEventLoop) -> Result<()> {
        if let Some(settings) = &self.settings {
            settings.window.set_visible(true);
            settings.window.focus_window();
            return Ok(());
        }
        let monitors = monitor_choices();
        let attributes = Window::default_attributes()
            .with_visible(false)
            .with_title("Wallpaper Engine · Biblioteca")
            .with_inner_size(LogicalSize::new(850.0, 610.0))
            .with_min_inner_size(LogicalSize::new(360.0, 350.0));
        let window = Arc::new(events.create_window(attributes)?);
        let (list, warning) = match monitors {
            Ok(list) => (list, None),
            Err(error) => (
                vec![],
                Some(format!("No se pudieron enumerar las pantallas: {error:#}")),
            ),
        };
        let mut settings =
            pollster::block_on(Settings::new(window.clone(), self.config.clone(), list))?;
        settings.set_retry_allowed(self.needs_retry());
        if let Some(pending) = &self.pending_apply {
            settings.resume_apply(pending.next.clone());
        }
        if let Some(warning) = self.initial_message.take().or(warning) {
            settings.set_status(warning);
        }
        window.set_visible(true);
        window.request_redraw();
        self.settings = Some(settings);
        self.refresh_monitors = Some(Instant::now() + MONITOR_INTERVAL);
        Ok(())
    }

    fn report(&mut self, events: &ActiveEventLoop, error: anyhow::Error) {
        if self.managed || self.settings.is_some() {
            eprintln!("{error:#}");
            match self.show_settings(events) {
                Ok(()) => {
                    if let Some(settings) = &mut self.settings {
                        settings.set_status(format!("{error:#}"));
                    }
                    return;
                }
                Err(ui_error) => {
                    self.error = Some(
                        ui_error
                            .context(format!("{error:#}. Tampoco se pudieron abrir los ajustes")),
                    )
                }
            }
        } else {
            self.error = Some(error);
        }
        events.exit();
    }

    fn needs_retry(&self) -> bool {
        if self.partial_scene {
            return true;
        }
        let expected = self.active_choice.is_some()
            || match self.config.layout {
                Layout::Span => self.config.span.is_some(),
                Layout::PerMonitor => !self.config.assignments.is_empty(),
            };
        expected
            && self
                .desktop
                .as_ref()
                .is_none_or(|engine| !engine.is_ready())
    }

    fn queue_preview(&mut self, file: PathBuf) -> Result<()> {
        let id = self.latest_preview.fetch_add(1, Ordering::Relaxed) + 1;
        self.jobs
            .send(Job::Preview(id, file))
            .map_err(|_| anyhow::anyhow!("El lector de medios se cerró"))
    }

    fn queue_apply(&mut self, next: Config) -> Result<()> {
        ensure!(
            self.pending_apply.is_none(),
            "Ya hay una configuración en preparación"
        );
        let desired = desired_scene(&self.config, &next, self.active_choice.as_ref());
        let retry = self.needs_retry() && next == self.config;
        let rebuild = desired != self.active_choice
            || (desired.is_some() && (self.desktop.is_none() || retry));
        let choice = if rebuild { desired.clone() } else { None };
        let validate = files_to_validate(&self.config, &next, choice.as_ref());
        self.jobs
            .send(Job::Apply {
                choice,
                validate,
                previous: self.config.clone(),
            })
            .map_err(|_| anyhow::anyhow!("El lector de medios se cerró"))?;
        self.pending_apply = Some(PendingApply {
            next,
            desired,
            rebuild,
        });
        Ok(())
    }

    fn commit_apply(
        &mut self,
        events: &ActiveEventLoop,
        pending: PendingApply,
        prepared: PreparedDesktop,
    ) -> Result<()> {
        let PendingApply {
            next,
            desired,
            rebuild,
        } = pending;
        let path = self
            .path
            .as_deref()
            .context("Falta la ruta de configuración de Windows")?;
        let mut candidate = prepared.scene.map(Engine::from_prepared).transpose()?;
        if let Some(engine) = &mut candidate {
            configure_engine(engine, &next)?;
            engine.set_paused(self.manual_paused, Instant::now())?;
            engine.sync(events)?;
            ensure!(
                engine.is_ready(),
                "Explorer aún no está listo. Vuelve a aplicar los cambios cuando se recupere el escritorio."
            );
        }
        // Un fallo al guardar descarta solo el candidato. La escena anterior sigue siendo propiedad del controlador.
        let changed = self.config != next;
        let outcome = (|| -> Result<()> {
            if changed {
                for engine in self
                    .desktop
                    .as_mut()
                    .filter(|_| !rebuild)
                    .into_iter()
                    .chain(self.preview.as_mut())
                {
                    configure_engine(engine, &next)?;
                }
            }
            if changed {
                save_preferences(&self.config, &next, path)?;
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            for engine in self.desktop.iter_mut().chain(self.preview.iter_mut()) {
                configure_engine(engine, &self.config).context(format!(
                    "No se pudieron restaurar los ajustes tras el error: {error:#}"
                ))?;
            }
            return Err(error);
        }
        if rebuild {
            self.desktop = candidate;
            self.active_choice = desired;
            self.partial_scene = !prepared.missing.is_empty();
        }
        self.config = next;
        Ok(())
    }

    fn action(&mut self, events: &ActiveEventLoop, action: Action) {
        match action {
            Action::Apply(next) => {
                if let Err(error) = self.queue_apply(next)
                    && let Some(settings) = &mut self.settings
                {
                    settings.finish_apply(Err(format!("{error:#}")));
                }
            }
            Action::Preview(file) => {
                if let Err(error) = self.queue_preview(file) {
                    self.report(events, error);
                }
            }
        }
    }

    fn completed(&mut self, events: &ActiveEventLoop, completed: Completed) {
        match completed {
            Completed::Apply(result) => {
                let Some(pending) = self.pending_apply.take() else {
                    return;
                };
                let result = result
                    .and_then(|prepared| self.commit_apply(events, pending, prepared))
                    .map_err(|e| format!("{e:#}"));
                let partial = result.is_ok() && self.partial_scene;
                if let Some(settings) = &mut self.settings {
                    settings.finish_apply(result);
                    if partial {
                        settings.set_status("Hay fondos de monitor sin conexión. Puedes reintentarlo cuando vuelvan.");
                    }
                } else if let Err(message) = result {
                    self.initial_message = Some(message);
                }
            }
            Completed::Preview(id, result) => {
                if id != self.latest_preview.load(Ordering::Relaxed) {
                    return;
                }
                let open = result
                    .and_then(Engine::from_prepared)
                    .and_then(|mut engine| {
                        configure_engine(&mut engine, &self.config)?;
                        engine.set_paused(self.manual_paused, Instant::now())?;
                        engine.sync(events)?;
                        self.preview = Some(engine);
                        Ok(())
                    });
                if let Err(error) = open {
                    self.report(events, error);
                }
            }
        }
    }

    fn exit_if_idle(&self, events: &ActiveEventLoop) {
        if !self.managed
            && self.desktop.is_none()
            && self.preview.is_none()
            && self.settings.is_none()
        {
            events.exit();
        }
    }

    fn toggle_pause(&mut self, events: &ActiveEventLoop) {
        self.manual_paused = !self.manual_paused;
        if let Some(tray) = &mut self.tray {
            tray.set_paused(self.manual_paused);
        }
        let now = Instant::now();
        for is_preview in [false, true] {
            let slot = if is_preview {
                &mut self.preview
            } else {
                &mut self.desktop
            };
            if let Some(engine) = slot
                && let Err(error) = engine.set_paused(self.manual_paused, now)
            {
                *slot = None;
                self.report(events, error);
            }
        }
    }
}

fn configure_engine(engine: &mut Engine, config: &Config) -> Result<()> {
    engine.set_limits(config.fps, config.quality)?;
    engine.set_auto_pause(config.pause_fullscreen, config.low_battery)
}

/// Mantiene el acceso directo de Windows de acuerdo con el último JSON guardado.
fn save_preferences(previous: &Config, next: &Config, path: &Path) -> Result<()> {
    let changed = previous.autostart != next.autostart;
    if changed {
        wallpaper_platform::set_autostart(next.autostart)?;
    }
    if let Err(error) = next.save(path) {
        if changed && let Err(rollback) = wallpaper_platform::set_autostart(previous.autostart) {
            return Err(error.context(format!(
                "Tampoco se pudo restaurar el ajuste de Inicio: {rollback:#}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

impl ApplicationHandler<Event> for Controller {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        if self.show_on_start
            && let Err(error) = self.show_settings(events)
        {
            self.error = Some(error);
            events.exit();
            return;
        }
        for is_preview in [false, true] {
            let slot = if is_preview {
                &mut self.preview
            } else {
                &mut self.desktop
            };
            if let Some(engine) = slot
                && let Err(error) =
                    configure_engine(engine, &self.config).and_then(|()| engine.sync(events))
            {
                *slot = None;
                self.report(events, error);
                return;
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, signal: Event) {
        match signal {
            Event::Completed(done) => self.completed(events, *done),
            Event::Tray(TrayAction::Exit) => events.exit(),
            Event::Tray(TrayAction::TogglePause) => self.toggle_pause(events),
            Event::Tray(TrayAction::Settings) => {
                if let Err(error) = self.show_settings(events) {
                    eprintln!("No se pudieron abrir los ajustes: {error:#}");
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(settings) = self.settings.as_mut().filter(|s| s.window.id() == id) {
            match event {
                WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                    self.settings = None;
                    self.refresh_monitors = None;
                    self.exit_if_idle(events);
                }
                WindowEvent::RedrawRequested => match settings.draw() {
                    Ok(actions) => {
                        for action in actions {
                            self.action(events, action);
                        }
                    }
                    Err(error) => {
                        // Un error de presentación persistente no debe recrear una ventana rota en cada repaint.
                        self.settings = None;
                        self.refresh_monitors = None;
                        eprintln!("No se pudieron dibujar los ajustes: {error:#}");
                        if self.tray.is_none() && self.desktop.is_none() && self.preview.is_none() {
                            self.error = Some(error);
                            events.exit();
                        }
                    }
                },
                _ => settings.event(&event),
            }
            return;
        }
        for is_preview in [true, false] {
            let slot = if is_preview {
                &mut self.preview
            } else {
                &mut self.desktop
            };
            if let Some(engine) = slot {
                match engine.window_event(id, &event) {
                    Ok(true) => {
                        if is_preview {
                            self.latest_preview.fetch_add(1, Ordering::Relaxed);
                        }
                        *slot = None;
                        if !is_preview && !self.managed {
                            events.exit();
                        } else {
                            self.exit_if_idle(events);
                        }
                        return;
                    }
                    Err(error) => {
                        *slot = None;
                        self.report(events, error);
                        return;
                    }
                    Ok(false) => (),
                }
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if !self.initialized {
            return;
        }
        let now = Instant::now();
        for is_preview in [false, true] {
            let slot = if is_preview {
                &mut self.preview
            } else {
                &mut self.desktop
            };
            if let Some(engine) = slot
                && let Err(error) = engine.tick(events, now)
            {
                *slot = None;
                self.report(events, error);
            }
        }
        if self
            .refresh_monitors
            .is_some_and(|deadline| now >= deadline)
        {
            if let Some(settings) = &mut self.settings
                && let Ok(list) = monitor_choices()
            {
                settings.set_monitors(list);
            }
            self.refresh_monitors = Some(now + MONITOR_INTERVAL);
        }
        let retry = self.needs_retry();
        if let Some(settings) = &mut self.settings {
            settings.set_retry_allowed(retry);
        }
        let deadline = self
            .desktop
            .iter()
            .chain(self.preview.iter())
            .filter_map(Engine::deadline)
            .chain(self.refresh_monitors)
            .min();
        events.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn run(command: Command) -> Result<()> {
    let events = EventLoop::<Event>::with_user_event().build()?;
    let proxy = events.create_proxy();
    let latest = Arc::new(AtomicU64::new(0));
    let jobs = start_worker(proxy.clone(), latest.clone());
    let mut app = Controller::new(command, jobs, latest)?;
    if app.managed || app.desktop.is_some() {
        let tray_proxy = proxy.clone();
        app.tray = Some(Tray::new(move |action| {
            let _ = tray_proxy.send_event(Event::Tray(action));
        })?);
    }
    if wallpaper_platform::console_available() {
        ctrlc::set_handler(move || {
            let _ = proxy.send_event(Event::Tray(TrayAction::Exit));
        })?;
    }
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_edits_keep_a_cli_scene_until_the_user_changes_the_assignment() {
        let saved = Config {
            span: Some("saved.png".into()),
            layout: Layout::Span,
            ..Config::default()
        };
        let cli = Choice::Primary("cli.mp4".into());
        let mut edited = saved.clone();
        edited.fps = 22;
        assert_eq!(
            desired_scene(&saved, &edited, Some(&cli)),
            Some(cli.clone())
        );
        edited.span = Some("changed.gif".into());
        assert_eq!(
            desired_scene(&saved, &edited, Some(&cli)),
            Some(Choice::Span("changed.gif".into()))
        );
        assert_eq!(
            desired_scene(&saved, &saved, None),
            Some(Choice::Span("saved.png".into()))
        );
    }

    #[test]
    fn validates_only_new_media_and_reassignments_and_opens_scene_files_once() {
        let mut previous = Config::default();
        previous.add("offline.jpg".into());
        previous.add("existing.gif".into());
        let mut next = previous.clone();
        next.quality = 50;
        assert!(files_to_validate(&previous, &next, None).is_empty());
        next.assignments.insert("A".into(), "existing.gif".into());
        next.add("new.png".into());
        assert_eq!(
            files_to_validate(&previous, &next, None),
            BTreeSet::from(["existing.gif".into(), "new.png".into()])
        );
        assert_eq!(
            files_to_validate(&previous, &next, desktop_choice(&next).as_ref()),
            BTreeSet::from(["new.png".into()])
        );
    }

    #[test]
    fn partial_restore_keeps_saved_paths_and_passes_new_assignments_to_the_decoder() -> Result<()> {
        let online = std::env::current_exe()?;
        let offline = online.with_extension("absent-wallpaper");
        let mut saved = Config::default();
        saved.assignments.insert("A".into(), online.clone());
        saved.assignments.insert("B".into(), offline.clone());
        let (choice, skipped) = available_scene(desktop_choice(&saved), &saved)?;
        assert_eq!(skipped, vec![offline.clone()]);
        let Some(Choice::Assigned(playable)) = choice else {
            bail!("Falta escena parcial");
        };
        assert_eq!(playable.len(), 1);
        assert_eq!(playable.get("A"), Some(&online));
        assert_eq!(saved.assignments.get("B"), Some(&offline));
        let mut edited = saved.clone();
        edited.assignments.insert("C".into(), offline.clone());
        let (choice, _) = available_scene(desktop_choice(&edited), &saved)?;
        let Some(Choice::Assigned(playable)) = choice else {
            bail!("Falta escena editada");
        };
        assert_eq!(playable.get("C"), Some(&offline));
        Ok(())
    }

    #[test]
    fn restoration_respects_the_active_layout_and_an_empty_assignment() {
        let mut config = Config::default();
        config
            .assignments
            .insert("display".into(), "local.png".into());
        config.span = Some("wide.gif".into());
        assert_eq!(
            desktop_choice(&config),
            Some(Choice::Assigned(config.assignments.clone()))
        );
        config.layout = Layout::Span;
        assert_eq!(
            desktop_choice(&config),
            Some(Choice::Span("wide.gif".into()))
        );
        config.span = None;
        assert_eq!(desktop_choice(&config), None);
    }

    #[test]
    fn missing_report_includes_each_unavailable_asset_once() -> Result<()> {
        let present = std::env::current_exe()?;
        let missing = present.with_extension("missing-wallpaper-fixture");
        let mut config = Config::default();
        config.add(present);
        assert!(missing_files(&config).is_none());
        config.add(missing.clone());
        config.assignments.insert("display".into(), missing.clone());
        config.span = Some(missing.clone());
        let message = missing_files(&config).context("Falta el diagnóstico de archivo")?;
        assert_eq!(
            message.matches(missing.to_string_lossy().as_ref()).count(),
            1
        );
        assert!(message.contains("(1)"));
        Ok(())
    }
}
