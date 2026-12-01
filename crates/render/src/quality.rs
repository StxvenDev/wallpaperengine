use anyhow::{Result, ensure};
use image::RgbaImage;
use std::borrow::Cow;

pub(super) fn texture_pixels(
    image: &RgbaImage,
    quality: u32,
    limit: u32,
) -> Result<Cow<'_, RgbaImage>> {
    ensure!(
        (25..=100).contains(&quality),
        "La calidad debe estar entre 25 y 100 %"
    );
    let (width, height) = image.dimensions();
    ensure!(width > 0 && height > 0, "La imagen está vacía");
    let scale = |side: u32| ((u64::from(side) * u64::from(quality) + 50) / 100).max(1) as u32;
    ensure!(limit > 0, "El adaptador no admite texturas 2D");
    let longest = u64::from(width.max(height));
    let fit = |side| {
        if scale(width.max(height)) > limit {
            ((u64::from(side) * u64::from(limit) + longest / 2) / longest).max(1) as u32
        } else {
            scale(side)
        }
    };
    let (w, h) = (fit(width), fit(height));
    super::validate_frame_size((w, h), limit)?;
    if (w, h) == (width, height) {
        return Ok(Cow::Borrowed(image));
    }
    // Muestrear los centros de las celdas: solo se escriben los píxeles que se envían a la GPU.
    let center = |i: u32, source: u32, output: u32| {
        ((u64::from(i) * u64::from(source) + u64::from(source) / 2) / u64::from(output)) as u32
    };
    let columns: Vec<_> = (0..w).map(|x| center(x, width, w)).collect();
    let mut scaled = RgbaImage::new(w, h);
    for (y, row) in scaled.rows_mut().enumerate() {
        let source_y = center(y as u32, height, h);
        for (dst, &source_x) in row.zip(&columns) {
            *dst = *image.get_pixel(source_x, source_y);
        }
    }
    Ok(Cow::Owned(scaled))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quarter_quality_uploads_one_sixteenth_of_the_bytes_and_keeps_alpha() -> Result<()> {
        let source = RgbaImage::from_fn(16, 8, |x, y| image::Rgba([x as u8, y as u8, 200, 73]));
        let scaled = texture_pixels(&source, 25, 4096)?;
        assert_eq!(scaled.dimensions(), (4, 2));
        assert_eq!(scaled.as_raw().len() * 16, source.as_raw().len());
        assert_eq!(scaled[(0, 0)], source[(2, 2)]);
        assert_eq!(scaled[(3, 1)], source[(14, 6)]);
        assert!(matches!(
            texture_pixels(&source, 100, 4096)?,
            Cow::Borrowed(_)
        ));
        Ok(())
    }

    #[test]
    fn applies_gpu_limits_to_reduced_upload_and_keeps_thin_images_visible() -> Result<()> {
        let source = RgbaImage::new(1, 17);
        assert_eq!(texture_pixels(&source, 25, 8)?.dimensions(), (1, 4));
        assert_eq!(texture_pixels(&source, 100, 8)?.dimensions(), (1, 8));
        assert_eq!(
            texture_pixels(&RgbaImage::new(24, 12), 100, 8)?.dimensions(),
            (8, 4)
        );
        assert!(texture_pixels(&source, 100, 0).is_err());
        assert!(texture_pixels(&source, 0, 8).is_err());
        Ok(())
    }
}
