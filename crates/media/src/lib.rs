//! Lectura de medios locales y conversión al formato de la textura.

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::{
    fs::File,
    io::{BufRead, BufReader, Seek},
    path::Path,
    time::{Duration, Instant},
};
use thiserror::Error;

mod gif;
#[cfg(windows)]
mod video;

/// Errores de apertura, reconocimiento y decodificación de un fondo.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("No se pudo leer el archivo: {0}")]
    Io(#[from] std::io::Error),
    #[error("Formato de archivo no compatible")]
    Unsupported,
    #[error("Error al decodificar la imagen: {0}")]
    Decode(#[from] image::ImageError),
    #[error("El GIF carece de fotogramas")]
    EmptyGif,
    #[error("El decodificador de GIF se detuvo inesperadamente")]
    GifWorkerStopped,
    #[cfg(windows)]
    #[error("Error al reproducir el vídeo: {0}")]
    Video(String),
}

/// Conserva el último cuadro disponible, incluso si se pausa el escritorio o se pierde la superficie.
pub struct Playback {
    source: Source,
    current: RgbaImage,
    deadline: Option<Instant>,
    paused_for: Option<Duration>,
}

enum Source {
    Still,
    Gif(gif::GifPlayback),
    #[cfg(windows)]
    Video(video::VideoPlayback),
}

impl Playback {
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let mut input = BufReader::new(File::open(path)?);
        let header = input.fill_buf()?;
        let format = image::guess_format(header).ok();
        let (source, current, delay) = match format {
            Some(ImageFormat::Png | ImageFormat::Jpeg) => {
                (Source::Still, decode(ImageReader::new(input))?, None)
            }
            Some(ImageFormat::Gif) => {
                let (gif, first) = gif::GifPlayback::open(path, input)?;
                (Source::Gif(gif), first.image, Some(first.delay))
            }
            #[cfg(windows)]
            _ if header.get(4..8) == Some(b"ftyp")
                || header.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) =>
            {
                let (video, frame, delay) = video::VideoPlayback::open(path)?;
                (Source::Video(video), frame, Some(delay))
            }
            _ => return Err(MediaError::Unsupported),
        };
        Ok(Self {
            source,
            current,
            deadline: delay.map(|delay| Instant::now() + delay),
            paused_for: None,
        })
    }

    pub fn current_frame(&self) -> &RgbaImage {
        &self.current
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// Devuelve true cuando hay píxeles nuevos que subir a la GPU.
    pub fn poll(&mut self, now: Instant) -> Result<bool, MediaError> {
        let Some(due) = self.deadline.filter(|t| *t <= now) else {
            return Ok(false);
        };
        match &mut self.source {
            Source::Still => Ok(false),
            Source::Gif(gif) => {
                let Some((due, frame)) = gif.poll_frame(due)? else {
                    self.deadline = Some(now + Duration::from_millis(3));
                    return Ok(false);
                };
                self.current = frame.image;
                // Compensa el retraso normal del event loop, sin acumular una ráfaga tras suspensión.
                let next = due + frame.delay;
                self.deadline = Some(if next > now { next } else { now + frame.delay });
                Ok(true)
            }
            #[cfg(windows)]
            Source::Video(video) => {
                let (frame, wait) = video.poll()?;
                self.deadline = Some(now + wait);
                if let Some(frame) = frame {
                    self.current = frame;
                    return Ok(true);
                }
                Ok(false)
            }
        }
    }

    pub fn set_paused(&mut self, paused: bool, now: Instant) -> Result<(), MediaError> {
        if matches!(self.source, Source::Still) || paused == self.paused_for.is_some() {
            return Ok(());
        }
        #[cfg(windows)]
        if let Source::Video(video) = &self.source {
            video.set_paused(paused)?;
        }
        if paused {
            self.paused_for = self
                .deadline
                .take()
                .map(|t| t.saturating_duration_since(now));
        } else {
            self.deadline = self.paused_for.take().map(|delay| now + delay);
            if let Source::Gif(gif) = &mut self.source
                && let Some(deadline) = self.deadline
            {
                gif.resume_at(deadline);
            }
        }
        Ok(())
    }
}

