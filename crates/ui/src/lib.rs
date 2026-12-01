//! Biblioteca de fondos y preferencias.

mod graphics;
mod library;
mod thumbnail;

use anyhow::Result;
use egui_wgpu::wgpu;
use graphics::Graphics;
use library::Editor;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Instant,
};
use thumbnail::Thumbnail;
use wallpaper_core::Config;
use winit::{event::WindowEvent, window::Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Apply(Config),
    Preview(PathBuf),
}

pub struct Settings {
    pub window: Arc<Window>,
    context: egui::Context,
    input: egui_winit::State,
    graphics: Graphics,
    editor: Editor,
    thumbnail: Thumbnail,
    picker: Option<mpsc::Receiver<Vec<PathBuf>>>,
    surface_retry: bool,
    repaint: mpsc::Sender<Instant>,
}

impl Settings {
    pub async fn new(
        window: Arc<Window>,
        config: Config,
        monitors: Vec<(String, String)>,
    ) -> Result<Self> {
        let graphics = Graphics::new(window.clone()).await?;
        let context = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert(
            "Inter".into(),
            egui::FontData::from_static(include_bytes!("../assets/Inter.ttf")).into(),
        );
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "Inter".into());
        context.set_fonts(fonts);
        context.all_styles_mut(|style| {
            style.spacing.item_spacing = egui::vec2(10.0, 8.0);
            style.spacing.button_padding = egui::vec2(10.0, 6.0);
            style.spacing.interact_size.y = 29.0;
            style.visuals.selection.bg_fill = if style.visuals.dark_mode {
                egui::Color32::from_rgb(28, 83, 82)
            } else {
                egui::Color32::from_rgb(181, 230, 222)
            };
        });
        let repaint = schedule_repaints(&context, &window);
        let input = egui_winit::State::new(
            context.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(graphics.texture_limit()),
        );
        let thumbnail = Thumbnail::new(&window);
        window.request_redraw();
        Ok(Self {
            window,
            context,
            input,
            graphics,
            editor: Editor::new(config, monitors),
            thumbnail,
            picker: None,
            surface_retry: false,
            repaint,
        })
    }

    pub fn event(&mut self, event: &WindowEvent) {
        if let WindowEvent::DroppedFile(path) = event {
            self.editor.add_files(vec![path.clone()]);
        }
        let response = self.input.on_window_event(&self.window, event);
        if !matches!(event, WindowEvent::RedrawRequested)
            && (response.repaint
                || matches!(
                    event,
                    WindowEvent::Resized(_)
                        | WindowEvent::ScaleFactorChanged { .. }
                        | WindowEvent::DroppedFile(_)
                ))
        {
            self.window.request_redraw();
        }
    }

    pub fn set_monitors(&mut self, monitors: Vec<(String, String)>) {
        if self.editor.monitors != monitors {
            self.editor.set_monitors(monitors);
            self.window.request_redraw();
        }
    }

    pub fn set_status(&mut self, message: impl Into<String>) {
        self.editor.status = message.into();
        self.window.request_redraw();
    }

    pub fn set_retry_allowed(&mut self, allowed: bool) {
        if self.editor.allow_retry != allowed {
            self.editor.allow_retry = allowed;
            self.window.request_redraw();
        }
    }

    /// Restores an in-flight Apply if the settings window was closed and reopened.
    pub fn resume_apply(&mut self, next: Config) {
        self.editor.draft = next.clone();
        self.editor.pending = Some(next);
        self.window.request_redraw();
    }

    pub fn finish_apply(&mut self, result: std::result::Result<(), String>) {
        self.editor.finish_apply(result);
        self.window.request_redraw();
    }

    pub fn draw(&mut self) -> Result<Vec<Action>> {
        if let Some(receiver) = &self.picker {
            match receiver.try_recv() {
                Ok(files) => {
                    self.editor.add_files(files);
                    self.picker = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.picker = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(Vec::new());
        }
        let frame = match self.graphics.acquire(size) {
            Ok(frame) => {
                if self.surface_retry {
                    self.editor.status = "Se recuperó la superficie gráfica.".into();
                }
                self.surface_retry = false;
                frame
            }
            Err(
                error @ (wgpu::SurfaceError::Lost
                | wgpu::SurfaceError::Outdated
                | wgpu::SurfaceError::Timeout),
            ) => {
                self.graphics.invalidate();
                if !self.surface_retry {
                    eprintln!("Esperando la superficie gráfica de ajustes: {error}");
                }
                let delay = if self.surface_retry { 1000 } else { 100 };
                self.surface_retry = true;
                let _ = self
                    .repaint
                    .send(Instant::now() + std::time::Duration::from_millis(delay));
                return Ok(Vec::new());
            }
            Err(error) => {
                return Err(anyhow::anyhow!(
                    "No se pudo dibujar la ventana de ajustes: {error}"
                ));
            }
        };
        let texture = self
            .thumbnail
            .update(self.editor.selected.as_deref(), &self.context);
        let input = self.input.take_egui_input(&self.window);
        let mut actions = Vec::new();
        let mut pick = false;
        let output = self.context.run(input, |ctx| {
            self.editor
                .show(ctx, texture, self.picker.is_none(), &mut pick, &mut actions);
        });
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        let shapes = self
            .context
            .tessellate(output.shapes, output.pixels_per_point);
        self.graphics.paint(
            &self.window,
            frame,
            &shapes,
            output.textures_delta,
            output.pixels_per_point,
        );
        if pick && self.picker.is_none() {
            let (sender, receiver) = mpsc::channel();
            let window = self.window.clone();
            std::thread::spawn(move || {
                let files = rfd::FileDialog::new()
                    .set_parent(window.as_ref())
                    .set_title("Añadir fondos a la biblioteca")
                    .add_filter(
                        "Fondos",
                        &[
                            "png", "jpg", "jpeg", "gif", "mp4", "m4v", "webm", "mkv", "mov",
                        ],
                    )
                    .pick_files()
                    .unwrap_or_default();
                let _ = sender.send(files);
                window.request_redraw();
            });
            self.picker = Some(receiver);
        }
        Ok(actions)
    }
}

// Delayed egui requests (for example tooltips) wake winit once at the earliest deadline.
fn schedule_repaints(context: &egui::Context, window: &Arc<Window>) -> mpsc::Sender<Instant> {
    let (tx, rx) = mpsc::channel::<Instant>();
    let weak = Arc::downgrade(window);
    std::thread::spawn(move || {
        while let Ok(mut deadline) = rx.recv() {
            loop {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(new) => deadline = deadline.min(new),
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                }
            }
            let Some(window) = weak.upgrade() else { return };
            window.request_redraw();
        }
    });
    let requests = tx.clone();
    context.set_request_repaint_callback(move |request| {
        if let Some(at) = Instant::now().checked_add(request.delay) {
            let _ = requests.send(at);
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallpaper_core::Layout;

    #[cfg(windows)]
    #[test]
    #[ignore = "Requiere un escritorio Windows con un adaptador gráfico"]
    #[allow(deprecated)] // Hidden integration window, without taking over the test runner's loop.
    fn draws_settings_on_windows_and_resizes() -> anyhow::Result<()> {
        use winit::{
            dpi::PhysicalSize, event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
        };
        let events = EventLoop::builder().with_any_thread(true).build()?;
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_inner_size(PhysicalSize::new(760, 540)),
            )?,
        );
        let mut config = Config::default();
        config.add(PathBuf::from("fondo.png"));
        let mut settings = pollster::block_on(Settings::new(
            window.clone(),
            config,
            vec![("display".into(), "Principal".into())],
        ))?;
        assert!(settings.draw()?.is_empty());
        assert!(
            !settings.surface_retry,
            "La primera presentación no llegó a la GPU"
        );
        let size = PhysicalSize::new(440, 520);
        let _ = window.request_inner_size(size);
        settings.event(&WindowEvent::Resized(size));
        assert_eq!(window.inner_size(), size);
        assert!(settings.draw()?.is_empty());
        assert!(
            !settings.surface_retry,
            "Falló la presentación tras redimensionar"
        );
        Ok(())
    }

    #[test]
    fn assigns_the_selected_file_to_each_layout_and_keeps_originals() {
        let file = PathBuf::from("fondo.gif");
        let mut editor = Editor::new(
            Config::default(),
            vec![("pantalla".into(), "Monitor".into())],
        );
        editor.add_files(vec![file.clone(), file.clone()]);
        assert_eq!(editor.draft.library.len(), 1);
        editor.assign_selected();
        assert_eq!(editor.draft.assignments.get("pantalla"), Some(&file));
        editor.draft.layout = Layout::Span;
        editor.assign_selected();
        assert_eq!(editor.draft.span.as_ref(), Some(&file));
        editor.remove_selected();
        assert!(editor.draft.library.is_empty());
        assert!(editor.draft.assignments.is_empty());
        assert_eq!(editor.draft.span, None);
    }

    #[test]
    fn failed_apply_keeps_edits_and_success_confirms_only_the_submitted_configuration() {
        let mut editor = Editor::new(Config::default(), vec![]);
        editor.draft.fps = 24;
        assert!(matches!(editor.apply(), Some(Action::Apply(_))));
        editor.finish_apply(Err("No se pudo guardar".into()));
        assert_eq!(editor.applied.fps, 30);
        assert_eq!(editor.draft.fps, 24);
        assert!(editor.apply().is_some());
        editor.draft.fps = 60;
        editor.finish_apply(Ok(()));
        assert_eq!(editor.applied.fps, 24);
        assert_eq!(editor.draft.fps, 60);
    }

    #[test]
    fn unavailable_scene_can_retry_without_edits_but_only_once_while_pending() {
        let mut editor = Editor::new(Config::default(), vec![]);
        assert!(editor.apply().is_none());
        editor.allow_retry = true;
        assert!(matches!(editor.apply(), Some(Action::Apply(_))));
        assert!(editor.apply().is_none());
        editor.finish_apply(Err("Sigue desconectado".into()));
        assert!(editor.apply().is_some());
    }
}
