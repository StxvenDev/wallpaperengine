/// Región normalizada de un monitor dentro de una escena compartida.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub canvas: (u32, u32),
    pub origin: (u32, u32),
    pub extent: (u32, u32),
}

impl Viewport {
    /// Convierte el recorte del lienzo y la región del monitor en escala y centro UV.
    pub(crate) fn transform(self, image: (u32, u32)) -> [f32; 4] {
        let fraction = super::visible_fraction(image, self.canvas);
        let axis = |index: usize, full: u32, start: u32, size: u32| {
            let full = full.max(1) as f32;
            let scale = fraction[index] * size as f32 / full;
            let center = 0.5 + fraction[index] * ((start as f32 + size as f32 * 0.5) / full - 0.5);
            (scale, center)
        };
        let x = axis(0, self.canvas.0, self.origin.0, self.extent.0);
        let y = axis(1, self.canvas.1, self.origin.1, self.extent.1);
        [x.0, y.0, x.1, y.1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_outputs_share_one_texture_boundary() {
        let left = Viewport {
            canvas: (400, 100),
            origin: (0, 0),
            extent: (100, 100),
        };
        let right = Viewport {
            origin: (100, 0),
            extent: (300, 100),
            ..left
        };
        let a = left.transform((800, 100));
        let b = right.transform((800, 100));
        assert_eq!(a[2] + a[0] / 2.0, b[2] - b[0] / 2.0);
        assert_eq!(a[3], b[3]);
    }
}
