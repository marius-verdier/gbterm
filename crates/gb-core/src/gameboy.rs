pub use crate::apu::sampler::CLOCK_HZ as DMG_CLOCK_HZ;
use crate::ppu::DmgDisplay;
use crate::{bus::Bus, cartridge::Cartridge, cpu::Cpu, joypad::Button};

/// Original Game Boy revisions with distinct post-boot state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmgRevision {
    Dmg0,
    DmgAbc,
}

pub struct GameBoy {
    cpu: Cpu,
    bus: Bus,
}

impl GameBoy {
    pub fn new(cartridge: Cartridge) -> Self {
        Self::with_dmg_revision(cartridge, DmgRevision::DmgAbc)
    }

    pub fn with_dmg_revision(cartridge: Cartridge, revision: DmgRevision) -> Self {
        Self::with_dmg_hardware(cartridge, revision, DmgDisplay::default())
    }

    pub fn with_dmg_hardware(
        cartridge: Cartridge,
        revision: DmgRevision,
        display: DmgDisplay,
    ) -> Self {
        let header = cartridge.header();
        let zero_checksum = header.stored_checksum == 0 && header.checksum_valid();
        Self {
            cpu: Cpu::after_boot(revision, zero_checksum),
            bus: Bus::after_boot(cartridge, revision, display),
        }
    }

    pub fn step(&mut self) -> u8 {
        self.bus.sampler.samples.clear();
        self.cpu.step(&mut self.bus)
    }

    /// Returns the elapsed T-cycles and the opcode executed, if any.
    pub fn step_with_opcode(&mut self) -> (u8, Option<u8>) {
        self.bus.sampler.samples.clear();
        self.cpu.step_with_opcode(&mut self.bus)
    }

    /// Enable stereo PCM at a host rate up to the DMG clock (zero disables capture).
    pub fn set_audio_sample_rate(&mut self, rate: u32) {
        self.bus.sampler = crate::apu::sampler::Sampler::new(rate);
    }

    /// Left and right PCM frames produced by the most recent CPU step.
    pub fn audio_samples(&self) -> &[[f32; 2]] {
        &self.bus.sampler.samples
    }

    pub fn get_bus(&self) -> &Bus {
        &self.bus
    }

    pub fn get_mut_bus(&mut self) -> &mut Bus {
        &mut self.bus
    }

    pub fn get_cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub fn press_button(&mut self, button: Button) {
        self.bus.press_button(button);
    }

    pub fn release_button(&mut self, button: Button) {
        self.bus.release_button(button);
    }

    /// Returns the full battery-backed cartridge RAM, independent of the active bank.
    pub fn battery_ram(&self) -> Option<&[u8]> {
        self.bus.battery_ram()
    }

    /// Restores battery-backed cartridge RAM from a save of the exact expected size.
    pub fn load_battery_ram(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.bus.load_battery_ram(data)
    }

    pub fn serial_output(&self) -> &str {
        self.bus.serial_output()
    }

    pub fn take_frame_ready(&mut self) -> bool {
        self.bus.take_frame_ready()
    }

    pub fn framebuffer(&self) -> &[u8; 160 * 144] {
        self.bus.framebuffer()
    }

    pub fn debug_ppu_registers(&self) -> (u8, u8, u8, u8, u8, u8) {
        self.bus.debug_ppu_registers()
    }

    pub fn debug_vram(&self) -> &[u8; 0x2000] {
        self.bus.debug_vram()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dmg_abc_startup_flags_reflect_a_zero_header_checksum() {
        let mut rom = vec![0; 0x8000];
        // The header checksum subtracts 25 bytes and 25 implicit increments.
        rom[0x134] = 0xE7;
        let cartridge = Cartridge::new(rom).unwrap();
        assert!(cartridge.header_checksum_match());

        let game_boy = GameBoy::new(cartridge);

        assert_eq!(game_boy.get_cpu().get_registers().af(), 0x0180);
    }

    #[test]
    fn dmg_abc_starts_with_ly_zero_during_vblank() {
        let cartridge = Cartridge::new(vec![0; 0x8000]).unwrap();
        let game_boy = GameBoy::new(cartridge);

        assert_eq!(game_boy.get_bus().read8(0xFF44), 0);
        assert_eq!(game_boy.get_bus().read8(0xFF41), 0x85);
    }

    #[test]
    fn selected_button_presses_interrupt_and_releases_are_independent() {
        let cartridge = Cartridge::new(vec![0; 0x8000]).unwrap();
        let mut game_boy = GameBoy::new(cartridge);
        game_boy.get_mut_bus().write8(0xFF00, 0x00);
        game_boy.get_mut_bus().write8(0xFF0F, 0x01);

        game_boy.press_button(Button::Up);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xCB);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xF1);

