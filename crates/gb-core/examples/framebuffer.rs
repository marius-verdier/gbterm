use gb_core::{cartridge::Cartridge, gameboy::GameBoy};
use std::{env, fs, num::NonZeroU32, path::Path, process::ExitCode};

const MAX_CYCLES: u32 = 8 * 4_194_304;

fn compare(rom: &Path, reference: &Path, frame: NonZeroU32) -> Result<(), String> {
    let cart = Cartridge::from_rom_file(rom).map_err(|error| format!("ROM: {error}"))?;
    let mut game_boy = GameBoy::new(cart);
    let expected = fs::read(reference)
        .map_err(|error| format!("reference {}: {error}", reference.display()))?;
    if expected.len() != game_boy.framebuffer().len() || expected.iter().any(|&shade| shade > 3) {
        return Err(format!(
            "invalid reference shades in {}",
            reference.display()
        ));
    }

    let mut elapsed = 0;
    let mut completed = 0;
    while elapsed < MAX_CYCLES {
        elapsed += u32::from(game_boy.step());
        if game_boy.take_frame_ready() {
            completed += 1;
        }
        if completed == frame.get() {
            let mismatches = game_boy
                .framebuffer()
                .iter()
                .zip(expected)
                .filter(|(actual, expected)| **actual != *expected)
                .count();
            if mismatches != 0 {
                return Err(format!("frame {frame} differs at {mismatches} pixels"));
            }
            return Ok(());
        }
    }

    let pc = game_boy.get_cpu().get_registers().pc;
    Err(format!(
        "timeout after {elapsed} T-cycles at PC {pc:#06x} ({completed}/{frame} complete frames)"
    ))
}

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let [rom, reference, frame] = arguments.as_slice() else {
        eprintln!("Usage: framebuffer ROM REFERENCE.shades FRAME");
        return ExitCode::FAILURE;
    };
    let Some(frame) = frame.to_str().and_then(|n| n.parse::<NonZeroU32>().ok()) else {
        eprintln!("FRAME must be a positive integer");
        return ExitCode::FAILURE;
    };
    let rom = Path::new(rom);
    match compare(rom, Path::new(reference), frame) {
        Ok(()) => {
            println!("PASS dmg-abc {} (frame {frame})", rom.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("FAIL dmg-abc {} ({error})", rom.display());
            ExitCode::FAILURE
        }
    }
}
