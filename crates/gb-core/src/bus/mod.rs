mod constants;

#[cfg(test)]
pub(crate) mod test_utils;

use crate::{
    apu::{Apu, sampler::Sampler},
    cartridge::Cartridge,
    gameboy::DmgRevision,
    joypad::{Button, Joypad},
    ppu::{DmgDisplay, Ppu},
    serial::Serial,
    timer::Timer,
};
use constants::*;

pub struct Bus {
    cartridge: Cartridge,
    joypad: Joypad,
    timer: Timer,
    apu: Apu,
    pub(crate) sampler: Sampler,
    serial: Serial,
    ppu: Ppu,

    vram: [u8; 0x2000],
    wram: [u8; 0x2000],
    hram: [u8; 0x7F],

    oam: [u8; 0xA0],

    dma: u8,
    dma_active: bool,
    dma_source: u16,
    dma_index: u16,
    dma_ticks: u8,
    dma_start_delay: u8,
    dma_bus_value: u8,

    interrupt_enable: u8,
    interrupt_flag: u8,
    frame_ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    VBlank,  // 0
    LcdStat, // 1
    Timer,   // 2
    Serial,  // 3
    Joypad,  // 4
}

impl Interrupt {
    pub(crate) fn bit(&self) -> u8 {
        match self {
            Self::VBlank => 0,
            Self::LcdStat => 1,
            Self::Timer => 2,
            Self::Serial => 3,
            Self::Joypad => 4,
        }
    }

    pub(crate) fn vector(&self) -> u16 {
        match self {
            Self::VBlank => 0x0040,
            Self::LcdStat => 0x0048,
            Self::Timer => 0x0050,
            Self::Serial => 0x0058,
            Self::Joypad => 0x0060,
        }
    }
}

impl Bus {
    pub fn new(cartridge: Cartridge) -> Self {
        Self {
            cartridge,
            joypad: Joypad::new(),
            timer: Timer::new(),
            apu: Apu::new(),
            sampler: Sampler::default(),
            serial: Serial::new(),
            ppu: Ppu::new(),

            vram: [0u8; 0x2000],
            wram: [0u8; 0x2000],
            hram: [0u8; 0x7F],

            oam: [0u8; 0xA0],

            dma: 0u8,
            dma_active: false,
            dma_source: 0u16,
            dma_index: 0u16,
            dma_ticks: 0u8,
            dma_start_delay: 0,
            dma_bus_value: 0xFF,

            interrupt_enable: 0u8,
            interrupt_flag: 0u8,
            frame_ready: false,
        }
    }

    pub(crate) fn after_boot(
        cartridge: Cartridge,
        revision: DmgRevision,
        display: DmgDisplay,
    ) -> Self {
        let mut bus = Self::new(cartridge);
        let (divider, serial_clock, ly, dot) = match revision {
            DmgRevision::Dmg0 => (0x182C, 0x02C, 145, 200),
            DmgRevision::DmgAbc => (0xABC8, 0x1CC, 153, 400),
        };
        bus.timer = Timer::from_divider(divider);
        bus.serial = Serial::with_clock_phase(serial_clock);
        bus.apu = Apu::after_boot();
        bus.ppu = Ppu::after_boot(ly, dot, display);
        bus.load_boot_logo(revision);
        bus.joypad.write(0);
        bus.dma = 0xFF;
        bus.interrupt_flag = 1;
        bus
    }

    pub(crate) fn begin_lcdc_write(&mut self, value: u8) {
        self.ppu.begin_lcdc_write(value);
    }

    fn load_boot_logo(&mut self, revision: DmgRevision) {
        // Each header nibble encodes four pixels. The boot ROM doubles them
        // horizontally and vertically in the low bitplane of tiles 1–24.
        let mut offset = 0x10;
        for address in 0x104..=0x133 {
            let byte = self.read8(address);
            for nibble in [byte >> 4, byte & 0x0F] {
                let mut row = 0;
                for bit in (0..4).rev() {
                    row = (row << 2) | (3 * ((nibble >> bit) & 1));
                }
                self.vram[offset] = row;
                self.vram[offset + 2] = row;
                offset += 4;
            }
        }

        for tile in 0..24 {
            self.vram[0x1904 + (tile / 12) * 32 + tile % 12] = tile as u8 + 1;
        }
        if revision == DmgRevision::DmgAbc {
            let trademark = [0x3C, 0x42, 0xB9, 0xA5, 0xB9, 0xA5, 0x42, 0x3C];
            for (row, bits) in trademark.into_iter().enumerate() {
                self.vram[0x190 + row * 2] = bits;
            }
            self.vram[0x1910] = 25;
        }
    }

