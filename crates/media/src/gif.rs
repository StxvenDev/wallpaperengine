use super::MediaError;
use image::{AnimationDecoder, Frames, ImageDecoder, Limits, RgbaImage, codecs::gif::GifDecoder};
use std::{
    fs::File,
    io::BufReader,
    path::Path,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

pub(super) struct GifFrame {
    pub image: RgbaImage,
    pub delay: Duration,
}

pub(super) struct GifPlayback {
    requests: SyncSender<()>,
    frames: Receiver<Result<GifFrame, MediaError>>,
    requested_at: Option<Instant>,
}

fn frames(input: BufReader<File>) -> Result<Frames<'static>, MediaError> {
    let mut decoder = GifDecoder::new(input)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    decoder.set_limits(limits)?;
    Ok(decoder.into_frames())
}

impl GifPlayback {
    pub(super) fn open(
        path: &Path,
        input: BufReader<File>,
    ) -> Result<(Self, GifFrame), MediaError> {
        let path = std::path::absolute(path)?;
        let (requests, next) = mpsc::sync_channel(1);
        let (decoded, output) = mpsc::sync_channel(1);
        // El iterador de image no es Send. Se construye y se destruye en su propio hilo.
        // Al soltar el reproductor se cierran ambos canales, incluso si quedó un cuadro en curso.
        thread::Builder::new()
            .name("wallpaper-gif".into())
            .spawn(move || {
                let mut decoder = match frames(input) {
                    Ok(decoder) => decoder,
                    Err(error) => {
                        let _ = decoded.send(Err(error));
                        return;
                    }
                };
                loop {
                    let frame = next_frame(&path, &mut decoder);
                    let failed = frame.is_err();
                    if decoded.send(frame).is_err() || failed || next.recv().is_err() {
                        break;
                    }
                }
            })?;
        // La primera lectura pertenece a la preparación de la escena, fuera del bucle de eventos.
        let first = output.recv().map_err(|_| MediaError::GifWorkerStopped)??;
        Ok((
            Self {
                requests,
                frames: output,
                requested_at: None,
            },
            first,
        ))
    }

    pub(super) fn poll_frame(
        &mut self,
        due: Instant,
    ) -> Result<Option<(Instant, GifFrame)>, MediaError> {
        if self.requested_at.is_none() {
            self.requests
                .try_send(())
                .map_err(|_| MediaError::GifWorkerStopped)?;
            self.requested_at = Some(due);
        }
        match self.frames.try_recv() {
            Ok(result) => Ok(Some((self.requested_at.take().unwrap_or(due), result?))),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(MediaError::GifWorkerStopped),
        }
    }

    pub(super) fn resume_at(&mut self, deadline: Instant) {
        if self.requested_at.is_some() {
            self.requested_at = Some(deadline);
        }
    }
}

fn next_frame(path: &Path, decoder: &mut Frames<'static>) -> Result<GifFrame, MediaError> {
    let frame = match decoder.next() {
        Some(frame) => frame?,
        None => {
            *decoder = frames(BufReader::new(File::open(path)?))?;
            decoder.next().ok_or(MediaError::EmptyGif)??
        }
    };
    let delay = Duration::from(frame.delay());
    // El campo GIF tiene precisión de centésimas. Cero carece de plazo de presentación.
    Ok(GifFrame {
        image: frame.into_buffer(),
        delay: delay.max(Duration::from_millis(10)),
    })
}
