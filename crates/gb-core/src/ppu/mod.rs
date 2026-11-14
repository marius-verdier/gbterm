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
}
