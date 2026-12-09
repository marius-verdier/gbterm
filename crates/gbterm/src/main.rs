use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use gb_core::cartridge::Cartridge;
use gb_core::gameboy::GameBoy;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod audio;
#[cfg(unix)]
mod battery_save;
#[cfg(unix)]
mod terminal;

const SCREEN_WIDTH: usize = 160;
const SCREEN_HEIGHT: usize = 144;

const SAVE_EVERY: u64 = 30;
const MAX_FRAMES: u64 = 120;

fn dmg_luminance(shade: u8) -> u8 {
    match shade {
        0 => 255,
        1 => 170,
        2 => 85,
        3 => 0,
        _ => unreachable!("Invalid DMG shade: {shade}"),
    }
}

fn save_framebuffer(
    path: &Path,
    framebuffer: &[u8; SCREEN_WIDTH * SCREEN_HEIGHT],
) -> std::io::Result<()> {
    let mut data = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT + 32);

    // PGM header.
    data.extend_from_slice(b"P5\n160 144\n255\n");

    data.extend(framebuffer.iter().copied().map(dmg_luminance));

    fs::write(path, data)
}

const DEFAULT_ROM_PATH: &str = "./rom/pokemon_red.gb";
const USAGE: &str = "Usage: gbterm [--headless | --mute] [rom.gb]\n\
    Play a Game Boy ROM in a terminal with Kitty keyboard enhancement.\n\
    The ROM path defaults to ./rom/pokemon_red.gb.\n\
    --mute plays silently using the normal game speed.\n\
    --headless exports four PGM frames to output/frames.\n";

enum Command {
    Help,
    Play(PathBuf, bool),
    Headless(PathBuf),
}

impl Command {
    fn parse() -> io::Result<Self> {
        let mut args = env::args_os().skip(1);
        let Some(first) = args.next() else {
            return Ok(Self::Play(DEFAULT_ROM_PATH.into(), false));
        };
        let mut headless = false;
        let mut mute = false;
        let rom = match first.to_str() {
            Some("-h" | "--help") if args.len() == 0 => return Ok(Self::Help),
            Some("--headless" | "--mute") => {
                headless = first == "--headless";
                mute = first == "--mute";
                match args.next() {
                    Some(arg) if arg == "--" => args.next(),
                    Some(arg) if !arg.as_encoded_bytes().starts_with(b"-") => Some(arg),
                    Some(_) => None,
                    None => Some(DEFAULT_ROM_PATH.into()),
                }
            }
            Some("--") => args.next(),
            _ if !first.as_encoded_bytes().starts_with(b"-") => Some(first),
            _ => None,
        };

        match rom.filter(|_| args.len() == 0).map(PathBuf::from) {
            Some(path) if headless => Ok(Self::Headless(path)),
            Some(path) => Ok(Self::Play(path, mute)),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                USAGE.trim_end(),
            )),
        }
    }
}

fn load_game(path: &Path) -> io::Result<(GameBoy, String)> {
    let cartridge = Cartridge::from_rom_file(path).map_err(|error| {
        let message = if error.kind() == io::ErrorKind::InvalidData {
            format!("invalid or unsupported Game Boy ROM {}", path.display())
        } else {
            format!("could not read ROM {}: {error}", path.display())
        };
        io::Error::new(error.kind(), message)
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
fn run_interactive(rom_path: &Path, mute: bool) -> io::Result<()> {
    let (mut game, _) = load_game(rom_path)?;
    let save_path = battery_save::path_for(rom_path);
    battery_save::load(&mut game, rom_path, &save_path)?;
    terminal::play(&mut game, mute)?;
    battery_save::write(&game, rom_path, &save_path)
}

#[cfg(not(unix))]
fn run_interactive(_: &Path, _: bool) -> io::Result<()> {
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
        Command::Play(path, mute) => run_interactive(&path, mute),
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
