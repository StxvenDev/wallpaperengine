use crate::Options;
use anyhow::{Context, Result, bail};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use wallpaper_media::Playback;
use wallpaper_platform::{DesktopGeometry, DesktopHost, PlatformError, window_alive};
use wallpaper_render::{FrameStatus, Renderer};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    platform::windows::WindowAttributesExtWindows,
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::{Window, WindowId},
};

const STARTUP_WAIT: Duration = Duration::from_secs(12);

/// Keeps the last decoded image so a replaced Explorer can acquire a fresh surface.
struct Wallpaper {
    playback: Playback,
    preview: bool,
    output: Option<Output>,
    error: Option<anyhow::Error>,
    next_check: Instant,
    next_draw: Option<Instant>,
    recovering: bool,
    startup_deadline: Option<Instant>,
}

struct Output {
    renderer: Renderer,
    window: Arc<Window>,
    hwnd: isize,
    binding: Option<(DesktopHost, DesktopGeometry)>,
}

impl Wallpaper {
    fn open_output(&self, events: &ActiveEventLoop) -> Result<Output> {
        let binding = if self.preview {
            None
        } else {
            let host =
                DesktopHost::discover().context("Explorer no tiene un escritorio compatible")?;
            let geometry = host.geometry()?;
            Some((host, geometry))
        };
        let size = binding
            .as_ref()
            .map(|(_, g)| PhysicalSize::new(g.width, g.height))
            .unwrap_or_else(|| PhysicalSize::new(960, 540));
        let attributes = Window::default_attributes()
            .with_title("Wallpaper Engine")
            .with_inner_size(size)
            .with_visible(false)
            .with_active(self.preview)
            .with_decorations(self.preview)
            .with_skip_taskbar(!self.preview);
        let window = Arc::new(match &binding {
            Some((host, _)) => host.with_dpi_context(|| events.create_window(attributes))??,
            None => events.create_window(attributes)?,
        });
        let RawWindowHandle::Win32(handle) = window.window_handle()?.as_raw() else {
            bail!("La ventana no proporcionó un identificador Win32");
        };
        let hwnd = handle.hwnd.get();
        if let Some((host, _)) = &binding {
            // SAFETY: winit created this live HWND on the current event-loop thread.
            unsafe { host.attach(hwnd)? };
        }
        let renderer = match pollster::block_on(Renderer::new(
            window.clone(),
            self.playback.current_frame(),
        )) {
            Ok(renderer) => renderer,
            Err(_)
                if binding
                    .as_ref()
                    .is_some_and(|(host, _)| !host.is_attached(hwnd)) =>
            {
                return Err(PlatformError::HostUnavailable.into());
            }
            Err(error) => return Err(error.context("No se pudo preparar la superficie gráfica")),
        };
        if self.preview {
            window.set_visible(true);
        }
        window.request_redraw();
        Ok(Output {
            renderer,
            window,
            hwnd,
            binding,
        })
    }

    fn fail(&mut self, events: &ActiveEventLoop, error: anyhow::Error) {
        self.error = Some(error);
        events.exit();
    }

    fn check_host(&mut self, events: &ActiveEventLoop) {
        if let Some(output) = &self.output {
            let Some((host, geometry)) = &output.binding else {
                return;
            };
            if window_alive(output.hwnd)
                && host.is_attached(output.hwnd)
                && host.geometry().is_ok_and(|current| current == *geometry)
            {
                return;
            }
        }
        self.output = None;
        self.next_draw = None;
        match self.open_output(events) {
            Ok(output) => {
                self.output = Some(output);
                self.recovering = false;
                self.startup_deadline = None;
            }
            Err(error) if wait_for_host(&error, self.startup_deadline, Instant::now()) => {
                if !self.recovering {
                    eprintln!("Esperando a Explorer: {error:#}");
                }
                self.recovering = true;
            }
            Err(error) => self.fail(events, error),
        }
    }
}

impl ApplicationHandler for Wallpaper {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.output.is_none() {
            self.check_host(events);
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
        events.exit();
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(output) = self.output.as_mut().filter(|o| o.window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Destroyed => {
                self.output = None;
                if self.preview {
                    events.exit();
                }
            }
            WindowEvent::Resized(size) => {
                output.renderer.resize(size);
                output.window.request_redraw();
            }
            WindowEvent::RedrawRequested => match output.renderer.render() {
                Ok(FrameStatus::Retry) => {
                    self.next_draw = Some(Instant::now() + Duration::from_millis(80))
                }
                Ok(_) => self.next_draw = None,
                Err(error) => self.fail(events, error),
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if !self.preview && now >= self.next_check {
            self.check_host(events);
            let next = Instant::now() + Duration::from_secs(2);
            self.next_check = self.startup_deadline.map_or(next, |end| next.min(end));
        }
        if let Some(output) = &mut self.output
            && self
                .playback
                .next_deadline()
                .is_some_and(|deadline| now >= deadline)
        {
            match self.playback.poll(now) {
                Ok(true) => {
                    if let Err(error) = output.renderer.update_frame(self.playback.current_frame())
                    {
                        self.fail(events, error);
                        return;
                    }
                    output.window.request_redraw();
                }
                Ok(false) => {}
                Err(error) => {
                    self.fail(events, error.into());
                    return;
                }
            }
        }
        if self.next_draw.is_some_and(|deadline| now >= deadline) {
            self.next_draw = None;
            if let Some(output) = &self.output {
                output.window.request_redraw();
            }
        }
        let deadline = match (self.preview, self.next_draw) {
            (true, draw) => draw,
            (false, draw) => Some(draw.map_or(self.next_check, |t| t.min(self.next_check))),
        };
        let media_deadline = self
            .output
            .as_ref()
            .and_then(|_| self.playback.next_deadline());
        let deadline = deadline.into_iter().chain(media_deadline).min();
        events.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn run(options: Options) -> Result<()> {
    let playback = Playback::open(&options.file)
        .with_context(|| format!("No se pudo abrir {}", options.file.display()))?;
    let events = EventLoop::<()>::with_user_event().build()?;
    let proxy = events.create_proxy();
    ctrlc::set_handler(move || {
        let _ = proxy.send_event(());
    })?;
    let mut app = Wallpaper {
        playback,
        preview: options.preview,
        output: None,
        error: None,
        next_check: Instant::now() + Duration::from_secs(2),
        next_draw: None,
        recovering: false,
        startup_deadline: Some(Instant::now() + STARTUP_WAIT),
    };
    events.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

fn wait_for_host(error: &anyhow::Error, startup_deadline: Option<Instant>, now: Instant) -> bool {
    matches!(error.downcast_ref(), Some(PlatformError::HostUnavailable))
        && startup_deadline.is_none_or(|deadline| now < deadline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_waits_for_explorer_until_the_deadline() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(12);
        let missing = anyhow::Error::new(PlatformError::HostUnavailable).context("Explorer");
        assert!(wait_for_host(&missing, Some(deadline), now));
        assert!(!wait_for_host(&missing, Some(deadline), deadline));
        assert!(wait_for_host(&missing, None, deadline));
    }

    #[test]
    fn rendering_and_incompatible_windows_fail_during_recovery() {
        let gpu = anyhow::anyhow!("Error del dispositivo gráfico");
        let dpi = anyhow::Error::new(PlatformError::DpiMismatch);
        let now = Instant::now();
        assert!(!wait_for_host(&gpu, None, now));
        assert!(!wait_for_host(&dpi, None, now));
    }
}
