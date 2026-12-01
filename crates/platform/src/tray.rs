use std::{cell::Cell, rc::Rc};

use ::windows::{
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HINSTANCE, HWND, LPARAM,
            LRESULT, POINT, SetLastError, WPARAM,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{Error, PCWSTR, Result, w},
};

const CLASS: PCWSTR = w!("WallpaperEngine.Tray");
const TRAY_MESSAGE: u32 = WM_APP + 1;
const ICON_ID: u32 = 1;
const RETRY_TIMER: usize = 1;
// El SDK define NIN_KEYSELECT como NIN_SELECT | NINF_KEY.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum TrayAction {
    Settings = 1,
    TogglePause = 2,
    Exit = 3,
}

impl TrayAction {
    fn from_command(command: i32) -> Option<Self> {
        match command {
            1 => Some(Self::Settings),
            2 => Some(Self::TogglePause),
            3 => Some(Self::Exit),
            _ => None,
        }
    }
}

/// Icono del área de notificación. Se crea y destruye en el hilo del bucle de mensajes.
pub struct Tray {
    state: Rc<TrayState>,
}

struct TrayState {
    hwnd: Cell<HWND>,
    icon: HICON,
    taskbar_created: u32,
    version4: Cell<bool>,
    paused: Cell<bool>,
    callback: Box<dyn Fn(TrayAction) + Send + Sync>,
}

impl Tray {
    pub fn new(callback: impl Fn(TrayAction) + Send + Sync + 'static) -> Result<Self> {
        let module = unsafe { GetModuleHandleW(None)? };
        let instance = HINSTANCE(module.0);
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0
            && unsafe { GetLastError() } != ERROR_CLASS_ALREADY_EXISTS
        {
            return Err(Error::from_win32());
        }
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if taskbar_created == 0 {
            return Err(Error::from_win32());
        }
        let mut stock = SHSTOCKICONINFO {
            cbSize: size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        unsafe { SHGetStockIconInfo(SIID_IMAGEFILES, SHGSI_ICON | SHGSI_SMALLICON, &mut stock)? };
        let state = Rc::new(TrayState {
            hwnd: Cell::new(HWND::default()),
            icon: stock.hIcon,
            taskbar_created,
            version4: Cell::new(false),
            paused: Cell::new(false),
            callback: Box::new(callback),
        });
        // TaskbarCreated es un mensaje de difusión. Una ventana HWND_MESSAGE no lo recibe.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!("Wallpaper Engine"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                instance,
                None,
            )?
        };
        state.hwnd.set(hwnd);
        // La ventana conserva su propia referencia hasta WM_NCDESTROY.
        let window_state = Rc::into_raw(Rc::clone(&state));
        unsafe {
            SetLastError(ERROR_SUCCESS);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, window_state as isize);
            let error = GetLastError();
            if error != ERROR_SUCCESS {
                drop(Rc::from_raw(window_state));
                let _ = DestroyWindow(hwnd);
                return Err(error.into());
            }
        }
        state.install_icon();
        Ok(Self { state })
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.state.paused.set(paused);
    }
}

impl TrayState {
    fn icon_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd.get(),
            uID: ICON_ID,
            ..Default::default()
        }
    }

    fn install_icon(&self) {
        let mut data = self.icon_data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.hIcon = self.icon;
        data.uCallbackMessage = TRAY_MESSAGE;
        for (slot, ch) in data.szTip.iter_mut().zip("Wallpaper Engine".encode_utf16()) {
            *slot = ch;
        }
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
            {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                self.version4
                    .set(Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool());
                let _ = KillTimer(data.hWnd, RETRY_TIMER);
            } else {
                // Explorer puede anunciar TaskbarCreated antes de aceptar nuevos iconos.
                SetTimer(data.hWnd, RETRY_TIMER, 1500, None);
            }
        }
    }

    fn handle_icon(&self, wparam: WPARAM, lparam: LPARAM) {
        let event = lparam.0 as u32 & 0xffff;
        match event {
            WM_CONTEXTMENU | WM_RBUTTONUP if (event == WM_CONTEXTMENU) == self.version4.get() => {
                let mut point = POINT::default();
                if self.version4.get() {
                    point.x = (wparam.0 as i16) as i32;
                    point.y = ((wparam.0 >> 16) as i16) as i32;
                } else if unsafe { GetCursorPos(&mut point) }.is_err() {
                    return;
                }
                if let Err(error) = self.show_menu(point) {
                    eprintln!("No se pudo abrir el menú: {error}");
                }
            }
            NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONDBLCLK => (self.callback)(TrayAction::Settings),
            _ => {}
        }
    }

    fn show_menu(&self, point: POINT) -> Result<()> {
        let menu = Menu(unsafe { CreatePopupMenu()? });
        let pause = if self.paused.get() {
            w!("Reanudar")
        } else {
            w!("Pausar")
        };
        let hwnd = self.hwnd.get();
        unsafe {
            AppendMenuW(
                menu.0,
                MF_STRING,
                TrayAction::Settings as usize,
                w!("Cambiar fondo…"),
            )?;
            AppendMenuW(menu.0, MF_STRING, TrayAction::TogglePause as usize, pause)?;
            AppendMenuW(menu.0, MF_SEPARATOR, 0, None)?;
            AppendMenuW(menu.0, MF_STRING, TrayAction::Exit as usize, w!("Salir"))?;
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenu(menu.0, TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, None);
            // El mensaje permite que el menú se descarte al siguiente clic fuera.
            if self.hwnd.get() == hwnd {
                let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                let _ = Shell_NotifyIconW(NIM_SETFOCUS, &self.icon_data());
            }
            Ok(())
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const TrayState;
    if !ptr.is_null() {
        // El menú tiene un bucle anidado. Conservamos el estado aunque su dueño
        // se destruya mientras Windows envía otro mensaje o ejecuta el callback.
        unsafe { Rc::increment_strong_count(ptr) };
        let state = unsafe { Rc::from_raw(ptr) };
        match msg {
            msg if msg == state.taskbar_created || (msg == WM_TIMER && wparam.0 == RETRY_TIMER) => {
                state.install_icon();
                return LRESULT(0);
            }
            WM_COMMAND if lparam.0 == 0 => {
                if let Some(action) = TrayAction::from_command((wparam.0 & 0xffff) as i32) {
                    (state.callback)(action);
                }
                return LRESULT(0);
            }
            TRAY_MESSAGE => {
                state.handle_icon(wparam, lparam);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = KillTimer(hwnd, RETRY_TIMER);
                    let _ = Shell_NotifyIconW(NIM_DELETE, &state.icon_data());
                    drop(Rc::from_raw(ptr));
                }
                state.hwnd.set(HWND::default());
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let hwnd = self.state.hwnd.get();
        if !hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for TrayState {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}

struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_commands_route_to_actions_and_dismissal_is_ignored() {
        for action in [
            TrayAction::Settings,
            TrayAction::TogglePause,
            TrayAction::Exit,
        ] {
            assert_eq!(TrayAction::from_command(action as i32), Some(action));
        }
        assert_eq!(TrayAction::from_command(0), None);
    }
}
