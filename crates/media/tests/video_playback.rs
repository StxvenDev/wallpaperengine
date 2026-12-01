#![cfg(windows)]

use std::{
    error::Error,
    ffi::OsString,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use wallpaper_media::Playback;

fn fixtures() -> Result<PathBuf, Box<dyn Error>> {
    let directory: OsString = std::env::var_os("WALLPAPER_MEDIA_FIXTURES")
        .ok_or("Defina WALLPAPER_MEDIA_FIXTURES con los vídeos de prueba")?;
    Ok(PathBuf::from(directory))
}

// Los dos clips tienen seis cuadros distintos de 64 × 48 a 5 FPS.
#[test]
#[ignore = "requiere los clips H.264/VP9 y sus plugins de GStreamer"]
fn displays_frames_pauses_and_loops_mp4_and_webm() -> Result<(), Box<dyn Error>> {
    for name in ["sample-h264.mp4", "sample-vp9.webm"] {
        let mut playback = Playback::open(&fixtures()?.join(name))?;
        assert_eq!(playback.current_frame().dimensions(), (64, 48));
        let first = playback.current_frame().clone();
        playback.set_paused(true, Instant::now())?;
        thread::sleep(Duration::from_millis(350));
        assert_eq!(playback.next_deadline(), None);
        assert!(!playback.poll(Instant::now())?);
        assert_eq!(playback.current_frame(), &first);
        playback.set_paused(false, Instant::now())?;
        let timeout = Instant::now() + Duration::from_secs(5);
        let mut distinct = Vec::new();
        let mut looped = false;
        while Instant::now() < timeout {
            let deadline = playback
                .next_deadline()
                .ok_or("sin plazo durante reproducción")?;
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
            if !playback.poll(Instant::now())? {
                continue;
            }
            let frame = playback.current_frame();
            if frame == &first && distinct.len() >= 3 {
                looped = true;
                break;
            }
            if frame != &first && !distinct.contains(frame) {
                distinct.push(frame.clone());
            }
        }
        assert!(
            looped,
            "{name}: se esperaban cuadros diferentes y el retorno al primero por EOS"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requiere la muestra MP4 para simular un códec desconocido"]
fn reports_unknown_video_codec() -> Result<(), Box<dyn Error>> {
    let mut bytes = std::fs::read(fixtures()?.join("sample-h264.mp4"))?;
    let codec = bytes
        .windows(4)
        .rposition(|part| part == b"avc1")
        .ok_or("el clip carece de avc1")?;
    bytes[codec..codec + 4].copy_from_slice(b"zZZ0");
    let bad = std::env::temp_dir().join(format!(
        "wallpaper-unknown-codec-{}.mp4",
        std::process::id()
    ));
    std::fs::write(&bad, bytes)?;
    let result = Playback::open(&bad);
    std::fs::remove_file(bad)?;
    assert!(matches!(result, Err(wallpaper_media::MediaError::Video(_))));
    Ok(())
}
