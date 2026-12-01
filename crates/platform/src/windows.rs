use super::{DesktopGeometry, DesktopMonitor, monitors};
use ::windows::{
    Win32::{
        Foundation::{
            COLORREF, ERROR_SUCCESS, GetLastError, HWND, LPARAM, POINT, SetLastError, WPARAM,
        },
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            ScreenToClient,
        },
        UI::{
            HiDpi::{
                AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT, GetWindowDpiAwarenessContext,
                SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PCWSTR, w},
};

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("Explorer aún no ofrece una capa de escritorio compatible")]
    HostUnavailable,
    #[error("La ventana del fondo ya no pertenece a la aplicación")]
    InvalidWindow,
    #[error("La geometría del monitor no es válida")]
    InvalidGeometry,
    #[error("La ventana del fondo y Explorer tienen distintos modos de DPI")]
    DpiMismatch,
    #[error("{0}: {1}")]
    Win32(&'static str, #[source] Error),
}

/// Referencias prestadas a ventanas de Explorer. Ninguna es propiedad de la aplicación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopHost {
    shell: HWND,
    shell_pid: u32,
    icons: HWND,
    worker: HWND,
    raised: bool,
}

impl DesktopHost {
    pub fn discover() -> Result<Self, PlatformError> {
        let shell = unsafe { GetShellWindow() };
        if shell.is_invalid() || process_id(shell) == 0 {
            return Err(PlatformError::HostUnavailable);
        }
        // En Windows 11 el WorkerW puede existir mientras DefView sigue opaco.
        // Preparar ambas capas al conectar, también después de un reinicio de Explorer.
        unsafe {
            SendMessageTimeoutW(
                shell,
                0x052C,
                WPARAM(0xD),
                LPARAM(1),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
        }
        Self::find(shell).ok_or(PlatformError::HostUnavailable)
    }

    fn find(shell: HWND) -> Option<Self> {
        let shell_pid = process_id(shell);
        if shell_pid == 0 {
            return None;
        }
        let raised =
            unsafe { GetWindowLongW(shell, GWL_EXSTYLE) as u32 } & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
        let icons_class = w!("SHELLDLL_DefView");
        let worker_class = w!("WorkerW");
        let (icons, worker) = if raised {
            // En el escritorio elevado, los iconos y el fondo son hermanos.
            let icons = find_window(shell, HWND::default(), icons_class)?;
            (icons, find_window(shell, icons, worker_class)?)
        } else {
            // En el diseño clásico los iconos pueden vivir en Progman o en
            // un WorkerW anterior al WorkerW que recibe el fondo.
            let desktop = HWND::default();
            let mut icon_parent = shell;
            let mut last_worker = HWND::default();
            loop {
                if process_id(icon_parent) == shell_pid
                    && let Some(icons) = find_window(icon_parent, HWND::default(), icons_class)
                {
                    break (icons, find_window(desktop, icon_parent, worker_class)?);
                }
                icon_parent = find_window(desktop, last_worker, worker_class)?;
                if icon_parent == last_worker {
                    return None;
                }
                last_worker = icon_parent;
            }
        };
        (process_id(worker) == shell_pid && process_id(icons) == shell_pid).then_some(Self {
            shell,
            shell_pid,
            icons,
            worker,
            raised,
        })
    }

    fn parent(&self) -> HWND {
        if self.raised { self.shell } else { self.worker }
    }

    /// Comprueba el host actual de Explorer sin pedirle crear un nuevo WorkerW.
    pub fn is_current(&self) -> bool {
        let shell = unsafe { GetShellWindow() };
        !shell.is_invalid() && shell == self.shell && Self::find(shell).as_ref() == Some(self)
    }

    /// Pantallas activas en el mismo espacio de coordenadas que acepta `attach_at`.
    pub fn monitors(&self) -> Result<Vec<DesktopMonitor>, PlatformError> {
        self.with_dpi_context(monitors::enumerate)?
    }

    /// Crea la ventana del fondo con el modo DPI que Explorer usa para su padre.
    /// El hilo recupera su contexto anterior al terminar la función.
    pub fn with_dpi_context<T>(&self, action: impl FnOnce() -> T) -> Result<T, PlatformError> {
        let target = unsafe { GetWindowDpiAwarenessContext(self.parent()) };
        if target.0.is_null() {
            return Err(PlatformError::HostUnavailable);
        }
        let previous = unsafe { SetThreadDpiAwarenessContext(target) };
        if previous.0.is_null() {
            return Err(PlatformError::Win32(
                "SetThreadDpiAwarenessContext",
                Error::from_win32(),
            ));
        }
        let _restore = RestoreDpi(previous);
        Ok(action())
    }

    /// Monitor primario completo, incluida la zona que ocupa la barra de tareas.
    pub fn geometry(&self) -> Result<DesktopGeometry, PlatformError> {
        self.with_dpi_context(|| {
            let monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe { GetMonitorInfoW(monitor, &mut info) }
                .ok()
                .map_err(|e| PlatformError::Win32("GetMonitorInfoW", e))?;
            let rect = info.rcMonitor;
            DesktopGeometry::from_edges(rect.left, rect.top, rect.right, rect.bottom)
                .ok_or(PlatformError::InvalidGeometry)
        })?
    }

    /// Inserta y muestra la ventana propia detrás de los iconos sin activarla.
    ///
    /// # Safety
    /// `window` debe ser un HWND propio que el llamador conserve durante la operación.
    /// Llamar en el hilo de su ventana. Si falla, descartar la ventana mediante su propietario.
    pub unsafe fn attach(&self, window: isize) -> Result<(), PlatformError> {
        unsafe { self.attach_at(window, self.geometry()?) }
    }

    /// Coloca la ventana del fondo en un rectángulo del escritorio virtual.
    ///
    /// # Safety
    /// `window` debe ser un HWND propio, llamado desde el hilo de la ventana.
    /// Si falla, el llamador debe descartar la ventana mediante su propietario.
    pub unsafe fn attach_at(
        &self,
        window: isize,
        bounds: DesktopGeometry,
    ) -> Result<(), PlatformError> {
        let (width, height) = bounds.window_size().ok_or(PlatformError::InvalidGeometry)?;
        if !window_alive(window) {
            return Err(PlatformError::InvalidWindow);
        }
        if !self.is_current() {
            return Err(PlatformError::HostUnavailable);
        }
        let hwnd = HWND(window as *mut _);
        let parent = self.parent();
        let result = self.with_dpi_context(|| unsafe {
            let own_dpi = GetWindowDpiAwarenessContext(hwnd);
            let parent_dpi = GetWindowDpiAwarenessContext(parent);
            if !AreDpiAwarenessContextsEqual(own_dpi, parent_dpi).as_bool() {
                return Err(PlatformError::DpiMismatch);
            }
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            write_style(
                hwnd,
                GWL_STYLE,
                (style & !(WS_POPUP.0 | WS_CAPTION.0 | WS_THICKFRAME.0)) | WS_CHILD.0,
            )?;
            let mut ext = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            ext = (ext & !WS_EX_APPWINDOW.0)
                | WS_EX_NOACTIVATE.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_TRANSPARENT.0;
            if self.raised {
                ext |= WS_EX_LAYERED.0;
            }
            write_style(hwnd, GWL_EXSTYLE, ext)?;
            if self.raised {
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)
                    .map_err(|e| PlatformError::Win32("SetLayeredWindowAttributes", e))?;
            }
            // SetParent devuelve el padre ANTERIOR, que puede ser nulo en caso de éxito.
            if GetParent(hwnd).ok() != Some(parent) {
                let result = SetParent(hwnd, parent);
                if GetParent(hwnd).ok() != Some(parent) {
                    return Err(PlatformError::Win32(
                        "SetParent",
                        result.err().unwrap_or_else(Error::from_win32),
                    ));
                }
            }
            let mut origin = POINT {
                x: bounds.x,
                y: bounds.y,
            };
            ScreenToClient(parent, &mut origin)
                .ok()
                .map_err(|e| PlatformError::Win32("ScreenToClient", e))?;
            let after = if self.raised { self.icons } else { HWND_TOP };
            SetWindowPos(
                hwnd,
                after,
                origin.x,
                origin.y,
                width,
                height,
                SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            )
            .map_err(|e| PlatformError::Win32("SetWindowPos", e))
        })?;
        if result.is_err() && !self.is_current() {
            return Err(PlatformError::HostUnavailable);
        }
        result
    }

