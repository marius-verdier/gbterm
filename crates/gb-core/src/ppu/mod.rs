use crate::ppu::sprite::{Sprite, sprite_from_oam, sprite_visible_on_scanline};

mod sprite;

fn decode_tile_row(low: u8, high: u8) -> [u8; 8] {
    let mut pixels = [0; 8];
    for x in 0..8 {
        let bit = 7 - x;

        let low_bit = (low >> bit) & 1;
        let high_bit = (high >> bit) & 1;

        pixels[x] = (high_bit << 1) | low_bit;
    }

    pixels
}

fn decode_tile(data: &[u8; 16]) -> [[u8; 8]; 8] {
    let mut tile = [[0; 8]; 8];

    for y in 0..8 {
        let low = data[y * 2];
        let high = data[y * 2 + 1];

        tile[y] = decode_tile_row(low, high);
    }

    tile
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum PpuMode {
    HBlank = 0,
    VBlank = 1,
    OamScan = 2,
    Drawing = 3,
}

#[derive(Default)]
pub struct PpuTickResult {
    pub request_vblank: bool,
    pub request_stat: bool,
    pub render_scanline: bool,
}

pub struct Ppu {
    lcdc: u8,
    stat: u8,

    scy: u8,
    scx: u8,

    ly: u8,
    lyc: u8,

    bgp: u8,
    obp0: u8,
    obp1: u8,

    wy: u8,
    wx: u8,

    dot: u16,
    stat_irq_line: bool,

    framebuffer: [u8; 160 * 144],
}

impl Ppu {
    pub fn new() -> Self {
        Self {
            lcdc: 0,
            stat: 0,

            scy: 0,
            scx: 0,

            ly: 0,
            lyc: 0,

            bgp: 0,
            obp0: 0,
            obp1: 0,

            wy: 0,
            wx: 0,

            dot: 0,
            stat_irq_line: false,

            framebuffer: [0; 160 * 144],
        }
    }

    fn current_mode(&self) -> PpuMode {
        if !self.lcd_enabled() {
            return PpuMode::HBlank;
        }

        if self.ly >= 144 {
            return PpuMode::VBlank;
        }

        match self.dot {
            0..=79 => PpuMode::OamScan,
            80..=251 => PpuMode::Drawing,
            _ => PpuMode::HBlank,
        }
    }

    fn lcd_enabled(&self) -> bool {
        self.lcdc & 0x80 != 0
    }

    fn stat_irq_signal(&self) -> bool {
        if !self.lcd_enabled() {
            return false;
        }

        let mode = self.current_mode();

        let lyc_s = self.stat & 0x40 != 0 && self.ly == self.lyc;
        let mode_2_s = self.stat & 0x20 != 0 && mode == PpuMode::OamScan;
        let mode_1_s = self.stat & 0x10 != 0 && mode == PpuMode::VBlank;
        let mode_0_s = self.stat & 0x08 != 0 && mode == PpuMode::HBlank;

        lyc_s || mode_2_s || mode_1_s || mode_0_s
    }

    fn update_stat_irq(&mut self) -> bool {
        let new_line = self.stat_irq_signal();

        let request_interrupt = !self.stat_irq_line && new_line;
        self.stat_irq_line = new_line;

        request_interrupt
    }

    fn bg_tile_map_offset(&self) -> usize {
        if self.lcdc & 0x08 != 0 {
            0x1C00
        } else {
            0x1800
        }
    }

    fn window_tile_map_offset(&self) -> usize {
        if self.lcdc & 0x40 != 0 {
            0x1C00
        } else {
            0x1800
        }
    }

    fn tile_data_offset(&self, tile_id: u8) -> usize {
        if self.lcdc & 0x10 != 0 {
            tile_id as usize * 16
        } else {
            let signed_id = tile_id as i8 as i16;

            (0x1000i16 + signed_id * 16) as usize
        }
    }

    pub fn read_register(&self, address: u16) -> u8 {
        match address {
            0xFF40 => self.lcdc,
            0xFF41 => {
                let coincidence = if self.ly == self.lyc { 0x04 } else { 0x00 };

                0x80 | (self.stat & 0x78) | coincidence | self.current_mode() as u8
            }
            0xFF42 => self.scy,
            0xFF43 => self.scx,
            0xFF44 => self.ly,
            0xFF45 => self.lyc,

            0xFF47 => self.bgp,
            0xFF48 => self.obp0,
            0xFF49 => self.obp1,
            0xFF4A => self.wy,
            0xFF4B => self.wx,

            _ => unreachable!("Invalid PPU register: {address:#06X}"),
        }
    }

    pub fn write_register(&mut self, address: u16, value: u8) -> bool {
        match address {
            0xFF40 => {
                self.lcdc = value;

                if !self.lcd_enabled() {
                    self.ly = 0;
                    self.dot = 0;
                }
            }
            0xFF41 => self.stat = value & 0x78,
            0xFF42 => self.scy = value,
            0xFF43 => self.scx = value,

            // Writing LY resets the scanline counter.
            0xFF44 => self.ly = 0,

            0xFF45 => self.lyc = value,

            0xFF47 => self.bgp = value,
            0xFF48 => self.obp0 = value,
            0xFF49 => self.obp1 = value,
            0xFF4A => self.wy = value,
            0xFF4B => self.wx = value,

            _ => unreachable!("Invalid PPU register: {address:#06X}"),
        }

        self.update_stat_irq()
    }

    pub fn tick(&mut self) -> PpuTickResult {
        let mut result = PpuTickResult::default();

        if !self.lcd_enabled() {
            return result;
        }

        self.dot += 1;

        if self.ly < 144 && self.dot == 252 {
            result.render_scanline = true;
        }

        if self.dot == 456 {
            self.dot = 0;

            self.ly += 1;

            if self.ly == 144 {
                result.request_vblank = true;
            }

            if self.ly == 154 {
                self.ly = 0;
            }
        }

        result.request_stat = self.update_stat_irq();

        result
    }

    pub fn cpu_can_access_vram(&self) -> bool {
        self.current_mode() != PpuMode::Drawing
    }

    pub fn cpu_can_access_oam(&self) -> bool {
        !matches!(self.current_mode(), PpuMode::OamScan | PpuMode::Drawing)
    }

    fn background_pixel(&self, vram: &[u8; 0x2000], screen_x: u8, screen_y: u8) -> u8 {
        let bg_x = screen_x.wrapping_add(self.scx);
        let bg_y = screen_y.wrapping_add(self.scy);

        let tile_x = (bg_x / 8) as usize;
        let tile_y = (bg_y / 8) as usize;

        let map_offset = self.bg_tile_map_offset() + tile_y * 32 + tile_x;

        let tile_id = vram[map_offset];

        let tile_offset = self.tile_data_offset(tile_id);

        let row = (bg_y % 8) as usize;

        let low = vram[tile_offset + row * 2];
        let high = vram[tile_offset + row * 2 + 1];

        let bit = 7 - (bg_x % 8);

        let low_bit = (low >> bit) & 1;
        let high_bit = (high >> bit) & 1;

        (high_bit << 1) | low_bit
    }

    fn window_pixel(&self, vram: &[u8; 0x2000], screen_x: u8, screen_y: u8) -> u8 {
        let window_x = screen_x.wrapping_add(7).wrapping_sub(self.wx);

        let window_y = screen_y.wrapping_sub(self.wy);

        let tile_x = (window_x / 8) as usize;
        let tile_y = (window_y / 8) as usize;

        let map_offset = self.window_tile_map_offset() + tile_y * 32 + tile_x;

        let tile_id = vram[map_offset];

        let tile_offset = self.tile_data_offset(tile_id);

        let row = (window_y % 8) as usize;

        let low = vram[tile_offset + row * 2];
        let high = vram[tile_offset + row * 2 + 1];

        let bit = 7 - (window_x % 8);

        let low_bit = (low >> bit) & 1;
        let high_bit = (high >> bit) & 1;

        (high_bit << 1) | low_bit
    }

    fn bg_palette_color(&self, color_id: u8) -> u8 {
        let shift = color_id * 2;

        (self.bgp >> shift) & 0b11
    }

    fn set_pixel(&mut self, x: u8, y: u8, shade: u8) {
        if x >= 160 || y >= 144 {
            return;
        }

        let index = y as usize * 160 + x as usize;

        self.framebuffer[index] = shade;
    }

    fn window_visible_at(&self, x: u8, y: u8) -> bool {
        let window_enabled = self.lcdc & 0x20 != 0;
        let bg_enabled = self.lcdc & 0x01 != 0;

        window_enabled && bg_enabled && y >= self.wy && (x as u16 + 7) >= self.wx as u16
    }

    pub fn framebuffer(&self) -> &[u8; 160 * 144] {
        &self.framebuffer
    }

    fn render_background_pixel(&mut self, vram: &[u8; 0x2000], x: u8, y: u8) {
        let color_id = self.background_pixel(vram, x, y);

        let shade = self.bg_palette_color(color_id);

        self.set_pixel(x, y, shade);
    }

    fn sprites_on_scanline(&self, oam: &[u8; 0xA0]) -> Vec<Sprite> {
        let mut sprites = Vec::with_capacity(10);

        for index in 0..40 {
            let sprite = sprite_from_oam(oam, index);

            if sprite_visible_on_scanline(sprite, self.ly) {
                sprites.push(sprite);

                if sprites.len() == 10 {
                    break;
                }
            }
        }

        sprites
    }

    fn obj_palette_color(&self, sprite: Sprite, color_id: u8) -> u8 {
        let palette = if sprite.attributes & 0x10 != 0 {
            self.obp1
        } else {
            self.obp0
        };

        let shift = color_id * 2;

        (palette >> shift) & 0b11
    }

    fn render_sprites(&mut self, vram: &[u8; 0x2000], oam: &[u8; 0xA0]) {
        // LCDC bit 1 controls OBJ rendering.
        if self.lcdc & 0x02 == 0 {
            return;
        }

        let mut sprites = self.sprites_on_scanline(oam);

        // On DMG, smaller X has priority.
        // If X is equal, lower OAM index has priority.
        sprites.sort_by_key(|sprite| (sprite.x, sprite.oam_index));

        // Draw lower-priority sprites first.
        for sprite in sprites.into_iter().rev() {
            let sprite_x = sprite.x as i16 - 8;
            let sprite_y = sprite.y as i16 - 16;

            let row = self.ly as i16 - sprite_y;

            if !(0..8).contains(&row) {
                continue;
            }

            // OBJ tile data always starts at 0x8000.
            let tile_offset = sprite.tile as usize * 16;

            let low = vram[tile_offset + row as usize * 2];

            let high = vram[tile_offset + row as usize * 2 + 1];

            for pixel_x in 0..8i16 {
                let screen_x = sprite_x + pixel_x;

                if !(0..160).contains(&screen_x) {
                    continue;
                }

                let bit = 7 - pixel_x as u8;

                let low_bit = (low >> bit) & 1;
                let high_bit = (high >> bit) & 1;

                let color_id = (high_bit << 1) | low_bit;

                // OBJ color 0 is transparent.
                if color_id == 0 {
                    continue;
                }

                let shade = self.obj_palette_color(sprite, color_id);

                self.set_pixel(screen_x as u8, self.ly, shade);
            }
        }
    }

    pub(crate) fn render_scanline(&mut self, vram: &[u8; 0x2000], oam: &[u8; 0xA0]) {
        if self.ly >= 144 {
            return;
        }

        for x in 0..160u8 {
            let color_id = if self.window_visible_at(x, self.ly) {
                self.window_pixel(vram, x, self.ly)
            } else if self.lcdc & 0x01 != 0 {
                self.background_pixel(vram, x, self.ly)
            } else {
                // BG disabled in DMG mode
                0
            };

            let shade = self.bg_palette_color(color_id);

            self.set_pixel(x, self.ly, shade);
        }

        self.render_sprites(vram, oam);
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn ly_wraps_after_154_scanlines() {
        let mut ppu = Ppu::new();

        // Enable LCD.
        ppu.write_register(0xFF40, 0x80);

        for _ in 0..(456 * 153) {
            ppu.tick();
        }

        assert_eq!(ppu.read_register(0xFF44), 153);

        for _ in 0..456 {
            ppu.tick();
        }

        assert_eq!(ppu.read_register(0xFF44), 0);
    }

    #[test]
    fn ly_does_not_advance_when_lcd_is_disabled() {
        let mut ppu = Ppu::new();

        for _ in 0..1000 {
            ppu.tick();
        }

        assert_eq!(ppu.read_register(0xFF44), 0);
    }

    #[test]
    fn ppu_moves_through_visible_line_modes() {
        let mut ppu = Ppu::new();

        ppu.write_register(0xFF40, 0x80);

        // Start of line: Mode 2.
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 2);

        for _ in 0..80 {
            ppu.tick();
        }

        // Drawing starts after 80 dots.
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 3);

        for _ in 0..172 {
            ppu.tick();
        }

        // HBlank starts after Mode 3.
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 0);

        for _ in 0..204 {
            ppu.tick();
        }

        // Next visible line starts in Mode 2.
        assert_eq!(ppu.read_register(0xFF44), 1);
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 2);
    }

    #[test]
    fn ppu_requests_vblank_when_line_144_starts() {
        let mut ppu = Ppu::new();

        ppu.write_register(0xFF40, 0x80);

        for _ in 0..(456 * 143) {
            let result = ppu.tick();
            assert!(!result.request_vblank);
        }

        assert_eq!(ppu.read_register(0xFF44), 143);

        for _ in 0..455 {
            let result = ppu.tick();
            assert!(!result.request_vblank);
        }

        let result = ppu.tick();

        assert!(result.request_vblank);
        assert_eq!(ppu.read_register(0xFF44), 144);
        assert_eq!(ppu.read_register(0xFF41) & 0b11, 1);
    }

    #[test]
    fn decodes_full_tile() {
        let data = [
            0xFF, 0x00, // Row 0: color 1
            0x00, 0xFF, // Row 1: color 2
            0xFF, 0xFF, // Row 2: color 3
            0x00, 0x00, // Row 3: color 0
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];

        let tile = decode_tile(&data);

        assert_eq!(tile[0], [1; 8]);
        assert_eq!(tile[1], [2; 8]);
        assert_eq!(tile[2], [3; 8]);
        assert_eq!(tile[3], [0; 8]);
    }

    #[test]
    fn signed_tile_addressing_uses_9000_as_base() {
        let mut ppu = Ppu::new();

        // LCDC bit 4 = 0: signed addressing.
        ppu.write_register(0xFF40, 0x00);

        assert_eq!(ppu.tile_data_offset(0x00), 0x1000);
        assert_eq!(ppu.tile_data_offset(0x01), 0x1010);
        assert_eq!(ppu.tile_data_offset(0xFF), 0x0FF0);
        assert_eq!(ppu.tile_data_offset(0x80), 0x0800);
    }

    #[test]
    fn background_pixel_applies_scroll() {
        let mut ppu = Ppu::new();
        let mut vram = [0u8; 0x2000];

        ppu.write_register(0xFF40, 0x10);

        // Scroll 8 pixels right: screen x=0 now sees tile column 1.
        ppu.write_register(0xFF43, 8);

        // Tile map entry (1, 0) -> tile 2.
        vram[0x1800 + 1] = 2;

        // Tile 2, first pixel = color 2.
        vram[32] = 0b0000_0000;
        vram[33] = 0b1000_0000;

        assert_eq!(ppu.background_pixel(&vram, 0, 0), 2);
    }

    #[test]
    fn renders_background_pixel_into_framebuffer() {
        let mut ppu = Ppu::new();
        let mut vram = [0u8; 0x2000];

        // Unsigned tile addressing.
        ppu.write_register(0xFF40, 0x10);

        // Natural palette mapping.
        ppu.write_register(0xFF47, 0b1110_0100);

        // Top-left tile map entry -> tile 1.
        vram[0x1800] = 1;

        // First pixel of tile 1 = color ID 3.
        vram[16] = 0b1000_0000;
        vram[17] = 0b1000_0000;

        ppu.render_background_pixel(&vram, 0, 0);

        assert_eq!(ppu.framebuffer()[0], 3);
    }
}
