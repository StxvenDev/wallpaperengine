#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod controller;
#[cfg(windows)]
mod engine;
mod selection;

use anyhow::Result;
use selection::{Command, HELP};

fn main() -> Result<()> {
    #[cfg(windows)]
    {
        let mut args = std::env::args_os().skip(1);
        if args.next().as_deref() == Some(std::ffi::OsStr::new(wallpaper_ui::PICKER_ARGUMENT)) {
            return wallpaper_ui::run_picker(args);
        }
        wallpaper_platform::attach_parent_console();
    }
    let result = run();
    #[cfg(windows)]
    if let Err(error) = &result
        && !wallpaper_platform::console_available()
        && std::env::args_os().len() == 1
    {
        wallpaper_platform::show_launch_error(&format!("{error:#}"));
    }
    result
}

fn run() -> Result<()> {
    let command = selection::parse(std::env::args_os().skip(1))?;
    match command {
        Command::Help => println!("{HELP}"),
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
        active => controller::run(active)?,
        #[cfg(not(windows))]
        _ => anyhow::bail!("Se requiere Windows 10/11"),
    }
    Ok(())
}