    fn start_dma(&mut self, value: u8) {
        self.dma = value;
        self.dma_start_delay = 8;
    }

    pub fn dma_active(&self) -> bool {
        self.dma_active
    }

    fn tick_dma(&mut self) {
        if self.dma_start_delay > 0 {
            self.dma_start_delay -= 1;
            if self.dma_start_delay == 0 {
                // The DMA source address decoder maps E000–FFFF to C000–DFFF.
                let page = if self.dma >= 0xE0 {
                    self.dma - 0x20
                } else {
                    self.dma
                };
                self.dma_source = u16::from(page) << 8;
                self.dma_index = 0;
                self.dma_ticks = 0;
                self.dma_active = true;
            }
        }
        if self.dma_active {
            if self.dma_ticks == 0 {
                if self.dma_index == 0xA0 {
                    self.dma_active = false;
                    return;
                }
                self.dma_bus_value = self.read8(self.dma_source + self.dma_index);
                self.oam[usize::from(self.dma_index)] = self.dma_bus_value;
                self.dma_index += 1;
            }
            self.dma_ticks = (self.dma_ticks + 1) & 3;
        }
    }

    pub fn read8(&self, address: u16) -> u8 {
        match address {
            0x0000..=0x7FFF => self.cartridge.read(address).unwrap_or(0xFF),
            VRAM_START..=VRAM_END => {
                let index = usize::from(address - VRAM_START);

                self.vram.get(index).copied().unwrap_or(0xFF)
            }
            0xA000..=0xBFFF => self.cartridge.read(address).unwrap_or(0xFF),
            WRAM_START..=WRAM_END => {
                let index = usize::from(address - WRAM_START);

                self.wram.get(index).copied().unwrap_or(0xFF)
            }
            ECHO_RAM_START..=ECHO_RAM_END => {
                let index = usize::from(address - ECHO_RAM_START);

                self.wram.get(index).copied().unwrap_or(0xFF)
            }
            HRAM_START..=HRAM_END => {
                let index = usize::from(address - HRAM_START);

                self.hram.get(index).copied().unwrap_or(0xFF)
            }
            OAM_START..=OAM_END => {
                let index = usize::from(address - OAM_START);

                self.oam.get(index).copied().unwrap_or(0xFF)
            }
            0xFEA0..=0xFEFF => 0xFF, // Unused memory space
            INTERRUPT_ENABLE_ADDRESS => self.interrupt_enable,
            INTERRUPT_FLAG_ADDRESS => self.interrupt_flag | 0xE0,
            JOYPAD_ADDRESS => self.joypad.read(),
            DIV_ADDRESS => self.timer.read_div(),
            TIMA_ADDRESS => self.timer.read_tima(),
            TMA_ADDRESS => self.timer.read_tma(),
            TAC_ADDRESS => self.timer.read_tac() | 0xF8,
            SERIAL_DATA_ADDRESS => self.serial.read_data(),
            SERIAL_CONTROL_ADDRESS => self.serial.read_control(),
            0xFF10..=0xFF26 | 0xFF30..=0xFF3F => self.apu.read(address),
            PPU_START_ADDRESS..=PPU_GAP_START_ADDRESS => self.ppu.read_register(address),
            DMA_ADDRESS => self.dma,
            PPU_GAP_END_ADDRESS..=PPU_END_ADDRESS => self.ppu.read_register(address),
            _ => 0xFF,
        }
    }