        game_boy.get_mut_bus().write8(0xFF0F, 0x01);
        game_boy.press_button(Button::A);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xCA);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xF1);

        game_boy.get_mut_bus().write8(0xFF0F, 0x01);
        game_boy.press_button(Button::A);
        game_boy.release_button(Button::Up);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xCE);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xE1);
    }

    #[test]
    fn selecting_a_held_button_interrupts_only_when_its_line_falls() {
        let cartridge = Cartridge::new(vec![0; 0x8000]).unwrap();
        let mut game_boy = GameBoy::new(cartridge);
        game_boy.get_mut_bus().write8(0xFF00, 0x30);
        game_boy.get_mut_bus().write8(0xFF0F, 0);

        game_boy.press_button(Button::A);
        game_boy.press_button(Button::Right);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xFF);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xE0);

        game_boy.get_mut_bus().write8(0xFF00, 0x10);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xDE);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xF0);

        game_boy.get_mut_bus().write8(0xFF0F, 0);
        game_boy.get_mut_bus().write8(0xFF00, 0x20);
        assert_eq!(game_boy.get_bus().read8(0xFF00), 0xEE);
        assert_eq!(game_boy.get_bus().read8(0xFF0F), 0xE0);
    }

    #[test]
    fn restores_all_banks_of_battery_ram_in_a_fresh_game_boy() {
        use crate::cartridge::test_utils::make_test_rom;

        let mut game_boy = GameBoy::new(Cartridge::new(make_test_rom()).unwrap());
        let bus = game_boy.get_mut_bus();
        bus.write8(0x0000, 0x0A);
        bus.write8(0xA042, 0x12);
        bus.write8(0x4000, 3);
        bus.write8(0xA042, 0x34);
        bus.write8(0x0000, 0x00);
        let save = game_boy.battery_ram().unwrap();
        assert_eq!(save.len(), 32 * 1024);

        let mut reloaded = GameBoy::new(Cartridge::new(make_test_rom()).unwrap());
        reloaded.load_battery_ram(save).unwrap();
        let bus = reloaded.get_mut_bus();
        assert_eq!(bus.read8(0xA042), 0xFF);
        bus.write8(0x0000, 0x0A);
        assert_eq!(bus.read8(0xA042), 0x12);
        bus.write8(0x4000, 3);
        assert_eq!(bus.read8(0xA042), 0x34);
    }

    #[test]
    fn only_supported_battery_cartridges_expose_allocated_ram() {
        for (cartridge_type, ram_size, expected_bytes) in [
            (0x00, 0x00, None),
            (0x02, 0x02, None),
            (0x03, 0x00, None),
            (0x03, 0x02, Some(8 * 1024)),
            (0x05, 0x00, None),
            (0x06, 0x00, Some(512)),
            (0x10, 0x03, None),
            (0x1A, 0x03, None),
            (0x1B, 0x03, Some(32 * 1024)),
            (0x1D, 0x03, None),
            (0x1E, 0x03, Some(32 * 1024)),
        ] {
            let mut rom = vec![0; 0x8000];
            rom[0x147] = cartridge_type;
            rom[0x149] = ram_size;
            let game_boy = GameBoy::new(Cartridge::new(rom).unwrap());
            assert_eq!(
                game_boy.battery_ram().map(<[u8]>::len),
                expected_bytes,
                "cartridge type {cartridge_type:#04X} with RAM size code {ram_size:#04X}"
            );
        }
    }

    #[test]
    fn incorrect_save_sizes_leave_battery_ram_intact() {
        use crate::cartridge::test_utils::make_test_rom;

        let mut game_boy = GameBoy::new(Cartridge::new(make_test_rom()).unwrap());
        let valid_save = vec![0x42; 32 * 1024];
        game_boy.load_battery_ram(&valid_save).unwrap();

        for wrong_size in [0, 32 * 1024 - 1, 32 * 1024 + 1] {
            let error = game_boy
                .load_battery_ram(&vec![0x7B; wrong_size])
                .unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(game_boy.battery_ram(), Some(valid_save.as_slice()));
        }
    }
}
