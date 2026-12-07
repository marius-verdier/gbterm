use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gb_core::cartridge::Cartridge;
use gb_core::gameboy::GameBoy;

#[cfg(unix)]
mod battery_save;
#[cfg(unix)]
mod terminal;

const SCREEN_WIDTH: usize = 160;
const SCREEN_HEIGHT: usize = 144;

const SAVE_EVERY: u64 = 30;
const MAX_FRAMES: u64 = 120;

fn save_framebuffer(
    path: &Path,
    framebuffer: &[u8; SCREEN_WIDTH * SCREEN_HEIGHT],
) -> std::io::Result<()> {
    let mut data = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT + 32);

    // PGM header.
    data.extend_from_slice(b"P5\n160 144\n255\n");

    for &shade in framebuffer {
        let luminance = match shade {
            0 => 255,
            1 => 170,
            2 => 85,
            3 => 0,
            _ => unreachable!("Invalid DMG shade: {shade}"),
        };

        data.push(luminance);
    }

    fs::write(path, data)
}

const USAGE: &str = "Usage: gbterm [--headless] <rom.gb>\n\
    Play a Game Boy ROM in a terminal with Kitty keyboard enhancement.\n\
    --headless exports four PGM frames to output/frames.\n";

enum Command {
    Help,
    Play(PathBuf),
    Headless(PathBuf),
}

impl Command {
    fn parse() -> io::Result<Self> {
        let mut args = env::args_os().skip(1);
        let first = args.next();
        let mut headless = false;
        let rom = match first.as_deref().and_then(|arg| arg.to_str()) {
            Some("-h" | "--help") if args.len() == 0 => return Ok(Self::Help),
            Some("--headless") => {
                headless = true;
                match args.next() {
                    Some(arg) if arg == "--" => args.next(),
                    Some(arg) if !arg.as_encoded_bytes().starts_with(b"-") => Some(arg),
                    _ => None,
                }
            }
            Some("--") => args.next(),
            _ => first.filter(|arg| !arg.as_encoded_bytes().starts_with(b"-")),
        };

        match rom.filter(|_| args.len() == 0).map(PathBuf::from) {
            Some(path) if headless => Ok(Self::Headless(path)),
            Some(path) => Ok(Self::Play(path)),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                USAGE.trim_end(),
            )),
        }
    }
}

fn load_game(path: &Path) -> io::Result<(GameBoy, String)> {
    let rom = fs::read(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("could not read ROM {}: {error}", path.display()),
        )
    })?;
    let cartridge = Cartridge::new(rom).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid or unsupported Game Boy ROM {}", path.display()),
        )
    })?;
    let title = cartridge.header().title.clone();
    Ok((GameBoy::new(cartridge), title))
}

fn run_headless(rom_path: &Path) -> io::Result<()> {
    println!("Loading ROM: {}", rom_path.display());
    let (mut gb, title) = load_game(rom_path)?;
    println!("ROM Title: {title}");

    // Keep generated files outside the project root.
    let output_dir = Path::new("output/frames");
    fs::create_dir_all(output_dir)?;

    let mut frame_number = 0u64;
    let mut step_count = 0u64;

    while frame_number < MAX_FRAMES {
        gb.step();
        step_count += 1;

        if !gb.take_frame_ready() {
            continue;
        }

        frame_number += 1;

        if frame_number.is_multiple_of(SAVE_EVERY) {
            let filename = format!("frame_{frame_number:04}.pgm");
            let path = output_dir.join(filename);

            save_framebuffer(&path, gb.framebuffer())?;

            println!(
                "Saved frame {frame_number} after {step_count} CPU steps -> {}",
                path.display()
            );
        }
    }
    println!("Done: {frame_number} frames, {step_count} CPU steps");

    Ok(())
}

#[cfg(unix)]
fn run_interactive(rom_path: &Path) -> io::Result<()> {
    let (mut game, _) = load_game(rom_path)?;
    let save_path = battery_save::path_for(rom_path);
    battery_save::load(&mut game, &save_path)?;
    terminal::play(&mut game)?;
    battery_save::write(&game, &save_path)
}

#[cfg(not(unix))]
fn run_interactive(_: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "play requires a supported Unix terminal. Use --headless to export PGM frames.",
    ))
}

fn run() -> io::Result<()> {
    match Command::parse()? {
        Command::Help => {
            print!("{USAGE}");
            Ok(())
        }
        Command::Play(path) => run_interactive(&path),
        Command::Headless(path) => run_headless(&path),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gbterm: {error}");
            ExitCode::FAILURE
        }
    }
}
