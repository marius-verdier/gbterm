use std::env;
use std::error::Error;
use std::fs;
use std::path::Path;

use gb_core::cartridge::Cartridge;
use gb_core::gameboy::GameBoy;

const SCREEN_WIDTH: usize = 160;
const SCREEN_HEIGHT: usize = 144;

const SAVE_EVERY: u64 = 20;
const MAX_FRAMES: u64 = 1500;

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

fn main() -> Result<(), Box<dyn Error>> {
    let rom_path = env::args()
        .nth(1)
        .unwrap_or_else(|| "./rom/pokemon_red.gb".to_string());

    println!("Loading ROM: {rom_path}");

    let rom = fs::read(&rom_path)?;
    let cartridge = Cartridge::new(rom).unwrap();

    println!("ROM Title: {}", cartridge.header().title);

    let mut gb = GameBoy::new(cartridge);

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

        if frame_number % SAVE_EVERY == 0 {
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
