use anyhow::{Context, Result, bail};
use std::{
    ffi::OsString,
    fs,
    io::ErrorKind,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize, IPersistFile,
            },
            LibraryLoader::{GetModuleFileNameW, GetModuleHandleW},
        },
        UI::Shell::{
            FOLDERID_Startup, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
        },
    },
    core::{HSTRING, Interface, w},
};

/// Registra o retira un acceso directo de la carpeta Inicio del usuario actual.
pub fn set_autostart(enabled: bool) -> Result<()> {
    // El hilo de UI puede tener otro modelo COM. La tarea corta posee su apartamento.
    std::thread::spawn(move || {
        let _apartment = Apartment::new()?;
        let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, None) }?;
        let folder = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
        unsafe { CoTaskMemFree(Some(raw.0.cast())) };
        let executable = std::env::current_exe()?;
        let working = runtime_directory()
            .or_else(|| executable.parent().map(Path::to_owned))
            .context("Falta el directorio del ejecutable")?;
        update_link(&folder, enabled, &executable, &working)
    })
    .join()
    .map_err(|_| anyhow::anyhow!("No se pudo completar el ajuste de inicio"))?
}

fn runtime_directory() -> Option<PathBuf> {
    // El directorio de trabajo permite al cargador encontrar también un runtime privado.
    let module = unsafe { GetModuleHandleW(w!("gstreamer-1.0-0.dll")) }.ok()?;
    let mut buf = vec![0; 32768];
    let len = unsafe { GetModuleFileNameW(module, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    PathBuf::from(OsString::from_wide(&buf[..len]))
        .parent()
        .map(Path::to_owned)
}

fn update_link(folder: &Path, enabled: bool, executable: &Path, working: &Path) -> Result<()> {
    let name = "Wallpaper Engine (Rust).lnk";
    let destination = folder.join(name);
    if !enabled {
        return match fs::remove_file(&destination) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result.context("No se pudo quitar el acceso directo de Inicio"),
        };
    }
    let temporary = tempfile::tempdir_in(folder)?;
    let staged = temporary.path().join(name);
    let shell: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
    unsafe {
        shell.SetPath(&HSTRING::from(executable.as_os_str()))?;
        shell.SetArguments(w!("--background"))?;
        shell.SetWorkingDirectory(&HSTRING::from(working.as_os_str()))?;
        shell.SetDescription(w!("Fondos de escritorio animados"))?;
        let file: IPersistFile = shell.cast()?;
        file.Save(&HSTRING::from(staged.as_os_str()), true)?;
    }
    fs::rename(staged, destination)?;
    Ok(())
}

struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() {
            bail!("No se pudo iniciar COM: {}", hr.message());
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn creates_replaces_and_removes_shortcut_in_temporary_directory() -> Result<()> {
        let _apartment = Apartment::new()?;
        let dir = tempfile::tempdir()?;
        let exe = std::env::current_exe()?;
        update_link(dir.path(), true, &exe, dir.path())?;
        update_link(dir.path(), true, &exe, dir.path())?;
        let link = dir.path().join("Wallpaper Engine (Rust).lnk");
        assert!(fs::metadata(&link)?.len() > 64);
        update_link(dir.path(), false, &exe, dir.path())?;
        update_link(dir.path(), false, &exe, dir.path())?;
        assert!(!link.exists());
        Ok(())
    }
}