/// Abre imágenes según su contenido, incluso si su extensión es incorrecta.
pub fn load_image(path: &Path) -> Result<RgbaImage, MediaError> {
    decode(ImageReader::open(path)?)
}

fn decode<R: BufRead + Seek>(reader: ImageReader<R>) -> Result<RgbaImage, MediaError> {
    let reader = reader.with_guessed_format()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err(MediaError::Unsupported);
    }
    if reader.format() == Some(ImageFormat::Jpeg) {
        let mut decoder = reader.into_decoder()?;
        // Mantener la reserva del búfer de salida que hace ImageReader::decode.
        let mut limits = Limits::default();
        limits.reserve(decoder.total_bytes())?;
        decoder.set_limits(limits)?;
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        return Ok(image.into_rgba8());
    }
    Ok(reader.decode()?.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba};
    use std::io::Cursor;

    #[test]
    fn playback_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Playback>();
    }

    #[test]
    fn preserves_png_pixels_and_alpha() -> Result<(), Box<dyn std::error::Error>> {
        let image = RgbaImage::from_pixel(3, 2, Rgba([11, 40, 90, 180]));
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image.clone()).write_to(&mut bytes, ImageFormat::Png)?;
        bytes.set_position(0);
        assert_eq!(decode(ImageReader::new(bytes))?, image);
        Ok(())
    }

    #[test]
    fn rejects_unrecognized_content() {
        let reader = ImageReader::new(Cursor::new(b"invalid".as_slice()));
        assert!(matches!(decode(reader), Err(MediaError::Unsupported)));
    }

    #[test]
    fn gif_respects_frame_delays_pause_and_loop() -> Result<(), Box<dyn std::error::Error>> {
        use image::{Delay, Frame, codecs::gif::GifEncoder};
        use std::time::Duration;
        let path =
            std::env::temp_dir().join(format!("wallpaper-media-{}-timing.gif", std::process::id()));
        {
            let mut encoder = GifEncoder::new(std::fs::File::create(&path)?);
            for (pixel, delay) in [(Rgba([255, 0, 0, 255]), 70), (Rgba([0, 255, 0, 255]), 130)] {
                encoder.encode_frame(Frame::from_parts(
                    RgbaImage::from_pixel(2, 2, pixel),
                    0,
                    0,
                    Delay::from_numer_denom_ms(delay, 1),
                ))?;
            }
        }
        fn wait_for_frame(
            playback: &mut Playback,
            mut now: Instant,
        ) -> Result<Instant, Box<dyn std::error::Error>> {
            let timeout = Instant::now() + Duration::from_secs(5);
            while !playback.poll(now)? {
                if Instant::now() >= timeout {
                    return Err("el GIF no entregó su cuadro".into());
                }
                now = playback
                    .next_deadline()
                    .ok_or("sin plazo mientras se decodifica el GIF")?;
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(now)
        }
        let load_path = path.clone();
        let mut playback = std::thread::spawn(move || Playback::open(&load_path))
            .join()
            .map_err(|_| "falló la preparación del GIF en el hilo de carga")??;
        let first = playback.next_deadline().ok_or("sin plazo de GIF")?;
        assert_eq!(playback.current_frame()[(0, 0)], Rgba([255, 0, 0, 255]));
        assert!(!playback.poll(first - Duration::from_millis(1))?);
        playback.set_paused(true, first - Duration::from_millis(20))?;
        assert!(playback.next_deadline().is_none());
        let resume = first + Duration::from_secs(3);
        assert!(!playback.poll(resume)?);
        playback.set_paused(false, resume)?;
        let second = resume + Duration::from_millis(20);
        assert_eq!(playback.next_deadline(), Some(second));
        let ready = wait_for_frame(&mut playback, second)?;
        assert_eq!(playback.current_frame()[(0, 0)], Rgba([0, 255, 0, 255]));
        let duration = Duration::from_millis(130);
        let restart = if second + duration > ready {
            second + duration
        } else {
            ready + duration
        };
        assert_eq!(playback.next_deadline(), Some(restart));
        wait_for_frame(&mut playback, restart)?;
        assert_eq!(playback.current_frame()[(0, 0)], Rgba([255, 0, 0, 255]));
        drop(playback);
        std::fs::remove_file(path)?;
        Ok(())
    }
}
