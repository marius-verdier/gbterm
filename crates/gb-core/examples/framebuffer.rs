use gb_core::{cartridge::Cartridge, gameboy::GameBoy};
use std::{env, fs, num::NonZeroU32, path::Path, process::ExitCode};

const MAX_CYCLES: u32 = 8 * 4_194_304;

enum Capture {
    Frame(NonZeroU32),
    Breakpoint,
}

fn load(rom: &Path, reference: &Path) -> Result<(GameBoy, Vec<u8>), String> {
    let cart = Cartridge::from_rom_file(rom).map_err(|error| format!("ROM: {error}"))?;
    let game_boy = GameBoy::new(cart);
    let expected = fs::read(reference)
        .map_err(|error| format!("reference {}: {error}", reference.display()))?;
    if expected.len() != game_boy.framebuffer().len() || expected.iter().any(|&shade| shade > 3) {
        return Err(format!(
            "invalid reference shades in {}",
            reference.display()
        ));
    }

    Ok((game_boy, expected))
}

fn compare(mut game_boy: GameBoy, expected: &[u8], capture: Capture) -> Result<usize, String> {
    let mut elapsed = 0;
    let mut completed = 0;
    while elapsed < MAX_CYCLES {
        let (cycles, opcode) = game_boy.step_with_opcode();
        elapsed += u32::from(cycles);
        if game_boy.take_frame_ready() {
            completed += 1;
        }
        let ready = match capture {
            Capture::Frame(frame) => completed == frame.get(),
            Capture::Breakpoint => opcode == Some(0x40),
        };
        if ready {
            return Ok(game_boy
                .framebuffer()
                .iter()
                .zip(expected)
                .filter(|(actual, expected)| **actual != **expected)
                .count());
        }
    }

    let pc = game_boy.get_cpu().get_registers().pc;
    Err(format!(
        "timeout after {elapsed} T-cycles at PC {pc:#06x} ({completed} complete frames)"
    ))
}

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let [rom, reference, capture] = arguments.as_slice() else {
        eprintln!("Usage: framebuffer ROM REFERENCE.shades FRAME|breakpoint");
        return ExitCode::from(2);
    };
    let mode = match capture.to_str() {
        Some("breakpoint") => Capture::Breakpoint,
        Some(value) => match value.parse::<NonZeroU32>() {
            Ok(frame) => Capture::Frame(frame),
            Err(_) => {
                eprintln!("FRAME must be a positive integer or 'breakpoint'");
                return ExitCode::from(2);
            }
        },
        None => return ExitCode::from(2),
    };
    let rom = Path::new(rom);
    let (game_boy, expected) = match load(rom, Path::new(reference)) {
        Ok(fixtures) => fixtures,
        Err(error) => {
            eprintln!("ERROR dmg-abc {} ({error})", rom.display());
            return ExitCode::from(2);
        }
    };
    match compare(game_boy, &expected, mode) {
        Ok(0) => {
            println!(
                "PASS dmg-abc {} ({})",
                rom.display(),
                capture.to_string_lossy()
            );
            ExitCode::SUCCESS
        }
        Ok(mismatches) => {
            eprintln!(
                "FAIL dmg-abc {} (framebuffer differs at {mismatches} pixels)",
                rom.display()
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("TIMEOUT dmg-abc {} ({error})", rom.display());
            ExitCode::from(2)
        }
    }
}
