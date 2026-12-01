//! Integración con el escritorio del sistema operativo.

mod activity;
pub use activity::SystemActivity;
#[cfg(windows)]
pub use activity::system_activity;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{DesktopHost, PlatformError, window_alive};

/// Rectángulo del monitor en coordenadas de pantalla del escritorio virtual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[cfg(any(windows, test))]
impl DesktopGeometry {
    fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<Self> {
        let width = right.checked_sub(left)?;
        let height = bottom.checked_sub(top)?;
        (width > 0 && height > 0).then_some(Self {
            x: left,
            y: top,
            width: width as u32,
            height: height as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_negative_monitor_coordinates() {
        assert_eq!(
            DesktopGeometry::from_edges(-1920, -180, 0, 900),
            Some(DesktopGeometry {
                x: -1920,
                y: -180,
                width: 1920,
                height: 1080
            })
        );
    }

    #[test]
    fn rejects_empty_reversed_and_overflowing_monitor_bounds() {
        assert!(DesktopGeometry::from_edges(0, 0, 0, 1).is_none());
        assert!(DesktopGeometry::from_edges(0, 1, 1, 0).is_none());
        assert!(DesktopGeometry::from_edges(i32::MIN, 0, i32::MAX, 1).is_none());
    }
}
