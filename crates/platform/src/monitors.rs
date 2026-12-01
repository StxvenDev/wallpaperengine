use super::{DesktopGeometry, DesktopMonitor, PlatformError};
use ::windows::{
    Win32::{
        Foundation::{BOOL, LPARAM, RECT},
        Graphics::Gdi::{
            DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW,
            EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
            MONITORINFOEXW,
        },
        UI::WindowsAndMessaging::{EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY},
    },
    core::PCWSTR,
};

pub(super) fn enumerate() -> Result<Vec<DesktopMonitor>, PlatformError> {
    let mut handles = Vec::<HMONITOR>::new();
    // EnumDisplayMonitors llama sincrónicamente al callback antes de devolver el control.
    unsafe {
        EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(collect_handle),
            LPARAM(std::ptr::from_mut(&mut handles) as isize),
        )
    }
    .ok()
    .map_err(|e| PlatformError::Win32("EnumDisplayMonitors", e))?;

    // Windows también enumera pseudomonitores invisibles de controladores de duplicación.
    let mirroring: Vec<_> = display_devices(PCWSTR::null(), 0)
        .filter(|adapter| adapter.StateFlags & DISPLAY_DEVICE_MIRRORING_DRIVER != 0)
        .map(|adapter| wide_string(&adapter.DeviceName))
        .collect();
    let mut monitors = Vec::with_capacity(handles.len());
    for handle in handles {
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe { GetMonitorInfoW(handle, &mut info.monitorInfo) }
            .ok()
            .map_err(|e| PlatformError::Win32("GetMonitorInfoW", e))?;
        let adapter = wide_string(&info.szDevice);
        if mirroring.contains(&adapter) {
            continue;
        }
        let rect = info.monitorInfo.rcMonitor;
        let bounds = DesktopGeometry::from_edges(rect.left, rect.top, rect.right, rect.bottom)
            .ok_or(PlatformError::InvalidGeometry)?;
        let monitor = display_devices(
            PCWSTR(info.szDevice.as_ptr()),
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
        .find(|device| device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0);
        let (id, name) = identity(monitor.as_ref(), &adapter);
        monitors.push(DesktopMonitor {
            id,
            name,
            bounds,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    monitors.sort_by(|a, b| {
        (!a.primary, a.bounds.x, a.bounds.y, &a.id)
            .cmp(&(!b.primary, b.bounds.x, b.bounds.y, &b.id))
    });
    Ok(monitors)
}

unsafe extern "system" fn collect_handle(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let handles = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    handles.push(monitor);
    BOOL(1)
}

fn display_devices(parent: PCWSTR, flags: u32) -> impl Iterator<Item = DISPLAY_DEVICEW> {
    (0..).map_while(move |index| {
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        unsafe { EnumDisplayDevicesW(parent, index, &mut device, flags) }
            .as_bool()
            .then_some(device)
    })
}

fn identity(device: Option<&DISPLAY_DEVICEW>, adapter: &str) -> (String, String) {
    let device_id = device.map(|d| wide_string(&d.DeviceID)).unwrap_or_default();
    let name = device
        .map(|d| wide_string(&d.DeviceString))
        .unwrap_or_default();
    (
        if device_id.is_empty() {
            adapter.to_owned()
        } else {
            device_id
        },
        if name.is_empty() {
            adapter.to_owned()
        } else {
            name
        },
    )
}

fn wide_string(field: &[u16]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_device_id_falls_back_to_the_display_name() {
        let adapter = r"\\.\DISPLAY2";
        assert_eq!(
            identity(None, adapter),
            (adapter.to_owned(), adapter.to_owned())
        );
        let mut device = DISPLAY_DEVICEW::default();
        device.DeviceString[..3].copy_from_slice(&[76, 67, 68]);
        assert_eq!(
            identity(Some(&device), adapter),
            (adapter.to_owned(), "LCD".to_owned())
        );
    }

    #[test]
    #[ignore = "Requiere un escritorio interactivo de Windows"]
    fn enumerates_the_interactive_desktop() -> Result<(), PlatformError> {
        let monitors = enumerate()?;
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        let ids: std::collections::HashSet<_> = monitors.iter().map(|m| &m.id).collect();
        assert_eq!(ids.len(), monitors.len());
        for m in monitors {
            assert!(!m.id.is_empty() && !m.name.is_empty());
            assert!(m.bounds.window_size().is_some());
            eprintln!("Monitor {:?}, primario={}", m.bounds, m.primary);
        }
        Ok(())
    }
}
