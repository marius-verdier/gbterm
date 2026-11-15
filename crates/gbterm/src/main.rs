use gb_core::{cartridge::Cartridge, gameboy::GameBoy};

fn save_framebuffer(path: &str, framebuffer: &[u8; 160 * 144]) -> std::io::Result<()> {
    let mut data = Vec::with_capacity(160 * 144 + 32);

    // PGM header.
    data.extend_from_slice(b"P5\n160 144\n255\n");

    for &shade in framebuffer {
        let luminance = match shade {
            0 => 255,
            1 => 170,
            2 => 85,
            3 => 0,
            _ => unreachable!(),
        };

        data.push(luminance);
    }

    std::fs::write(path, data)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap();

    let cartridge = Cartridge::from_rom_file(path).unwrap();
    let title = cartridge.header().title.clone();
    let mut gb = GameBoy::new(cartridge);

    for _ in 0..120 {
        loop {
            gb.step();

            if gb.take_frame_ready() {
                break;
            }
        }
    }

    let (lcdc, bgp, scy, scx, wy, wx) = gb.debug_ppu_registers();

    println!(
        "LCDC={lcdc:#04X} BGP={bgp:#04X} SCY={scy:#04X} SCX={scx:#04X} WY={wy:#04X} WX={wx:#04X}"
    );
    save_framebuffer("frame.pgm", gb.framebuffer())?;
    println!("ROM Title: {}", title);

    let vram = gb.debug_vram();

    let non_zero = vram.iter().filter(|&&byte| byte != 0).count();

    println!("VRAM non-zero bytes: {non_zero}/8192");

    println!("BG map first bytes: {:02X?}", &vram[0x1800..0x1820]);

    println!("Window map first bytes: {:02X?}", &vram[0x1C00..0x1C20]);

    println!("Tile 7F data: {:02X?}", &vram[0x17F0..0x1800]);
    Ok(())
}
