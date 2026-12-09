use gb_core::{
    cartridge::Cartridge,
    gameboy::{DmgRevision, GameBoy},
    ppu::DmgDisplay,
};
use std::{env, fs, num::NonZeroU32, path::Path, process::ExitCode};

const MAX_CYCLES: u32 = 8 * 4_194_304;

enum Capture {
    Frame(NonZeroU32),
    Breakpoint,
}

fn load(rom: &Path, reference: &Path, display: DmgDisplay) -> Result<(GameBoy, Vec<u8>), String> {
    let cart = Cartridge::from_rom_file(rom).map_err(|error| format!("ROM: {error}"))?;
    let game_boy = GameBoy::with_dmg_hardware(cart, DmgRevision::DmgAbc, display);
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

fn run_until(game_boy: &mut GameBoy, capture: Capture) -> Result<(), String> {
    let mut elapsed = 0;
    let mut completed = 0;
    while elapsed < MAX_CYCLES {
        let (cycles, opcode) = game_boy.step_with_opcode();
        elapsed += u32::from(cycles);
        if elapsed > MAX_CYCLES {
            break;
        }
        if game_boy.take_frame_ready() {
            completed += 1;
        }
        let ready = match capture {
            Capture::Frame(frame) => completed == frame.get(),
            Capture::Breakpoint => opcode == Some(0x40),
        };
        if ready {
            return Ok(());
        }
    }

    let pc = game_boy.get_cpu().get_registers().pc;
    Err(format!(
        "timeout after {elapsed} T-cycles at PC {pc:#06x} ({completed} complete frames)"
    ))
}

fn usage() -> ExitCode {
    let scanline = if cfg!(feature = "scanline-trace") {
        " [--scanline LY]"
    } else {
        ""
    };
    eprintln!(
        "Usage: framebuffer [--display cpu-b|blob] ROM REFERENCE.shades FRAME|breakpoint{scanline}"
    );
    eprintln!("       framebuffer [--display cpu-b|blob] --capture-breakpoint ROM OUTPUT.shades");
    ExitCode::from(2)
}

#[cfg(feature = "scanline-trace")]
fn print_scanline_trace(game_boy: &GameBoy, expected: &[u8], ly: u8) {
    use gb_core::ppu::scanline_trace::ScanlineEvent;

    let row = usize::from(ly) * 160;
    for sample in game_boy.get_bus().scanline_trace() {
        let dot = sample.dot;
        match sample.event {
            ScanlineEvent::StatRequest => println!("LY={ly} dot={dot} STAT sets IF"),
            ScanlineEvent::StatVector => println!("LY={ly} dot={dot} CPU reaches STAT vector"),
            ScanlineEvent::BackgroundEnable(enabled) => {
                println!("LY={ly} dot={dot} LCDC.0={}", u8::from(enabled));
            }
            ScanlineEvent::Pixel { x, shade } => {
                let reference = expected[row + usize::from(x)];
                println!("LY={ly} dot={dot} pixel x={x} shade={shade} reference={reference}");
            }
        }
    }
}

fn main() -> ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let (display, arguments, profile) = match arguments.as_slice() {
        [flag, model, rest @ ..] if flag == "--display" => match model.to_str() {
            Some("cpu-b") => (DmgDisplay::CpuB, rest, "DMG-CPU B"),
            Some("blob") => (DmgDisplay::Blob, rest, "DMG-blob"),
            _ => return usage(),
        },
        rest => (DmgDisplay::default(), rest, "dmg-abc"),
    };
    if let [flag, rom, output] = arguments
        && flag == "--capture-breakpoint"
    {
        let path = Path::new(rom);
        let result = Cartridge::from_rom_file(path)
            .map_err(|error| error.to_string())
            .and_then(|cart| {
                let mut game_boy = GameBoy::with_dmg_hardware(cart, DmgRevision::DmgAbc, display);
                run_until(&mut game_boy, Capture::Breakpoint)?;
                fs::write(output, game_boy.framebuffer()).map_err(|error| error.to_string())
            });
        if let Err(error) = result {
            eprintln!("ERROR {profile} {} ({error})", path.display());
            return ExitCode::from(2);
        }
        return ExitCode::SUCCESS;
    }
    let [rom, reference, capture, extra @ ..] = arguments else {
        return usage();
    };
    #[cfg(feature = "scanline-trace")]
    let scanline = match extra {
        [] => None,
        [flag, line] if flag == "--scanline" => {
            let Some(ly) = line
                .to_str()
                .and_then(|line| line.parse::<u8>().ok())
                .filter(|&ly| ly < 144)
            else {
                eprintln!("Scanline must be between 0 and 143");
                return ExitCode::from(2);
            };
            Some(ly)
        }
        _ => return usage(),
    };
    #[cfg(not(feature = "scanline-trace"))]
    if !extra.is_empty() {
        return usage();
    }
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
    let (mut game_boy, expected) = match load(rom, Path::new(reference), display) {
        Ok(fixtures) => fixtures,
        Err(error) => {
            eprintln!("ERROR {profile} {} ({error})", rom.display());
            return ExitCode::from(2);
        }
    };
    #[cfg(feature = "scanline-trace")]
    if let Some(ly) = scanline {
        game_boy.get_mut_bus().start_scanline_trace(ly);
    }

    let result = run_until(&mut game_boy, mode).map(|()| {
        game_boy
            .framebuffer()
            .iter()
            .zip(&expected)
            .filter(|(actual, expected)| actual != expected)
            .count()
    });

    #[cfg(feature = "scanline-trace")]
    if let (Some(ly), Ok(_)) = (scanline, &result) {
        if game_boy.get_bus().scanline_trace().is_empty() {
            eprintln!("ERROR no timing events captured for scanline {ly}");
            return ExitCode::from(2);
        }
        print_scanline_trace(&game_boy, &expected, ly);
    }

    match result {
        Ok(0) => {
            println!(
                "PASS {profile} {} ({})",
                rom.display(),
                capture.to_string_lossy()
            );
            ExitCode::SUCCESS
        }
        Ok(mismatches) => {
            eprintln!(
                "FAIL {profile} {} (framebuffer differs at {mismatches} pixels)",
                rom.display()
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("TIMEOUT {profile} {} ({error})", rom.display());
            ExitCode::from(2)
        }
    }
}