    pub fn write8(&mut self, address: u16, value: u8) {
        match address {
            0x0000..=0x7FFF => self.cartridge.write(address, value),
            VRAM_START..=VRAM_END => {
                let index = usize::from(address - VRAM_START);

                self.vram[index] = value
            }
            0xA000..=0xBFFF => self.cartridge.write(address, value),
            WRAM_START..=WRAM_END => {
                let index = usize::from(address - WRAM_START);

                self.wram[index] = value
            }
            ECHO_RAM_START..=ECHO_RAM_END => {
                let index = usize::from(address - ECHO_RAM_START);

                self.wram[index] = value
            }
            HRAM_START..=HRAM_END => {
                let index = usize::from(address - HRAM_START);

                self.hram[index] = value
            }
            OAM_START..=OAM_END => {
                let index = usize::from(address - OAM_START);

                self.oam[index] = value
            }
            0xFEA0..=0xFEFF => {} // Unused memory space
            INTERRUPT_ENABLE_ADDRESS => self.interrupt_enable = value,
            INTERRUPT_FLAG_ADDRESS => self.interrupt_flag = value & 0x1F,
            JOYPAD_ADDRESS => self.update_joypad(|joypad| joypad.write(value)),
            DIV_ADDRESS => {
                if self.timer.read_div() & 0x10 != 0 {
                    self.apu.divider_edge();
                }
                if self.timer.write_div() {
                    self.request_interrupt(Interrupt::Timer);
                }
            }
            TIMA_ADDRESS => self.timer.write_tima(value),
            TMA_ADDRESS => self.timer.write_tma(value),
            TAC_ADDRESS => {
                if self.timer.write_tac(value) {
                    self.request_interrupt(Interrupt::Timer);
                }
            }
            SERIAL_DATA_ADDRESS => self.serial.write_data(value),
            SERIAL_CONTROL_ADDRESS => {
                self.serial.write_control(value);
            }
            0xFF10..=0xFF26 | 0xFF30..=0xFF3F => self.apu.write(address, value),

            PPU_START_ADDRESS..=PPU_GAP_START_ADDRESS => {
                let request_stat = self.ppu.write_register(address, value);

                if request_stat {
                    self.request_interrupt(Interrupt::LcdStat);
                }
            }

            DMA_ADDRESS => self.start_dma(value),

            PPU_GAP_END_ADDRESS..=PPU_END_ADDRESS => {
                let request_stat = self.ppu.write_register(address, value);

                if request_stat {
                    self.request_interrupt(Interrupt::LcdStat);
                }
            }
            _ => {}
        }
    }

    pub fn press_button(&mut self, button: Button) {
        self.update_joypad(|joypad| joypad.press(button));
    }

    pub fn release_button(&mut self, button: Button) {
        self.joypad.release(button);
    }

    fn update_joypad(&mut self, update: impl FnOnce(&mut Joypad)) {
        let before = self.joypad.read();
        update(&mut self.joypad);
        let falling_lines = before & !self.joypad.read() & 0x0F;
        if falling_lines != 0 {
            self.request_interrupt(Interrupt::Joypad);
        }
    }

    pub(crate) fn battery_ram(&self) -> Option<&[u8]> {
        self.cartridge.battery_ram()
    }

    pub(crate) fn load_battery_ram(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.cartridge.load_battery_ram(data)
    }

    pub fn tick(&mut self) {
        let div = self.timer.read_div();
        if self.timer.tick() {
            self.request_interrupt(Interrupt::Timer);
        }
        if div & !self.timer.read_div() & 0x10 != 0 {
            self.apu.divider_edge();
        }
        self.apu.tick();
        self.sampler.tick(&self.apu);
        if self.serial.tick() {
            self.request_interrupt(Interrupt::Serial);
        }

        self.tick_dma();

        let ppu_result = self.ppu.tick(&self.vram, &self.oam);

        if ppu_result.render_scanline {
            self.ppu.finish_scanline();
        }

        if ppu_result.request_vblank {
            self.frame_ready = true;
            self.request_interrupt(Interrupt::VBlank);
        }

        if ppu_result.request_stat {
            self.request_interrupt(Interrupt::LcdStat);
        }
    }

    pub fn take_frame_ready(&mut self) -> bool {
        let ready = self.frame_ready;
        self.frame_ready = false;

        ready
    }

    pub fn framebuffer(&self) -> &[u8; 160 * 144] {
        self.ppu.framebuffer()
    }

    pub fn request_interrupt(&mut self, interrupt: Interrupt) {
        self.interrupt_flag |= 1 << interrupt.bit();
    }

    pub fn enable_interrupt(&mut self, interrupt: Interrupt) {
        self.interrupt_enable |= 1 << interrupt.bit();
    }

    pub fn pending_interrupts(&self) -> u8 {
        self.interrupt_flag & self.interrupt_enable & 0x1F
    }

    pub fn next_pending_interrupt(&self) -> Option<Interrupt> {
        let pending = self.pending_interrupts();

        let priority_order = [
            Interrupt::VBlank,
            Interrupt::LcdStat,
            Interrupt::Timer,
            Interrupt::Serial,
            Interrupt::Joypad,
        ];

        priority_order
            .into_iter()
            .find(|interrupt| pending & (1 << interrupt.bit()) != 0)
    }

