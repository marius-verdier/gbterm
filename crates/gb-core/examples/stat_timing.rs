//! Measure DMG interrupt phases without an external ROM.
//! Run with `cargo run -p gb-core --example stat_timing`.

use gb_core::{
    bus::Bus,
    cartridge::Cartridge,
    gameboy::{DmgRevision, GameBoy},
};

const INTERRUPT_FLAGS: u16 = 0xFF0F;
const LCDC: u16 = 0xFF40;
const STAT: u16 = 0xFF41;
const LY: u16 = 0xFF44;
const INTERRUPT_ENABLE: u16 = 0xFFFF;
const DOTS_PER_LINE: u32 = 456;

struct Probe {
    name: &'static str,
    interrupt_mask: u8,
    vector: u16,
    scanline: u32,
}

impl Probe {
    fn start(&self, revision: DmgRevision, halt: bool) -> (GameBoy, u32) {
        let mut rom = vec![0; 0x8000];
        rom[0x100] = 0xFB; // EI
        rom[0x101] = if halt { 0x76 } else { 0x00 }; // HALT or NOP
        let mut gb = GameBoy::with_dmg_revision(Cartridge::new(rom).unwrap(), revision);
        let bus = gb.get_mut_bus();
        bus.write8(LCDC, 0);
        bus.write8(STAT, 0x20); // Enable the Mode 2 STAT source.
        bus.write8(INTERRUPT_ENABLE, self.interrupt_mask);
        bus.write8(LCDC, 0x91);

        // Start in the preceding scanline's HBlank so earlier STAT requests
        // do not contaminate the measurement.
        let start = self.scanline * DOTS_PER_LINE - 160;
        tick(&mut gb, start);
        gb.get_mut_bus().write8(INTERRUPT_FLAGS, 0);
        (gb, start)
    }

    fn measure(&self, revision: DmgRevision) -> Result<(), String> {
        let (mut gb, start) = self.start(revision, false);
        let mut ly_144_dot = None;
        let to_if = wait_for(&mut gb, |bus, elapsed| {
            if bus.read8(LY) == 144 {
                ly_144_dot.get_or_insert(start + elapsed);
            }
            bus.read8(INTERRUPT_FLAGS) & self.interrupt_mask != 0
        })
        .ok_or_else(|| format!("{}: no IF edge in one scanline", self.name))?;
        let edge = start + to_if;

        let bus = gb.get_bus();
        println!(
            "{}: IF at dot {edge} since LCD enable (LY={}, STAT mode={})",
            self.name,
            bus.read8(LY),
            bus.read8(STAT) & 3,
        );
        if let Some(dot) = ly_144_dot {
            println!(
                "  LY first read 144 at dot {dot} ({} dots before IF)",
                edge - dot
            );
        }
        if self.scanline < 144 {
            let to_mode_3 = wait_for(&mut gb, |bus, _| bus.read8(STAT) & 3 == 3)
                .ok_or_else(|| format!("{}: Mode 3 did not follow the IF edge", self.name))?;
            println!("  IF to readable Mode 3: {to_mode_3} dots");
        }
        for phase in 0..4 {
            let nop = self.dispatch(revision, edge, phase, false)?;
            let halt = self.dispatch(revision, edge, phase, true)?;
            println!(
                "  CPU phase {phase}: vector after IF in {nop} dots (NOP), {halt} dots (HALT)"
            );
        }
        Ok(())
    }

    fn dispatch(
        &self,
        revision: DmgRevision,
        edge: u32,
        phase: u32,
        halt: bool,
    ) -> Result<u32, String> {
        let (mut gb, start) = self.start(revision, halt);
        // Begin ten M-cycles before the measured edge. Move that starting
        // point by one dot per run to sample every CPU phase.
        let mut dot = edge - 40 + phase;
        tick(&mut gb, dot - start);
        while dot < edge + 40 {
            dot += u32::from(gb.step());
            if gb.get_cpu().get_registers().pc == self.vector {
                return dot.checked_sub(edge).ok_or_else(|| {
                    format!("{}: vector reached before the measured IF edge", self.name)
                });
            }
        }
        Err(format!(
            "{}: vector not reached (phase {phase}, HALT={halt})",
            self.name
        ))
    }
}

fn wait_for(gb: &mut GameBoy, mut condition: impl FnMut(&Bus, u32) -> bool) -> Option<u32> {
    for elapsed in 0..DOTS_PER_LINE {
        if condition(gb.get_bus(), elapsed) {
            return Some(elapsed);
        }
        tick(gb, 1);
    }
    None
}

fn tick(gb: &mut GameBoy, dots: u32) {
    for _ in 0..dots {
        gb.get_mut_bus().tick();
    }
}

fn main() -> Result<(), String> {
    let probes = [
        Probe {
            name: "Mode 2 STAT",
            interrupt_mask: 2,
            vector: 0x48,
            scanline: 10,
        },
        Probe {
            name: "VBlank",
            interrupt_mask: 1,
            vector: 0x40,
            scanline: 144,
        },
        Probe {
            name: "Mode 2 STAT at VBlank entry",
            interrupt_mask: 2,
            vector: 0x48,
            scanline: 144,
        },
    ];
    for revision in [DmgRevision::Dmg0, DmgRevision::DmgAbc] {
        println!("{revision:?}");
        for probe in &probes {
            probe.measure(revision)?;
        }
    }
    Ok(())
}
