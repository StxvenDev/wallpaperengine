use super::Picker;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{OsStr, OsString},
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Shell::{
                Common::COMDLG_FILTERSPEC, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM,
                FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::GetWindowThreadProcessId,
        },
    },
    core::{HRESULT, w},
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

pub const PICKER_ARGUMENT: &str = "--pick-wallpaper-files";
type Reply = std::result::Result<Vec<Vec<u16>>, String>;

pub(super) fn start(window: &Arc<Window>) -> Result<Picker> {
    let RawWindowHandle::Win32(owner) = window.window_handle()?.as_raw() else {
        anyhow::bail!("La biblioteca carece de ventana Win32");
    };
    let mut child = Command::new(std::env::current_exe()?)
        .arg(PICKER_ARGUMENT)
        .arg(owner.hwnd.get().to_string())
        .arg(std::process::id().to_string())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW para compilaciones de consola.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("No se pudo iniciar el proceso del selector")?;
    // wait_with_output cierra el stdin que conserve Child. Su extremo de escritura debe vivir
    // exactamente lo que dure la solicitud en Settings, incluso si se cierra la biblioteca.
    let lifetime = child
        .stdin
        .take()
        .context("Falta la tubería del selector")?;
    let window = Arc::downgrade(window);
    let (sender, result) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let reply = (|| {
            let output = child.wait_with_output()?;
            ensure!(
                output.status.success(),
                "El proceso del selector terminó con código {:#010X}",
                output.status.code().unwrap_or(-1) as u32
            );
            decode(&output.stdout)
        })();
        let _ = sender.send(reply);
        if let Some(window) = window.upgrade() {
            window.request_redraw();
        }
    })?;
    Ok(Picker {
        result,
        _lifetime: lifetime,
    })
}

fn decode(bytes: &[u8]) -> Result<Vec<PathBuf>> {
    let reply: Reply =
        serde_json::from_slice(bytes).context("Respuesta incompleta o inválida del selector")?;
    Ok(reply
        .map_err(anyhow::Error::msg)?
        .into_iter()
        .map(|wide| PathBuf::from(OsString::from_wide(&wide)))
        .collect())
}

/// Entrada privada del proceso selector. stdin permanece abierto mientras viva el propietario.
pub fn run_picker(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let hwnd: isize = args
        .next()
        .as_deref()
        .and_then(OsStr::to_str)
        .context("Falta la ventana propietaria")?
        .parse()?;
    let pid: u32 = args
        .next()
        .as_deref()
        .and_then(OsStr::to_str)
        .context("Falta el proceso propietario")?
        .parse()?;
    ensure!(args.next().is_none(), "Argumentos inesperados del selector");
    std::thread::Builder::new().spawn(|| {
        let mut byte = [0];
        // El padre no envía datos. Al cerrar la biblioteca o terminar el proceso, se cierra la tubería.
        let _ = std::io::stdin().read_exact(&mut byte);
        std::process::exit(0);
    })?;
    let owner = HWND(hwnd as *mut _);
    let mut actual = 0;
    unsafe { GetWindowThreadProcessId(owner, Some(&mut actual)) };
    let reply: Reply = if actual == 0 || actual != pid {
        Err("La ventana propietaria del selector ya no existe".into())
    } else {
        pick_files(owner).map_err(|error| error.to_string())
    };
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &reply)?;
    stdout.flush()?;
    Ok(())
}

fn pick_files(owner: HWND) -> windows::core::Result<Vec<Vec<u16>>> {
    // El hijo usa un hilo STA propio. Cada referencia COM se libera antes de CoUninitialize.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(w!("Añadir fondos a la biblioteca"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Fondos"),
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.gif;*.mp4;*.m4v;*.webm;*.mkv;*.mov"),
            }])?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
            if let Err(error) = dialog.Show(owner) {
                if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                    return Ok(Vec::new());
                }
                return Err(error);
            }
            let items = dialog.GetResults()?;
            let mut paths = Vec::new();
            for index in 0..items.GetCount()? {
                let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                paths.push(name.as_wide().to_vec());
                CoTaskMemFree(Some(name.as_ptr().cast()));
            }
            Ok(paths)
        })();
        CoUninitialize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[test]
    fn paths_survive_the_pipe_exactly() -> Result<()> {
        let paths = vec![
            PathBuf::from("C:\\Mis fondos\\noche 🌓.png"),
            PathBuf::from(OsString::from_wide(&[0xD800, 34, 10, 46, 103, 105, 102])),
        ];
        let wire: Reply = Ok(paths
            .iter()
            .map(|p| p.as_os_str().encode_wide().collect())
            .collect());
        let encoded = serde_json::to_vec(&wire)?;
        assert_eq!(decode(&encoded)?, paths);
        Ok(())
    }

    #[test]
    fn cancellation_errors_and_truncated_responses_are_distinct() -> Result<()> {
        assert!(decode(br#"{"Ok":[]}"#)?.is_empty());
        let error = decode(br#"{"Err":"Fallo del selector"}"#).expect_err("error del hijo");
        assert_eq!(error.to_string(), "Fallo del selector");
        assert!(decode(br#"{"Ok":[["#).is_err());
        Ok(())
    }
}
