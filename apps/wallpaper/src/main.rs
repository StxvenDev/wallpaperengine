#[cfg(windows)]
mod desktop;

use anyhow::{Result, bail};
use std::{ffi::OsString, path::PathBuf};

const HELP: &str = "Wallpaper Engine para Windows\n\nUso: wallpaper [--preview] <archivo.png|jpg|gif|mp4|webm>\n\n--preview   Abrir el mismo fondo en una ventana de prueba.\n--help      Mostrar esta ayuda.\nCtrl+C      Salir y liberar el escritorio.";

#[derive(Debug, PartialEq)]
struct Options {
    file: PathBuf,
    preview: bool,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Options>> {
    let mut preview = false;
    let mut file = None;
    let mut literal = false;
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
        } else if !literal && (arg == "--help" || arg == "-h") {
            return Ok(None);
        } else if !literal && arg == "--preview" {
            preview = true;
        } else if !literal && arg.to_string_lossy().starts_with('-') {
            bail!("Opción desconocida: {}", arg.to_string_lossy());
        } else if file.replace(PathBuf::from(arg)).is_some() {
            bail!("Indica un solo archivo multimedia.");
        }
    }
    Ok(file.map(|file| Options { file, preview }))
}

fn main() -> Result<()> {
    let Some(options) = parse(std::env::args_os().skip(1))? else {
        println!("{HELP}");
        return Ok(());
    };
    #[cfg(windows)]
    {
        desktop::run(options)
    }
    #[cfg(not(windows))]
    {
        bail!(
            "La integración de escritorio requiere Windows 10/11: {}",
            options.file.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_paths_with_spaces_and_literal_dashes() -> Result<()> {
        let options = parse(["--preview", "--", "-mi fondo.png"].map(Into::into))?;
        assert_eq!(
            options,
            Some(Options {
                file: "-mi fondo.png".into(),
                preview: true
            })
        );
        Ok(())
    }
    #[test]
    fn rejects_multiple_inputs() {
        assert!(parse(["a.png", "b.jpg"].map(Into::into)).is_err());
    }
}
