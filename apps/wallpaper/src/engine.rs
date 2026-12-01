mod pacing;
use self::pacing::{FramePixels, FrameSchedule};
use crate::selection::Choice;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};
use wallpaper_media::Playback;
use wallpaper_platform::{
    DesktopGeometry, DesktopHost, DesktopMonitor, PlatformError, SystemActivity, system_activity,
    window_alive,
};
use wallpaper_render::{FrameStatus, Renderer, Viewport};
use winit::{
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::ActiveEventLoop,
    platform::windows::WindowAttributesExtWindows,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowId},
};

const HOST_CHECK: Duration = Duration::from_secs(2);
const STARTUP_WAIT: Duration = Duration::from_secs(12);

enum Layout {
    Preview,
    Primary,
    Span,
    Assigned(BTreeMap<String, usize>),
}

#[derive(Clone)]
struct Target {
    id: Option<String>,
    track: usize,
    bounds: Option<DesktopGeometry>,
    viewport: Option<Viewport>,
}

#[derive(Default)]
struct PausePolicy {
    manual: bool,
    fullscreen: bool,
    battery_threshold: Option<u8>,
    activity: SystemActivity,
}

impl PausePolicy {
    fn blocks_animation(&self, target: &Target) -> bool {
        target.bounds.is_some_and(|bounds| {
            self.activity.low_battery(self.battery_threshold)
                || (self.fullscreen && self.activity.covers(bounds))
        })
    }

    fn pauses_track<'a>(
        &self,
        track: usize,
        mut outputs: impl Iterator<Item = &'a Target>,
    ) -> bool {
        self.manual || !outputs.any(|out| out.track == track && !self.blocks_animation(out))
    }
}

impl Layout {
    fn targets(&self, monitors: &[DesktopMonitor]) -> Result<Vec<Target>> {
        if matches!(self, Self::Preview) {
            return Ok(vec![Target {
                id: None,
                track: 0,
                bounds: None,
                viewport: None,
            }]);
        }
        let canvas = if matches!(self, Self::Span) {
            canvas_bounds(monitors)?
        } else {
            None
        };
        let mut targets = Vec::new();
        for monitor in monitors {
            let track = match self {
                Self::Primary if monitor.primary => 0,
                Self::Span => 0,
                Self::Assigned(ids) => match ids.get(&monitor.id) {
                    Some(&track) => track,
                    None => continue,
                },
                _ => continue,
            };
            let b = monitor.bounds;
            let viewport = canvas.map(|c| Viewport {
                canvas: (c.width, c.height),
                origin: (
                    (i64::from(b.x) - i64::from(c.x)) as u32,
                    (i64::from(b.y) - i64::from(c.y)) as u32,
                ),
                extent: (b.width, b.height),
            });
            targets.push(Target {
                id: Some(monitor.id.clone()),
                track,
                bounds: Some(b),
                viewport,
            });
        }
        Ok(targets)
    }
}

fn canvas_bounds(monitors: &[DesktopMonitor]) -> Result<Option<DesktopGeometry>> {
    let Some(first) = monitors.first() else {
        return Ok(None);
    };
    let (mut left, mut top) = (first.bounds.x, first.bounds.y);
    let (mut right, mut bottom) = (i64::from(left), i64::from(top));
    for m in monitors {
        let b = m.bounds;
        left = left.min(b.x);
        top = top.min(b.y);
        right = right.max(i64::from(b.x) + i64::from(b.width));
        bottom = bottom.max(i64::from(b.y) + i64::from(b.height));
    }
    Ok(Some(DesktopGeometry {
        x: left,
        y: top,
        width: u32::try_from(right - i64::from(left))
            .context("El ancho del escritorio excede u32")?,
        height: u32::try_from(bottom - i64::from(top))
            .context("El alto del escritorio excede u32")?,
    }))
}

struct Output {
    renderer: Renderer,
    window: Arc<Window>,
    hwnd: isize,
    target: Target,
    host: Option<DesktopHost>,
    schedule: FrameSchedule,
    needs_upload: bool,
    auto_blocked: bool,
}

