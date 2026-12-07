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
        Self {
            cpu: Cpu::after_boot(revision),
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
