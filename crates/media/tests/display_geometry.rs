use std::{error::Error, path::Path};
use wallpaper_media::Playback;

#[test]
fn jpeg_exif_orientation_rotates_the_playback_frame_clockwise() -> Result<(), Box<dyn Error>> {
    // Almacenado a 64×32, rojo a la izquierda y azul a la derecha, con orientación EXIF 6.
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/portrait-orientation-6.jpg");
    let playback = Playback::open(&fixture)?;
    let frame = playback.current_frame();
    assert_eq!(frame.dimensions(), (32, 64));
    let top = frame.get_pixel(16, 8);
    let bottom = frame.get_pixel(16, 56);
    assert!(top[0] > 200 && top[2] < 40);
    assert!(bottom[2] > 200 && bottom[0] < 40);
    Ok(())
}

#[cfg(windows)]
#[test]
fn anamorphic_video_is_delivered_as_square_display_pixels() -> Result<(), Box<dyn Error>> {
    // H.264 a 64×48 con píxeles 2:1. La proporción visible es 8:3.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/anamorphic-h264.mp4");
    let playback = Playback::open(&fixture)?;
    let (width, height) = playback.current_frame().dimensions();
    assert_eq!(width * 3, height * 8, "frame {width}×{height}");
    Ok(())
}
