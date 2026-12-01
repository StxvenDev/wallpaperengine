use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
};
use winit::window::Window;

#[cfg(windows)]
pub(crate) mod windows;

pub(super) struct Picker {
    result: mpsc::Receiver<Result<Vec<PathBuf>>>,
    #[cfg(windows)]
    _lifetime: std::process::ChildStdin,
}

impl Picker {
    #[cfg(windows)]
    pub fn open(window: &Arc<Window>) -> Result<Self> {
        windows::start(window)
    }

    #[cfg(not(windows))]
    pub fn open(window: &Arc<Window>) -> Result<Self> {
        let (sender, result) = mpsc::channel();
        let window = window.clone();
        std::thread::Builder::new().spawn(move || {
            let files = rfd::FileDialog::new()
                .set_parent(window.as_ref())
                .set_title("Añadir fondos a la biblioteca")
                .add_filter(
                    "Fondos",
                    &[
                        "png", "jpg", "jpeg", "gif", "mp4", "m4v", "webm", "mkv", "mov",
                    ],
                )
                .pick_files()
                .unwrap_or_default();
            let _ = sender.send(Ok(files));
            window.request_redraw();
        })?;
        Ok(Self { result })
    }

    pub fn poll(&self) -> Option<Result<Vec<PathBuf>>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                "Se perdió la comunicación con el selector"
            ))),
        }
    }
}
