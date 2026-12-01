use windows::{
    Win32::{
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleCP},
        UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
    },
    core::{HSTRING, w},
};

/// Conserva la salida y Ctrl+C al lanzar el ejecutable de escritorio desde una terminal.
pub fn attach_parent_console() {
    if !console_available() {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

pub fn console_available() -> bool {
    unsafe { GetConsoleCP() != 0 }
}

/// Muestra un fallo de arranque cuando no hay consola ni una biblioteca donde presentarlo.
pub fn show_launch_error(message: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            w!("Wallpaper Engine"),
            MB_OK | MB_ICONERROR,
        )
    };
}
