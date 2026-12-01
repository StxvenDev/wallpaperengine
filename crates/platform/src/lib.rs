//! Integración con el escritorio del sistema operativo.

mod activity;
pub use activity::SystemActivity;
#[cfg(windows)]
mod launch;
#[cfg(windows)]
pub use launch::{attach_parent_console, console_available, show_launch_error};

#[cfg(windows)]
pub use activity::system_activity;

#[cfg(windows)]
mod tray;
#[cfg(windows)]
pub use tray::{Tray, TrayAction};

#[cfg(windows)]
mod monitors;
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopMonitor {
    /// Identificador de interfaz del monitor o, si el controlador lo omite, nombre GDI.
    pub id: String,
    pub name: String,
    pub bounds: DesktopGeometry,
    pub primary: bool,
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

    fn window_size(self) -> Option<(i32, i32)> {
        let width = i32::try_from(self.width).ok()?;
        let height = i32::try_from(self.height).ok()?;
        self.x.checked_add(width)?;
        self.y.checked_add(height)?;
        (width > 0 && height > 0).then_some((width, height))
    }
}

/// Enumera las pantallas conectadas sin enviar mensajes a Explorer.
#[cfg(windows)]
pub fn enumerate_monitors() -> Result<Vec<DesktopMonitor>, PlatformError> {
    monitors::enumerate()
}

#[cfg(windows)]
mod autostart;
#[cfg(windows)]
pub use autostart::set_autostart;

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

    #[test]
    fn rotated_monitor_above_and_left_uses_its_portrait_dimensions() {
        let bounds = DesktopGeometry::from_edges(-1080, -1920, 0, 0);
        assert_eq!(
            bounds.and_then(DesktopGeometry::window_size),
            Some((1080, 1920))
        );
    }

    #[test]
    fn rejects_unrepresentable_win32_positions_and_sizes() {
        let normal = DesktopGeometry {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            DesktopGeometry {
                width: u32::MAX,
                ..normal
            }
            .window_size(),
            None
        );
        assert_eq!(
            DesktopGeometry {
                y: i32::MAX,
                ..normal
            }
            .window_size(),
            None
        );
        assert_eq!(
            DesktopGeometry {
                height: 0,
                ..normal
            }
            .window_size(),
            None
        );
    }
}
