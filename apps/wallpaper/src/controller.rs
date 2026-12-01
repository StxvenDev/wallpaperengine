//! Coordina el escritorio, la biblioteca y una ventana de vista previa en el hilo de winit.

use crate::{
    engine::Engine,
    selection::{Choice, Command},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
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
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

const MONITOR_INTERVAL: Duration = Duration::from_secs(3);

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
    fn new(command: Command) -> Result<Self> {
        let mut app = Self {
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
            Command::Run(choice @ Choice::Preview(_)) => app.preview = Some(Engine::new(choice)?),
            Command::Run(choice) => {
                app.desktop = Some(Engine::new(choice.clone())?);
                app.active_choice = Some(choice);
            }
            Command::Library | Command::Background => {
                app.managed = true;
                app.show_on_start = matches!(command, Command::Library);
                app.load_catalog();
                if let Some(choice) = desktop_choice(&app.config) {
                    match Engine::new(choice.clone()) {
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

    fn load_catalog(&mut self) {
        let result = config_path().and_then(|path| {
            self.path = Some(path.clone());
            Config::load(&path)
        });
        match result {
            Ok(mut config) => {
                self.initial_message = missing_files(&config);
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
        if !self.managed && self.path.is_none() {
            self.load_catalog();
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

    fn apply(&mut self, events: &ActiveEventLoop, next: Config) -> Result<()> {
        let path = self
            .path
            .as_deref()
            .context("Falta la ruta de configuración de Windows")?;
        if let Some(message) = missing_files(&next) {
            bail!(message);
        }
        let previous_files = referenced_files(&self.config);
        let desired = desktop_choice(&next);
        let rebuild = self.desktop.is_none() || desired != self.active_choice;
        // Engine::new valida los medios de la escena que va a abrir.
        let playing: BTreeSet<&Path> = if rebuild {
            match &desired {
                Some(Choice::Assigned(map)) => map.values().map(PathBuf::as_path).collect(),
                Some(Choice::Span(path)) => BTreeSet::from([path.as_path()]),
                _ => BTreeSet::new(),
            }
        } else {
            BTreeSet::new()
        };
        for file in referenced_files(&next).difference(&previous_files) {
            if !playing.contains(file) {
                Playback::open(file)
                    .with_context(|| format!("No se pudo validar {}", file.display()))?;
            }
        }
        let mut candidate = if rebuild {
            desired.clone().map(Engine::new).transpose()?
        } else {
            None
        };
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
            save_preferences(&self.config, &next, path)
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
        }
        self.config = next;
        Ok(())
    }

    fn action(&mut self, events: &ActiveEventLoop, action: Action) {
        match action {
            Action::Apply(next) => {
                let result = self.apply(events, next).map_err(|e| format!("{e:#}"));
                if let Some(settings) = &mut self.settings {
                    settings.finish_apply(result);
                }
            }
            Action::Preview(file) => {
                let result = Engine::new(Choice::Preview(file)).and_then(|mut engine| {
                    configure_engine(&mut engine, &self.config)?;
                    engine.set_paused(self.manual_paused, Instant::now())?;
                    engine.sync(events)?;
                    self.preview = Some(engine);
                    Ok(())
                });
                if let Err(error) = result {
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

impl ApplicationHandler<TrayAction> for Controller {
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

    fn user_event(&mut self, events: &ActiveEventLoop, signal: TrayAction) {
        match signal {
            TrayAction::Exit => events.exit(),
            TrayAction::TogglePause => self.toggle_pause(events),
            TrayAction::Settings => {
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
    let mut app = Controller::new(command)?;
    let events = EventLoop::<TrayAction>::with_user_event().build()?;
    let proxy = events.create_proxy();
    if app.managed || app.desktop.is_some() {
        let tray_proxy = proxy.clone();
        app.tray = Some(Tray::new(move |action| {
            let _ = tray_proxy.send_event(action);
        })?);
    }
    if wallpaper_platform::console_available() {
        ctrlc::set_handler(move || {
            let _ = proxy.send_event(TrayAction::Exit);
        })?;
    }
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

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