    /// Comprueba de nuevo la identidad y disposición de las ventanas prestadas.
    pub fn is_attached(&self, window: isize) -> bool {
        let hwnd = HWND(window as *mut _);
        if !window_alive(window)
            || !self.is_current()
            || unsafe { GetParent(hwnd) }.ok() != Some(self.parent())
        {
            return false;
        }
        !self.raised
            || (find_window(self.shell, hwnd, w!("WorkerW")) == Some(self.worker)
                && find_window(self.shell, hwnd, w!("SHELLDLL_DefView")).is_none())
    }
}

/// Un HWND reciclado por otro proceso tampoco representa nuestra ventana original.
pub fn window_alive(window: isize) -> bool {
    window != 0 && process_id(HWND(window as *mut _)) == std::process::id()
}

fn process_id(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn find_window(parent: HWND, after: HWND, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(parent, after, class, PCWSTR::null()) }.ok()
}

fn write_style(
    window: HWND,
    index: WINDOW_LONG_PTR_INDEX,
    style: u32,
) -> Result<(), PlatformError> {
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if SetWindowLongW(window, index, style as i32) == 0 {
            let error = GetLastError();
            if error != ERROR_SUCCESS {
                return Err(PlatformError::Win32("SetWindowLongW", Error::from(error)));
            }
        }
    }
    Ok(())
}

struct RestoreDpi(DPI_AWARENESS_CONTEXT);

impl Drop for RestoreDpi {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}