    pub fn clear_interrupt(&mut self, interrupt: Interrupt) {
        self.interrupt_flag &= !(1 << interrupt.bit());
    }

    pub fn serial_output(&self) -> &str {
        self.serial.output()
    }

    pub(crate) fn write_precedes_divider_tick(address: u16) -> bool {
        address == TAC_ADDRESS
    }

    fn dma_conflicts_with(&self, address: u16) -> bool {
        self.dma_active
            && address < OAM_START
            && (VRAM_START..=VRAM_END).contains(&self.dma_source)
                == (VRAM_START..=VRAM_END).contains(&address)
    }

    pub fn cpu_read8(&self, address: u16) -> u8 {
        if self.dma_conflicts_with(address) {
            return self.dma_bus_value;
        }

        if (0x8000..=0x9FFF).contains(&address) && !self.ppu.cpu_can_access_vram() {
            return 0xFF;
        }

        if (OAM_START..=OAM_END).contains(&address)
            && (self.dma_active || !self.ppu.cpu_can_access_oam())
        {
            return 0xFF;
        }

        self.read8(address)
    }

    pub fn cpu_write8(&mut self, address: u16, value: u8) {
        if self.dma_conflicts_with(address) {
            return;
        }

        if (0x8000..=0x9FFF).contains(&address) && !self.ppu.cpu_can_write_vram() {
            return;
        }

        if (OAM_START..=OAM_END).contains(&address)
            && (self.dma_active || !self.ppu.cpu_can_write_oam())
        {
            return;
        }

        self.write8(address, value)
    }

    #[cfg(feature = "scanline-trace")]
    pub fn start_scanline_trace(&mut self, ly: u8) {
        self.ppu.start_scanline_trace(ly);
    }

    #[cfg(feature = "scanline-trace")]
    pub fn scanline_trace(&self) -> &[crate::ppu::scanline_trace::ScanlineSample] {
        self.ppu.scanline_trace()
    }

    #[cfg(feature = "scanline-trace")]
    pub(crate) fn trace_stat_vector(&mut self) {
        self.ppu
            .record_scanline_event(crate::ppu::scanline_trace::ScanlineEvent::StatVector);
    }

    // DEBUG PPU

    pub fn debug_ppu_registers(&self) -> (u8, u8, u8, u8, u8, u8) {
        (
            self.ppu.read_register(0xFF40), // LCDC
            self.ppu.read_register(0xFF47), // BGP
            self.ppu.read_register(0xFF42), // SCY
            self.ppu.read_register(0xFF43), // SCX
            self.ppu.read_register(0xFF4A),
            self.ppu.read_register(0xFF4B),
        )
    }

    pub fn debug_vram(&self) -> &[u8; 0x2000] {
        &self.vram
    }
}

#[cfg(test)]
mod tests {
    use super::test_utils::make_test_bus;
    use super::*;

    #[test]
    fn cartridge_entry_preserves_the_boot_logo_in_vram() {
        for revision in [DmgRevision::Dmg0, DmgRevision::DmgAbc] {
            let mut rom = crate::cartridge::test_utils::make_test_rom();
            rom[0x104] = 0xCE;
            let bus = Bus::after_boot(Cartridge::new(rom).unwrap(), revision, DmgDisplay::CpuB);
            assert_eq!(&bus.vram[0x10..0x18], &[0xF0, 0, 0xF0, 0, 0xFC, 0, 0xFC, 0]);
            assert_eq!(bus.read8(0x9904), 1);
            assert_eq!(bus.read8(0x992F), 24);
            let later_dmg = revision == DmgRevision::DmgAbc;
            assert_eq!(bus.read8(0x9910), if later_dmg { 25 } else { 0 });
            assert_eq!(bus.read8(0x8190), if later_dmg { 0x3C } else { 0 });
        }
    }

    #[test]
    fn read_is_well_directed_to_components() {
        let bus = make_test_bus();

        assert_eq!(bus.read8(0x4000), 0x01); // Default Cartridge ROM Bank
        assert_eq!(bus.read8(0xA000), 0xFF); // Default because RAM is not enabled
        assert_eq!(bus.read8(0x8000), 0xAA); // routed to VRAM
        assert_eq!(bus.read8(0xC000), 0xBB); // routed to WRAM
        assert_eq!(bus.read8(0xFF80), 0xCC); // routed to HRAM
    }

