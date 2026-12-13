use std::io;
use std::process::ExitCode;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod bindings;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod config;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod desktop;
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
    use std::ffi::OsString;
    use std::path::Path;

    const USAGE: &str = "Usage: gbterm-gui [--mute] [--] <rom.gb>";
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let path_arg = |arg: &OsString| !arg.as_encoded_bytes().starts_with(b"-");
    let (rom, mute) = match args.as_slice() {
        [help] if help == "-h" || help == "--help" => {
            println!("{USAGE}");
            return Ok(());
        }
        [rom] if path_arg(rom) => (rom, false),
        [separator, rom] if separator == "--" => (rom, false),
        [flag, rom] if flag == "--mute" && path_arg(rom) => (rom, true),
        [flag, separator, rom] if flag == "--mute" && separator == "--" => (rom, true),
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, USAGE)),
    };
    desktop::run(gbterm::GameFile::open(Path::new(rom))?, mute)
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
