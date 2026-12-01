use super::MediaError;
use image::{AnimationDecoder, Frames, ImageDecoder, Limits, RgbaImage, codecs::gif::GifDecoder};
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct GifPlayback {
    path: PathBuf,
    frames: Frames<'static>,
}

fn frames(input: BufReader<File>) -> Result<Frames<'static>, MediaError> {
    let mut decoder = GifDecoder::new(input)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    decoder.set_limits(limits)?;
    Ok(decoder.into_frames())
}

impl GifPlayback {
    pub(super) fn new(path: &Path, input: BufReader<File>) -> Result<Self, MediaError> {
        Ok(Self {
            path: std::path::absolute(path)?,
            frames: frames(input)?,
        })
    }

    pub(super) fn next_frame(&mut self) -> Result<(RgbaImage, Duration), MediaError> {
        let frame = match self.frames.next() {
            Some(frame) => frame?,
            None => {
                self.frames = frames(BufReader::new(File::open(&self.path)?))?;
                self.frames.next().ok_or(MediaError::EmptyGif)??
            }
        };
        let delay = Duration::from(frame.delay());
        // El campo GIF tiene precisión de centésimas. Cero carece de plazo de presentación.
        Ok((frame.into_buffer(), delay.max(Duration::from_millis(10))))
    }
}
