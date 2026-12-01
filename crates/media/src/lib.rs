//! Lectura de medios locales y conversión al formato de la textura.

use image::{ImageFormat, ImageReader, RgbaImage};
use std::{
    io::{BufRead, Seek},
    path::Path,
};
use thiserror::Error;

/// Errores de apertura, reconocimiento y decodificación de un fondo.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error("No se pudo leer el archivo: {0}")]
    Io(#[from] std::io::Error),
    #[error("El contenido del archivo debe ser una imagen PNG o JPEG")]
    Unsupported,
    #[error("Error al decodificar la imagen: {0}")]
    Decode(#[from] image::ImageError),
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
    Ok(reader.decode()?.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba};
    use std::io::Cursor;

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
}
