use std::io;
use std::process::ExitCode;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod bindings;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod config;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod desktop;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod library;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod menu;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod overlay;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod pixels;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod settings;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod worker;

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run() -> io::Result<()> {
    let Some(launch) = library::Launch::parse(std::env::args_os().skip(1))? else {
        return Ok(());
    };
    let game = launch
        .rom
        .as_deref()
        .map(gbterm::GameFile::open)
        .transpose()?;
    desktop::run(game, launch.directory, launch.mute)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn run() -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "desktop play requires macOS or Linux",
    ))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gbterm-gui: {error}");
            ExitCode::FAILURE
        }
    }
}