impl Output {
    fn open(
        events: &ActiveEventLoop,
        target: Target,
        host: Option<DesktopHost>,
        playback: &Playback,
        quality: u32,
    ) -> Result<Self> {
        let desktop = host.is_some();
        let size = target.bounds.map_or(PhysicalSize::new(960, 540), |b| {
            PhysicalSize::new(b.width, b.height)
        });
        let attrs = Window::default_attributes()
            .with_title("Wallpaper Engine")
            .with_visible(false)
            .with_inner_size(size)
            .with_active(!desktop)
            .with_decorations(!desktop)
            .with_skip_taskbar(desktop);
        let window = Arc::new(match host {
            Some(host) => host.with_dpi_context(|| events.create_window(attrs))??,
            None => events.create_window(attrs)?,
        });
        let RawWindowHandle::Win32(raw) = window.window_handle()?.as_raw() else {
            bail!("La ventana no tiene identificador Win32");
        };
        let hwnd = raw.hwnd.get();
        if let (Some(host), Some(bounds)) = (host, target.bounds) {
            // SAFETY: la ventana winit vive en este hilo y conserva el HWND.
            unsafe { host.attach_at(hwnd, bounds)? };
        }
        let mut renderer = match pollster::block_on(Renderer::new_with_quality(
            window.clone(),
            playback.current_frame(),
            quality,
        )) {
            Ok(renderer) => renderer,
            Err(_) if host.is_some_and(|h| !h.is_attached(hwnd)) => {
                return Err(PlatformError::HostUnavailable.into());
            }
            Err(error) => return Err(error.context("No se pudo abrir la superficie gráfica")),
        };
        renderer.set_viewport(target.viewport);
        if !desktop {
            window.set_visible(true);
        }
        let mut schedule = FrameSchedule::default();
        schedule.request(Instant::now());
        Ok(Self {
            renderer,
            window,
            hwnd,
            target,
            host,
            schedule,
            needs_upload: false,
            auto_blocked: false,
        })
    }

    fn still_attached(&self) -> bool {
        window_alive(self.hwnd) && self.host.is_none_or(|h| h.is_attached(self.hwnd))
    }

    fn can_draw(&self) -> bool {
        self.schedule.can_draw(self.auto_blocked)
    }

    fn mark_upload(&mut self, now: Instant) {
        self.needs_upload = true;
        if !self.auto_blocked {
            self.schedule.request(now);
        }
    }
}

/// Medios locales abiertos y pausados. La escena puede enviarse al hilo de winit.
pub(crate) struct PreparedScene {
    layout: Layout,
    tracks: Vec<Playback>,
}

pub(crate) struct Engine {
    layout: Layout,
    host: Option<DesktopHost>,
    tracks: Vec<Playback>,
    outputs: Vec<Output>,
    next_check: Option<Instant>,
    startup_deadline: Option<Instant>,
    recovering: bool,
    missing: BTreeSet<String>,
    interval: Duration,
    quality: u32,
    pause: PausePolicy,
    next_activity: Option<Instant>,
}

impl Engine {
    pub(crate) fn new(choice: Choice) -> Result<Self> {
        Self::from_prepared(Self::prepare(choice)?)
    }

    pub(crate) fn prepare(choice: Choice) -> Result<PreparedScene> {
        let (layout, files) = match choice {
            Choice::Preview(path) => (Layout::Preview, vec![path]),
            Choice::Primary(path) => (Layout::Primary, vec![path]),
            Choice::Span(path) => (Layout::Span, vec![path]),
            Choice::Assigned(assignments) => {
                ensure!(
                    !assignments.is_empty(),
                    "Falta asignar un fondo a algún monitor"
                );
                let (ids, files): (Vec<_>, Vec<_>) = assignments.into_iter().unzip();
                let by_id = ids.into_iter().zip(0..).collect();
                (Layout::Assigned(by_id), files)
            }
        };
        let mut tracks = Vec::with_capacity(files.len());
        for path in files {
            let mut playback = Playback::open(&path)
                .with_context(|| format!("No se pudo abrir {}", path.display()))?;
            playback.set_paused(true, Instant::now())?;
            tracks.push(playback);
        }
        Ok(PreparedScene { layout, tracks })
    }

