use crate::{bus::Bus, cartridge::Cartridge, cpu::Cpu};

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
        let header = cartridge.header();
        let zero_checksum = header.stored_checksum == 0 && header.checksum_valid();
        Self {
            cpu: Cpu::after_boot(revision, zero_checksum),
            bus: Bus::after_boot(cartridge, revision),
        }
    }

    pub fn step(&mut self) -> u8 {
        self.cpu.step(&mut self.bus)
    }

    /// Returns the elapsed T-cycles and the opcode executed, if any.
    pub fn step_with_opcode(&mut self) -> (u8, Option<u8>) {
        self.cpu.step_with_opcode(&mut self.bus)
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
}
