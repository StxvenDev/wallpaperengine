use crate::DesktopGeometry;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemActivity {
    /// Área cliente visible de la aplicación en primer plano, en píxeles de pantalla.
    pub foreground: Option<DesktopGeometry>,
    /// Porcentaje conocido mientras el equipo funciona con batería.
    pub discharging_percent: Option<u8>,
}

impl SystemActivity {
    /// Admite una diferencia de un píxel por redondeo de DPI en cada borde.
    pub fn covers(&self, bounds: DesktopGeometry) -> bool {
        let Some(front) = self.foreground else {
            return false;
        };
        if front.width == 0 || front.height == 0 || bounds.width == 0 || bounds.height == 0 {
            return false;
        }
        let covers_axis = |start: i32, length: u32, target: i32, size: u32| {
            let start = i64::from(start);
            let target = i64::from(target);
            let end = start + i64::from(length);
            let target_end = target + i64::from(size);
            start < target_end && target < end && start <= target + 1 && end >= target_end - 1
        };
        covers_axis(front.x, front.width, bounds.x, bounds.width)
            && covers_axis(front.y, front.height, bounds.y, bounds.height)
    }

    /// El umbral incluye el porcentaje indicado. `None` desactiva esta causa de pausa.
    pub fn low_battery(&self, threshold: Option<u8>) -> bool {
        matches!((self.discharging_percent, threshold), (Some(charge), Some(limit)) if limit <= 100 && charge <= limit)
    }
}

#[cfg(any(windows, test))]
fn discharging_percent(ac: u8, flags: u8, percent: u8) -> Option<u8> {
    const CHARGING: u8 = 8;
    const NO_BATTERY: u8 = 128;
    (ac == 0 && flags & (CHARGING | NO_BATTERY) == 0 && percent <= 100).then_some(percent)
}

#[cfg(windows)]
pub use win32::system_activity;

#[cfg(windows)]
mod win32 {
    use super::{DesktopGeometry, SystemActivity, discharging_percent};
    use ::windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::{
                GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
                GetWindowInfo, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WINDOWINFO,
            },
        },
    };

    pub fn system_activity() -> SystemActivity {
        let mut power = SYSTEM_POWER_STATUS::default();
        let battery = unsafe { GetSystemPowerStatus(&mut power) }
            .ok()
            .and_then(|()| {
                discharging_percent(
                    power.ACLineStatus,
                    power.BatteryFlag,
                    power.BatteryLifePercent,
                )
            });
        SystemActivity {
            foreground: foreground_bounds(),
            discharging_percent: battery,
        }
    }

    fn foreground_bounds() -> Option<DesktopGeometry> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid()
            || hwnd == unsafe { GetDesktopWindow() }
            || hwnd == unsafe { GetShellWindow() }
            || !unsafe { IsWindowVisible(hwnd) }.as_bool()
            || unsafe { IsIconic(hwnd) }.as_bool()
        {
            return None;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || pid == std::process::id() || is_shell_surface(hwnd) {
            return None;
        }
        let mut cloaked = 0u32;
        unsafe {
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                std::ptr::from_mut(&mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
        }
        if cloaked != 0 {
            return None;
        }

        let mut info = WINDOWINFO {
            cbSize: size_of::<WINDOWINFO>() as u32,
            ..Default::default()
        };
        let result = unsafe {
            let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            if previous.0.is_null() {
                return None;
            }
            let result = GetWindowInfo(hwnd, &mut info);
            SetThreadDpiAwarenessContext(previous);
            result
        };
        result.ok()?;
        let rect = info.rcClient;
        DesktopGeometry::from_edges(rect.left, rect.top, rect.right, rect.bottom)
    }

    fn is_shell_surface(hwnd: HWND) -> bool {
        let mut name = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, &mut name) };
        if len == 0 {
            return true;
        }
        matches!(
            String::from_utf16_lossy(&name[..len as usize]).as_str(),
            "Progman"
                | "WorkerW"
                | "SHELLDLL_DefView"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: DesktopGeometry = DesktopGeometry {
        x: -1920,
        y: -120,
        width: 1920,
        height: 1080,
    };

    fn front(bounds: DesktopGeometry) -> SystemActivity {
        SystemActivity {
            foreground: Some(bounds),
            ..Default::default()
        }
    }

    #[test]
    fn fullscreen_window_covers_each_monitor_independently() {
        let right = DesktopGeometry { x: 0, y: 0, ..LEFT };
        assert!(front(LEFT).covers(LEFT));
        assert!(!front(LEFT).covers(right));
        let spanning = front(DesktopGeometry {
            width: 3840,
            height: 1200,
            ..LEFT
        });
        assert!(spanning.covers(LEFT) && spanning.covers(right));
    }

    #[test]
    fn accepts_one_pixel_of_rounding_but_rejects_the_work_area_or_partial_coverage() {
        let rounded = front(DesktopGeometry {
            x: LEFT.x + 1,
            width: LEFT.width - 2,
            ..LEFT
        });
        assert!(rounded.covers(LEFT));
        assert!(
            !front(DesktopGeometry {
                height: LEFT.height - 40,
                ..LEFT
            })
            .covers(LEFT)
        );
        assert!(
            !front(DesktopGeometry {
                x: LEFT.x + 2,
                ..LEFT
            })
            .covers(LEFT)
        );
        assert!(!front(DesktopGeometry { width: 0, ..LEFT }).covers(LEFT));
    }

    #[test]
    fn battery_reading_requires_offline_power_and_a_known_battery_percentage() {
        assert_eq!(discharging_percent(0, 0, 0), Some(0));
        assert_eq!(discharging_percent(0, 2, 15), Some(15));
        for (ac, flags, percent) in [
            (1, 2, 9),
            (255, 0, 9),
            (0, 128, 9),
            (0, 255, 9),
            (0, 8, 9),
            (0, 1, 255),
        ] {
            assert_eq!(discharging_percent(ac, flags, percent), None);
        }
    }

    #[test]
    fn fullscreen_and_battery_signals_are_independent() {
        let mut activity = front(LEFT);
        activity.discharging_percent = Some(20);
        assert!(activity.covers(LEFT) && activity.low_battery(Some(20)));
        assert!(!activity.low_battery(None) && !activity.low_battery(Some(19)));
        activity.foreground = None;
        assert!(!activity.covers(LEFT) && activity.low_battery(Some(25)));
        assert!(!SystemActivity::default().low_battery(Some(100)));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Lectura de la sesión interactiva de Windows"]
    fn reads_actual_activity_without_recording_window_identity() {
        let activity = system_activity();
        assert!(
            activity
                .discharging_percent
                .is_none_or(|level| level <= 100)
        );
        assert!(
            activity
                .foreground
                .is_none_or(|bounds| bounds.width != 0 && bounds.height != 0)
        );
        eprintln!(
            "Lectura completada: ventana elegible={}, batería en descarga conocida={}",
            activity.foreground.is_some(),
            activity.discharging_percent.is_some()
        );
    }
}