    pub(crate) fn from_prepared(scene: PreparedScene) -> Result<Self> {
        let PreparedScene { layout, tracks } = scene;
        let now = Instant::now();
        let mut engine = Self {
            layout,
            host: None,
            tracks,
            outputs: Vec::new(),
            next_check: Some(now),
            startup_deadline: Some(now + STARTUP_WAIT),
            recovering: false,
            missing: BTreeSet::new(),
            interval: Duration::ZERO,
            quality: 100,
            pause: PausePolicy::default(),
            next_activity: None,
        };
        engine.set_limits(30, 100)?;
        engine.set_auto_pause(true, Some(20))?;
        Ok(engine)
    }

    pub(crate) fn sync(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let preview = matches!(self.layout, Layout::Preview);
        match self.sync_outputs(events) {
            Ok(()) => {
                self.startup_deadline = None;
                self.recovering = false;
            }
            Err(error) if wait_for_host(&error, self.startup_deadline, Instant::now()) => {
                if !self.recovering {
                    eprintln!("Esperando a Explorer: {error:#}");
                }
                self.recovering = true;
                self.outputs.retain(|out| out.still_attached());
            }
            Err(error) => return Err(error),
        }
        let next = Instant::now() + HOST_CHECK;
        self.next_check =
            (!preview).then_some(self.startup_deadline.map_or(next, |end| next.min(end)));
        let now = Instant::now();
        self.sample_activity(now);
        self.set_paused(self.pause.manual, now)
    }

    fn sync_outputs(&mut self, events: &ActiveEventLoop) -> Result<()> {
        let (host, monitors) = if matches!(self.layout, Layout::Preview) {
            (None, Vec::new())
        } else {
            let host = match self.host.filter(|host| host.is_current()) {
                Some(host) => host,
                None => {
                    let host = DesktopHost::discover()?;
                    self.host = Some(host);
                    host
                }
            };
            (Some(host), host.monitors()?)
        };
        if let Layout::Assigned(ids) = &self.layout {
            let missing: BTreeSet<_> = ids
                .keys()
                .filter(|id| !monitors.iter().any(|m| &m.id == *id))
                .cloned()
                .collect();
            for id in missing.difference(&self.missing) {
                eprintln!(
                    "Monitor {id} no conectado. Comprueba --list-monitors; se conservará su asignación."
                );
            }
            self.missing = missing;
        }
        let targets = self.layout.targets(&monitors)?;
        self.outputs.retain(|out| {
            out.host == host
                && out.still_attached()
                && targets.iter().any(|t| {
                    t.id == out.target.id
                        && t.bounds == out.target.bounds
                        && t.track == out.target.track
                })
        });
        for target in targets {
            if let Some(out) = self
                .outputs
                .iter_mut()
                .find(|out| out.target.id == target.id)
            {
                if out.target.viewport != target.viewport {
                    out.renderer.set_viewport(target.viewport);
                    out.target.viewport = target.viewport;
                    out.schedule.layout_changed(Instant::now());
                }
            } else {
                let playback = &self.tracks[target.track];
                self.outputs
                    .push(Output::open(events, target, host, playback, self.quality)?);
            }
        }
        Ok(())
    }

    pub(crate) fn set_paused(&mut self, paused: bool, now: Instant) -> Result<()> {
        self.pause.manual = paused;
        self.apply_pause(now)
    }

    pub(crate) fn set_auto_pause(&mut self, fullscreen: bool, threshold: Option<u8>) -> Result<()> {
        ensure!(
            threshold.is_none_or(|percent| percent <= 100),
            "El umbral de batería debe estar entre 0 y 100"
        );
        self.pause.fullscreen = fullscreen;
        self.pause.battery_threshold = threshold;
        let now = Instant::now();
        self.sample_activity(now);
        self.apply_pause(now)
    }

    fn sample_activity(&mut self, now: Instant) {
        if matches!(self.layout, Layout::Preview)
            || (!self.pause.fullscreen && self.pause.battery_threshold.is_none())
        {
            self.next_activity = None;
            self.pause.activity = SystemActivity::default();
        } else if self.next_activity.is_none_or(|next| now >= next) {
            self.pause.activity = system_activity();
            self.next_activity = Some(now + HOST_CHECK);
        }
    }