    #[test]
    fn bus_routes_writes_to_cartridge() {
        let mut bus = make_test_bus();

        assert_eq!(bus.read8(0x4000), 0x01);

        bus.write8(0x2000, 0x05);

        assert_eq!(bus.read8(0x4000), 0x05);
    }

    #[test]
    fn bus_reads_back_internal_memory_writes() {
        let mut bus = make_test_bus();

        bus.write8(0x8000, 0x11);
        bus.write8(0xC000, 0x22);
        bus.write8(0xFF80, 0x33);

        assert_eq!(bus.read8(0x8000), 0x11);
        assert_eq!(bus.read8(0x8001), 0xAA);

        assert_eq!(bus.read8(0xC000), 0x22);
        assert_eq!(bus.read8(0xC001), 0xBB);

        assert_eq!(bus.read8(0xFF80), 0x33);
        assert_eq!(bus.read8(0xFF81), 0xCC);
    }

    #[test]
    fn echo_ram_mirrors_partial_wram() {
        let mut bus = make_test_bus();

        bus.write8(0xC123, 0x42);
        assert_eq!(bus.read8(0xE123), 0x42);

        bus.write8(0xE456, 0x69);
        assert_eq!(bus.read8(0xC456), 0x69);

        bus.write8(0xDDFF, 0x99);
        assert_eq!(bus.read8(0xFDFF), 0x99);
    }

    #[test]
    fn bus_reads_writes_to_oam() {
        let mut bus = make_test_bus();

        bus.write8(0xFE00, 0x11);
        bus.write8(0xFE9F, 0x22);

        assert_eq!(bus.read8(0xFE00), 0x11);
        assert_eq!(bus.read8(0xFE9F), 0x22);
    }

    #[test]
    fn reads_and_writes_interrupt_enable_register() {
        let mut bus = make_test_bus();

        assert_eq!(bus.read8(0xFFFF), 0x00);

        bus.write8(0xFFFF, 0x15);

        assert_eq!(bus.read8(0xFFFF), 0x15);
    }

    #[test]
    fn routes_joypad_register() {
        let mut bus = make_test_bus();

        bus.press_button(Button::A);

        // bit 5 = 0 → button group selected
        bus.write8(0xFF00, 0b1101_1111);

        assert_eq!(bus.read8(0xFF00) & 0x0F, 0b1110);

        bus.release_button(Button::A);

        assert_eq!(bus.read8(0xFF00) & 0x0F, 0b1111);
    }

    #[test]
    fn routes_to_timer_registers() {
        let mut bus = make_test_bus();

        bus.write8(TIMA_ADDRESS, 0x44);
        bus.write8(TMA_ADDRESS, 0x66);
        bus.write8(TAC_ADDRESS, 0b101);

        assert_eq!(bus.read8(TIMA_ADDRESS), 0x44);
        assert_eq!(bus.read8(TMA_ADDRESS), 0x66);
        assert_eq!(bus.read8(TAC_ADDRESS) & 0b111, 0b101);
    }

    #[test]
    fn bus_ticks_timer() {
        let mut bus = make_test_bus();

        bus.write8(0xFF07, 0b101);

        for _ in 0..16 {
            bus.tick();
        }

        assert_eq!(bus.read8(0xFF05), 1);
    }

    #[test]
    fn interrupt_timer_changes_flag() {
        let mut bus = make_test_bus();

        bus.request_interrupt(Interrupt::Timer);

        assert_eq!(bus.read8(INTERRUPT_FLAG_ADDRESS) & (1 << 2), 1 << 2);
    }

    #[test]
    fn interrupt_must_be_requested_and_enabled_to_be_pending() {
        let mut bus = make_test_bus();

        bus.request_interrupt(Interrupt::Timer);

        // IF Timer = 1, mais IE Timer = 0
        assert_eq!(bus.pending_interrupts(), 0);

        bus.write8(INTERRUPT_ENABLE_ADDRESS, 1 << 2);

        // IF Timer = 1 et IE Timer = 1
        assert_eq!(bus.pending_interrupts(), 1 << 2);
    }

    #[test]
    fn timer_interrupt_requested_after_delayed_reload() {
        let mut bus = make_test_bus();

        bus.write8(0xFF05, 0xFF); // TIMA
        bus.write8(0xFF06, 0x42); // TMA
        bus.write8(0xFF07, 0b101); // Enable timer, divider bit 3

        // Reach the falling edge that causes the overflow.
        for _ in 0..16 {
            bus.tick();
        }

        // TIMA has overflowed but has not reloaded yet.
        assert_eq!(bus.read8(0xFF05), 0x00);
        assert_eq!(bus.read8(0xFF0F) & (1 << 2), 0);

        // Wait for the four-cycle reload delay.
        for _ in 0..4 {
            bus.tick();
        }

        // TIMA reloads from TMA and requests the timer interrupt.
        assert_eq!(bus.read8(0xFF05), 0x42);
        assert_ne!(bus.read8(0xFF0F) & (1 << 2), 0);
    }

