use anyhow::{Result, bail, ensure};
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Primary(PathBuf),
    Preview(PathBuf),
    Span(PathBuf),
    Assigned(BTreeMap<String, PathBuf>),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Monitors,
    Run(Choice),
    Library,
    Background,
}

pub const HELP: &str = "Wallpaper Engine para Windows

wallpaper                               Abrir la biblioteca y restaurar la sesión
wallpaper --background                  Restaurar los fondos en la bandeja
wallpaper <archivo>                     Fondo en el monitor principal
wallpaper --preview <archivo>           Vista previa en una ventana
wallpaper --list-monitors               Identificadores para --monitor
wallpaper --monitor ID <archivo> ...    Un fondo por monitor (repite --monitor)
wallpaper --span <archivo>              Una escena extendida en todos los monitores

Formatos: PNG, JPEG, GIF, MP4 y WebM. Para salir, usa la bandeja o Ctrl+C en la consola.";

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command> {
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return Ok(Command::Library);
    };
    let command = match first.to_str() {
        Some("-h" | "--help") => Command::Help,
        Some("--list-monitors") => Command::Monitors,
        Some("--background") => Command::Background,
        Some("--preview" | "--span" | "--") => {
            let mut file = args
                .next()
                .ok_or_else(|| anyhow::anyhow!("Falta el archivo"))?;
            if first != "--" && file == "--" {
                file = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Falta el archivo"))?;
            }
            let file = PathBuf::from(file);
            Command::Run(if first == "--preview" {
                Choice::Preview(file)
            } else if first == "--span" {
                Choice::Span(file)
            } else {
                Choice::Primary(file)
            })
        }
        Some("--monitor") => {
            let mut selections = BTreeMap::new();
            loop {
                let id = args
                    .next()
                    .and_then(|arg| arg.into_string().ok())
                    .ok_or_else(|| anyhow::anyhow!("Falta el identificador del monitor"))?;
                let file = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Falta el archivo para el monitor {id}"))?;
                ensure!(
                    selections.insert(id, PathBuf::from(file)).is_none(),
                    "Monitor repetido"
                );
                match args.next() {
                    None => break,
                    Some(flag) if flag == "--monitor" => {}
                    _ => bail!("Cada asignación debe comenzar con --monitor"),
                }
            }
            Command::Run(Choice::Assigned(selections))
        }
        _ if first.to_string_lossy().starts_with('-') => {
            bail!("Opción desconocida: {}", first.to_string_lossy())
        }
        _ => Command::Run(Choice::Primary(PathBuf::from(first))),
    };
    ensure!(args.next().is_none(), "Sobran argumentos");
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_literal_dashes_and_spaces() -> Result<()> {
        assert_eq!(
            parse(["--preview", "--", "-mi fondo.png"].map(Into::into))?,
            Command::Run(Choice::Preview("-mi fondo.png".into()))
        );
        Ok(())
    }

    #[test]
    fn monitor_assignments_are_distinct() -> Result<()> {
        let args = ["--monitor", "A", "first", "--monitor", "B", "second"];
        let Command::Run(Choice::Assigned(map)) = parse(args.map(Into::into))? else {
            bail!("Invalid mode");
        };
        assert_eq!(map.len(), 2);
        assert!(parse(["--monitor", "A", "1", "--monitor", "A", "2"].map(Into::into)).is_err());
        assert!(parse(["a.png", "b.png"].map(Into::into)).is_err());
        Ok(())
    }
}
