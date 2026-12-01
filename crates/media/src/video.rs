use super::MediaError;
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::AppSink;
use gstreamer_video::{VideoFrameRef, VideoInfo, prelude::*};
use image::RgbaImage;
use std::{
    fmt::Display,
    path::Path,
    time::{Duration, Instant},
};

const FRAME_RETRY: Duration = Duration::from_millis(6);
const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;

pub(super) struct VideoPlayback {
    player: gst::Element,
    sink: AppSink,
    bus: gst::Bus,
    ended: bool,
}

fn video_error(message: impl Display) -> MediaError {
    MediaError::Video(message.to_string())
}

impl VideoPlayback {
    pub(super) fn open(path: &Path) -> Result<(Self, RgbaImage, Duration), MediaError> {
        gst::init().map_err(video_error)?;
        let uri =
            gst::glib::filename_to_uri(std::path::absolute(path)?, None).map_err(video_error)?;
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
            .build();
        let sink = AppSink::builder()
            .caps(&caps)
            .sync(true)
            .max_buffers(2)
            .drop(true)
            .wait_on_eos(false)
            .enable_last_sample(false)
            .build();
        // playbin puede sondear una salida del sistema incluso con la bandera de solo vídeo.
        let audio_sink = gst::ElementFactory::make("fakesink")
            .build()
            .map_err(video_error)?;
        let player = gst::ElementFactory::make("playbin")
            .property("uri", uri.as_str())
            .property_from_str("flags", "video")
            .property("audio-sink", &audio_sink)
            .property("video-sink", &sink)
            .build()
            .map_err(video_error)?;
        let bus = player
            .bus()
            .ok_or_else(|| video_error("el reproductor carece de bus"))?;
        let mut video = Self {
            player,
            sink,
            bus,
            ended: false,
        };
        video.set_paused(false)?;
        // El sondeo inicial acotado permite indicar el error del bus o códec faltante.
        let timeout = Instant::now() + Duration::from_secs(8);
        loop {
            video.read_bus()?;
            if let Some(sample) = video
                .sink
                .try_pull_sample(gst::ClockTime::from_mseconds(25))
            {
                let (frame, delay) = copy_frame(&sample)?;
                return Ok((video, frame, delay));
            }
            if video.ended || Instant::now() >= timeout {
                video.read_bus()?;
                return Err(video_error(
                    "no se recibió un primer cuadro de vídeo en el plazo de apertura",
                ));
            }
        }
    }

    pub(super) fn poll(&mut self) -> Result<(Option<RgbaImage>, Duration), MediaError> {
        self.read_bus()?;
        if let Some(sample) = self.sink.try_pull_sample(gst::ClockTime::ZERO) {
            let (frame, delay) = copy_frame(&sample)?;
            return Ok((Some(frame), delay));
        }
        if self.ended {
            self.player
                .seek_simple(
                    gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                    gst::ClockTime::ZERO,
                )
                .map_err(video_error)?;
            self.ended = false;
        }
        Ok((None, FRAME_RETRY))
    }

    pub(super) fn set_paused(&self, paused: bool) -> Result<(), MediaError> {
        let state = if paused {
            gst::State::Paused
        } else {
            gst::State::Playing
        };
        self.player.set_state(state).map_err(video_error)?;
        Ok(())
    }

    fn read_bus(&mut self) -> Result<(), MediaError> {
        for message in self.bus.iter() {
            match message.view() {
                gst::MessageView::Eos(_) => self.ended = true,
                gst::MessageView::Error(e) => {
                    return Err(video_error(format!(
                        "{} ({})",
                        e.error(),
                        e.debug().as_deref().unwrap_or("GStreamer")
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Drop for VideoPlayback {
    fn drop(&mut self) {
        let _ = self.player.set_state(gst::State::Null);
    }
}

fn copy_frame(sample: &gst::Sample) -> Result<(RgbaImage, Duration), MediaError> {
    let caps = sample
        .caps()
        .ok_or_else(|| video_error("cuadro sin formato negociado"))?;
    let info = VideoInfo::from_caps(caps).map_err(video_error)?;
    let buffer = sample
        .buffer()
        .ok_or_else(|| video_error("cuadro sin búfer"))?;
    let frame = VideoFrameRef::from_buffer_ref_readable(buffer, &info)
        .map_err(|_| video_error("no se pudo mapear el cuadro de vídeo"))?;
    let (width, height) = (frame.width(), frame.height());
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| video_error("ancho inválido"))?;
    let length = row_bytes
        .checked_mul(height as usize)
        .filter(|&n| n > 0 && n <= MAX_FRAME_BYTES)
        .ok_or_else(|| video_error("dimensiones de vídeo fuera del límite de memoria"))?;
    let stride = usize::try_from(frame.plane_stride()[0])
        .map_err(|_| video_error("paso de fila inválido"))?;
    if stride < row_bytes {
        return Err(video_error("fila de vídeo incompleta"));
    }
    let plane = frame.plane_data(0).map_err(video_error)?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(length).map_err(video_error)?;
    for row in plane.chunks(stride).take(height as usize) {
        pixels.extend_from_slice(
            row.get(..row_bytes)
                .ok_or_else(|| video_error("fila de vídeo truncada"))?,
        );
    }
    let image = RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| video_error("plano RGBA incompleto"))?;
    let fps = info.fps();
    let nominal = if fps.numer() > 0 && fps.denom() > 0 {
        Duration::from_secs_f64(f64::from(fps.denom()) / f64::from(fps.numer()))
    } else {
        Duration::from_millis(16)
    };
    let interval = buffer
        .duration()
        .map(|d| Duration::from_nanos(d.nseconds()))
        .unwrap_or(nominal);
    Ok((
        image,
        interval.clamp(Duration::from_millis(1), Duration::from_secs(60)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_video_with_a_device_free_audio_sink() -> Result<(), MediaError> {
        let clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample-h264.mp4");
        let (playback, frame, _) = VideoPlayback::open(&clip)?;
        assert_eq!(frame.dimensions(), (64, 48));
        let audio_sink = playback
            .player
            .property::<Option<gst::Element>>("audio-sink");
        assert_eq!(
            audio_sink
                .and_then(|sink| sink.factory())
                .map(|factory| factory.name()),
            Some("fakesink".into()),
            "playbin debe descartar el audio sin seleccionar una salida del sistema"
        );
        Ok(())
    }
}