    #[test]
    fn dma_completes_640_t_cycles_after_it_starts() {
        let mut bus = make_test_bus();

        for offset in 0..0xA0u16 {
            bus.write8(0xC000 + offset, offset as u8);
        }

        bus.write8(0xFF46, 0xC0);
        assert!(!bus.dma_active());
        for _ in 0..8 {
            bus.tick();
        }
        assert!(bus.dma_active());

        for _ in 0..639 {
            bus.tick();
        }

        assert!(bus.dma_active);

        bus.tick();

        assert!(!bus.dma_active);

        for offset in 0..0xA0u16 {
            assert_eq!(bus.read8(0xFE00 + offset), offset as u8,);
        }
    }

    #[test]
    fn cpu_reads_the_dma_bus_value_on_a_wram_conflict() {
        let mut bus = make_test_bus();

        bus.write8(0xC000, 0x42);
        bus.write8(0xC100, 0x23);

        assert_eq!(bus.cpu_read8(0xC100), 0x23);

        bus.write8(0xFF46, 0xC0);
        for _ in 0..8 {
            bus.tick();
        }

        assert_eq!(bus.cpu_read8(0xC100), 0x42);
    }

    #[test]
    fn cpu_cannot_write_wram_during_dma() {
        let mut bus = make_test_bus();

        bus.write8(0xC100, 0x11);

        bus.write8(0xFF46, 0xC0);
        for _ in 0..8 {
            bus.tick();
        }

        bus.cpu_write8(0xC100, 0x99);

        // Raw/internal read: verify that the CPU write was ignored.
        assert_eq!(bus.read8(0xC100), 0x11);
    }

    #[test]
    fn cpu_can_access_hram_during_dma() {
        let mut bus = make_test_bus();

        bus.write8(0xFF46, 0xC0);
        for _ in 0..8 {
            bus.tick();
        }

        bus.cpu_write8(0xFF80, 0x42);

        assert_eq!(bus.cpu_read8(0xFF80), 0x42);
    }

    #[test]
    fn routes_ppu_registers() {
        let mut bus = make_test_bus();

        bus.write8(0xFF40, 0x91);
        bus.write8(0xFF42, 0x12);
        bus.write8(0xFF43, 0x34);
        bus.write8(0xFF45, 0x56);
        bus.write8(0xFF47, 0xE4);
        bus.write8(0xFF4A, 0x78);
        bus.write8(0xFF4B, 0x9A);

        assert_eq!(bus.read8(0xFF40), 0x91);
        assert_eq!(bus.read8(0xFF42), 0x12);
        assert_eq!(bus.read8(0xFF43), 0x34);
        assert_eq!(bus.read8(0xFF45), 0x56);
        assert_eq!(bus.read8(0xFF47), 0xE4);
        assert_eq!(bus.read8(0xFF4A), 0x78);
        assert_eq!(bus.read8(0xFF4B), 0x9A);
    }

    #[test]
    fn ly_reaches_144_two_dots_before_the_vblank_interrupt() {
        let mut bus = make_test_bus();
        bus.write8(0xFF40, 0x80);

        for _ in 0..(456 * 144) {
            bus.tick();
            assert_eq!(bus.read8(0xFF0F) & 1, 0);
            if bus.read8(0xFF44) == 144 {
                break;
            }
        }

        assert_eq!(bus.read8(0xFF44), 144);
        assert_eq!(bus.read8(0xFF41) & 3, 0);

        bus.tick();
        assert_eq!(bus.read8(0xFF44), 144);
        assert_eq!(bus.read8(0xFF41) & 3, 0);
        assert_eq!(bus.read8(0xFF0F) & 1, 0);

        bus.tick();
        assert_eq!(bus.read8(0xFF44), 144);
        assert_eq!(bus.read8(0xFF41) & 3, 1);
        assert_eq!(bus.read8(0xFF0F) & 1, 1);

        bus.write8(0xFF0F, 0);
        bus.tick();
        assert_eq!(bus.read8(0xFF0F) & 1, 0);
    }
}