    fn apply_pause(&mut self, now: Instant) -> Result<()> {
        for out in &mut self.outputs {
            let blocked = self.pause.blocks_animation(&out.target);
            if out.auto_blocked && !blocked {
                // Una solicitud anterior puede haber quedado suprimida por la cobertura.
                // El evento pasa por el mismo límite de FPS que cualquier otro dibujo.
                out.schedule.request(now);
                out.window.request_redraw();
            }
            out.auto_blocked = blocked;
        }
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let paused = self
                .pause
                .pauses_track(i, self.outputs.iter().map(|out| &out.target));
            track.set_paused(paused, now)?;
        }
        Ok(())
    }

    pub(crate) fn set_limits(&mut self, fps: u32, quality: u32) -> Result<()> {
        ensure!(
            (1..=120).contains(&fps),
            "El límite de FPS debe estar entre 1 y 120"
        );
        ensure!(
            (25..=100).contains(&quality),
            "La calidad debe estar entre 25 y 100 %"
        );
        self.interval = Duration::from_nanos(1_000_000_000_u64.div_ceil(u64::from(fps)));
        if self.quality != quality {
            self.quality = quality;
            let now = Instant::now();
            for out in &mut self.outputs {
                out.mark_upload(now);
            }
        }
        Ok(())
    }

    pub(crate) fn window_event(&mut self, id: WindowId, event: &WindowEvent) -> Result<bool> {
        let Some(index) = self.outputs.iter().position(|out| out.window.id() == id) else {
            return Ok(false);
        };
        let out = &mut self.outputs[index];
        match event {
            WindowEvent::CloseRequested => return Ok(window_alive(out.hwnd)),
            WindowEvent::Destroyed => {
                if out.host.is_none() {
                    return Ok(true);
                }
                self.outputs.remove(index);
                self.next_check = Some(Instant::now());
            }
            WindowEvent::Resized(size) => {
                out.renderer.resize(*size);
                out.schedule.layout_changed(Instant::now());
            }
            WindowEvent::RedrawRequested => {
                let Some(pixels) = out.schedule.begin_draw(
                    Instant::now(),
                    self.interval,
                    out.auto_blocked,
                    out.needs_upload,
                ) else {
                    return Ok(false);
                };
                if pixels == FramePixels::Latest {
                    out.renderer.update_frame_with_quality(
                        self.tracks[out.target.track].current_frame(),
                        self.quality,
                    )?;
                    out.needs_upload = false;
                }
                match out.renderer.render() {
                    Ok(FrameStatus::Retry) => {
                        let delay = if out.auto_blocked {
                            HOST_CHECK
                        } else {
                            Duration::from_millis(80)
                        };
                        out.schedule.request(Instant::now() + delay);
                    }
                    Ok(FrameStatus::Presented) => out.schedule.presented(),
                    Ok(FrameStatus::Suspended) => {}
                    Err(_) if !out.still_attached() => {
                        self.outputs.remove(index);
                        self.next_check = Some(Instant::now());
                    }
                    Err(error) => return Err(error),
                }
            }
            _ => {}
        }
        Ok(false)
    }

    pub(crate) fn tick(&mut self, events: &ActiveEventLoop, now: Instant) -> Result<()> {
        if self.next_check.is_some_and(|next| now >= next) {
            self.sync(events)?;
        }
        for (i, track) in self.tracks.iter_mut().enumerate() {
            if track.poll(now)? {
                for out in self.outputs.iter_mut().filter(|out| out.target.track == i) {
                    out.mark_upload(now);
                }
            }
        }
        for out in &mut self.outputs {
            if out.can_draw() && out.schedule.queue(now, self.interval) {
                out.window.request_redraw();
            }
        }
        Ok(())
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.startup_deadline.is_none() && !self.recovering
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.next_check
            .into_iter()
            .chain(
                self.outputs
                    .iter()
                    .filter(|out| out.can_draw())
                    .filter_map(|out| out.schedule.deadline(self.interval)),
            )
            .chain(self.tracks.iter().filter_map(Playback::next_deadline))
            .min()
    }
}

