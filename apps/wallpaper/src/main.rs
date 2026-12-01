#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod engine;
mod selection;

use anyhow::Result;
use selection::{Command, HELP};

fn main() -> Result<()> {
    let command = selection::parse(std::env::args_os().skip(1))?;
    match command {
        Command::Help | Command::Library | Command::Background => println!("{HELP}"),
        #[cfg(windows)]
        Command::Monitors => {
            for m in wallpaper_platform::enumerate_monitors()? {
                println!(
                    "{}\t{}\t{},{} {}x{}",
                    m.id, m.name, m.bounds.x, m.bounds.y, m.bounds.width, m.bounds.height
                );
            }
        }
        #[cfg(windows)]
        Command::Run(choice) => desktop::run(choice)?,
        #[cfg(not(windows))]
        _ => anyhow::bail!("Se requiere Windows 10/11"),
    }
    Ok(())
}
