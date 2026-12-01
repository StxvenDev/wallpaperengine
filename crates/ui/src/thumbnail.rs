use image::ImageDecoder;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};
use winit::window::Window;

pub(super) struct Thumbnail {
    selected: Option<PathBuf>,
    requests: mpsc::Sender<PathBuf>,
    results: mpsc::Receiver<(PathBuf, egui::ColorImage)>,
    texture: Option<egui::TextureHandle>,
}

impl Thumbnail {
    pub fn new(window: &Arc<Window>) -> Self {
        let (requests, jobs) = mpsc::channel::<PathBuf>();
        let (done, results) = mpsc::channel();
        let window = Arc::downgrade(window);
        std::thread::spawn(move || {
            while let Ok(mut path) = jobs.recv() {
                // Al recorrer la lista con rapidez solo hace falta la última selección.
                for latest in jobs.try_iter() {
                    path = latest;
                }
                if let Some(image) = decode(&path) {
                    if done.send((path, image)).is_err() {
                        return;
                    }
                    if let Some(window) = window.upgrade() {
                        window.request_redraw();
                    }
                }
            }
        });
        Self {
            selected: None,
            requests,
            results,
            texture: None,
        }
    }

    pub fn update(
        &mut self,
        selected: Option<&Path>,
        context: &egui::Context,
    ) -> Option<(egui::TextureId, egui::Vec2)> {
        if self.selected.as_deref() != selected {
            self.selected = selected.map(Path::to_owned);
            self.texture = None;
            if let Some(path) = selected {
                let _ = self.requests.send(path.to_owned());
            }
        }
        for (path, image) in self.results.try_iter() {
            if Some(path.as_path()) == selected {
                self.texture = Some(context.load_texture(
                    "Vista del fondo",
                    image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.texture
            .as_ref()
            .map(|texture| (texture.id(), texture.size_vec2()))
    }
}

fn decode(file: &Path) -> Option<egui::ColorImage> {
    let mut reader = image::ImageReader::open(file)
        .ok()?
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::Gif)
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits.clone());
    let image = if reader.format() == Some(image::ImageFormat::Jpeg) {
        let mut decoder = reader.into_decoder().ok()?;
        limits.reserve(decoder.total_bytes()).ok()?;
        decoder.set_limits(limits).ok()?;
        let orientation = decoder.orientation().ok()?;
        let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
        image.apply_orientation(orientation);
        image
    } else {
        reader.decode().ok()?
    };
    let image = image.thumbnail(640, 300).to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    ))
}