fn wait_for_host(error: &anyhow::Error, startup_deadline: Option<Instant>, now: Instant) -> bool {
    matches!(
        error.downcast_ref(),
        Some(PlatformError::HostUnavailable | PlatformError::InvalidWindow)
    ) && startup_deadline.is_none_or(|deadline| now < deadline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prepared_scene_can_be_sent_to_the_window_thread() {
        fn assert_send<T: Send>() {}
        assert_send::<PreparedScene>();
    }

    fn monitor(id: &str, x: i32, y: i32, w: u32, h: u32, primary: bool) -> DesktopMonitor {
        DesktopMonitor {
            id: id.into(),
            name: id.into(),
            primary,
            bounds: DesktopGeometry {
                x,
                y,
                width: w,
                height: h,
            },
        }
    }

    #[test]
    fn span_accounts_for_negative_origins_and_vertical_offsets() -> Result<()> {
        let displays = [
            monitor("main", 0, 0, 1920, 1080, true),
            monitor("left", -1280, -200, 1280, 1024, false),
        ];
        let targets = Layout::Span.targets(&displays)?;
        assert_eq!(
            targets[0].viewport,
            Some(Viewport {
                canvas: (3200, 1280),
                origin: (1280, 200),
                extent: (1920, 1080)
            })
        );
        assert_eq!(
            targets[1].viewport,
            Some(Viewport {
                canvas: (3200, 1280),
                origin: (0, 0),
                extent: (1280, 1024)
            })
        );
        assert_eq!(targets[0].track, targets[1].track);
        Ok(())
    }

    #[test]
    fn partially_covered_span_keeps_one_decoder_and_only_the_visible_output_animating() -> Result<()>
    {
        let left = monitor("left", -1280, 0, 1280, 1024, false);
        let right = monitor("right", 0, 0, 1920, 1080, true);
        let mut policy = PausePolicy {
            fullscreen: true,
            ..Default::default()
        };
        policy.activity.foreground = Some(left.bounds);
        let outputs = Layout::Span.targets(&[left, right])?;
        assert!(policy.blocks_animation(&outputs[0]));
        assert!(!policy.blocks_animation(&outputs[1]));
        assert!(!policy.pauses_track(0, outputs.iter()));
        // Desconectar la única salida visible detiene la fuente compartida.
        assert!(policy.pauses_track(0, outputs[..1].iter()));
        assert!(policy.pauses_track(0, std::iter::empty()));
        policy.activity.foreground = None;
        assert!(!policy.pauses_track(0, outputs[..1].iter()));
        Ok(())
    }

    #[test]
    fn releasing_one_pause_cause_preserves_the_other_causes_and_preview_ignores_sensors()
    -> Result<()> {
        let monitor = monitor("primary", 0, 0, 800, 600, true);
        let mut policy = PausePolicy {
            manual: true,
            fullscreen: true,
            battery_threshold: Some(20),
            activity: SystemActivity {
                foreground: Some(monitor.bounds),
                discharging_percent: Some(10),
            },
        };
        let outputs = Layout::Primary.targets(&[monitor])?;
        let preview = Layout::Preview.targets(&[])?;
        assert!(policy.pauses_track(0, outputs.iter()));
        assert!(policy.pauses_track(0, preview.iter()));
        policy.manual = false;
        assert!(policy.pauses_track(0, outputs.iter()));
        assert!(!policy.pauses_track(0, preview.iter()));
        policy.fullscreen = false;
        assert!(policy.pauses_track(0, outputs.iter()));
        policy.activity.discharging_percent = None;
        assert!(!policy.pauses_track(0, outputs.iter()));
        policy.manual = true;
        assert!(policy.pauses_track(0, outputs.iter()));
        Ok(())
    }

    #[test]
    fn unplugging_a_monitor_preserves_its_track_for_reconnection() -> Result<()> {
        let first = monitor("A", 0, 0, 800, 600, true);
        let second = monitor("B", 800, 0, 800, 600, false);
        let layout = Layout::Assigned(BTreeMap::from([("B".into(), 1), ("A".into(), 0)]));
        assert_eq!(layout.targets(std::slice::from_ref(&second))?[0].track, 1);
        let targets = layout.targets(&[second, first])?;
        assert_eq!((targets[0].track, targets[1].track), (1, 0));
        Ok(())
    }

    #[test]
    fn explorer_retries_end_at_startup_deadline_and_resume_after_initial_success() {
        let now = Instant::now();
        let end = now + STARTUP_WAIT;
        let missing = anyhow::Error::new(PlatformError::HostUnavailable);
        assert!(wait_for_host(&missing, Some(end), now));
        assert!(!wait_for_host(&missing, Some(end), end));
        assert!(wait_for_host(&missing, None, end));
        assert!(!wait_for_host(&anyhow::anyhow!("GPU"), None, end));
    }
}
