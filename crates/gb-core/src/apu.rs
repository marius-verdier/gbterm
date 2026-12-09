mod channels;
pub(crate) mod sampler;
use channels::{Noise, Pulse, Sweep, Wave};

// Register offsets from $FF10. Each channel occupies five addresses.
const NR10: usize = 0x00;
const NR11: usize = 0x01;
const NR12: usize = 0x02;
const NR13: usize = 0x03;
const NR14: usize = 0x04;
const NR21: usize = 0x06;
const NR22: usize = 0x07;
const NR23: usize = 0x08;
const NR24: usize = 0x09;
const NR30: usize = 0x0A;
const NR31: usize = 0x0B;
const NR32: usize = 0x0C;
const NR33: usize = 0x0D;
const NR34: usize = 0x0E;
const NR41: usize = 0x10;
const NR42: usize = 0x11;
const NR43: usize = 0x12;
const NR44: usize = 0x13;
const NR50: usize = 0x14;
const NR51: usize = 0x15;

const READ_MASKS: [u8; 0x17] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, 0xFF, 0x3F, 0x00, 0xFF, 0xBF, 0x7F, 0xFF, 0x9F, 0xFF, 0xBF, 0xFF,
    0xFF, 0x00, 0x00, 0xBF, 0x00, 0x00, 0x70,
];

#[derive(Default)]
pub(crate) struct Apu {
    regs: [u8; 0x16],
    powered: bool,
    active: [bool; 4],
    length: [u16; 4],
    next_step: u8,
    pulse: [Pulse; 2],
    sweep: Sweep,
    wave: Wave,
    wave_ram: [u8; 16],
    noise: Noise,
}

impl Apu {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn after_boot() -> Self {
        let mut apu = Self::new();
        apu.powered = true;
        apu.regs[NR11] = 0x80;
        apu.regs[NR12] = 0xF3;
        apu.regs[NR50] = 0x77;
        apu.regs[NR51] = 0xF3;
        apu.active[0] = true;
        apu.pulse[0].trigger();
        apu
    }

    fn wave_index(&self, address: u16) -> Option<usize> {
        if self.active[2] {
            self.wave.ram_index()
        } else {
            Some(usize::from(address & 15))
        }
    }

    pub(crate) fn read(&self, address: u16) -> u8 {
        match address {
            0xFF26 => {
                let mut status = 0x70 | (u8::from(self.powered) << 7);
                for (i, &on) in self.active.iter().enumerate() {
                    status |= u8::from(on) << i;
                }
                status
            }
            0xFF30..=0xFF3F => self.wave_index(address).map_or(0xFF, |i| self.wave_ram[i]),
            _ => {
                let i = usize::from(address - 0xFF10);
                self.regs[i] | READ_MASKS[i]
            }
        }
    }

    fn dac_enabled(&self, ch: usize) -> bool {
        match ch {
            2 => self.regs[NR30] & 0x80 != 0,
            _ => self.regs[ch * 5 + 2] & 0xF8 != 0,
        }
    }

    fn clock_length(&mut self, ch: usize) {
        if self.length[ch] > 0 {
            self.length[ch] -= 1;
            if self.length[ch] == 0 {
                self.active[ch] = false;
            }
        }
    }

    pub(crate) fn divider_edge(&mut self) {
        if !self.powered {
            return;
        }
        if self.next_step & 1 == 0 {
            for ch in 0..4 {
                if self.regs[ch * 5 + 4] & 0x40 != 0 {
                    self.clock_length(ch);
                }
            }
        }
        if self.next_step == 2 || self.next_step == 6 {
            self.active[0] &= self
                .sweep
                .clock(&mut self.pulse[0].frequency, self.regs[NR10]);
        }
        if self.next_step == 7 {
            self.pulse[0].envelope.clock(self.regs[NR12]);
            self.pulse[1].envelope.clock(self.regs[NR22]);
            self.noise.envelope.clock(self.regs[NR42]);
        }
        self.next_step = (self.next_step + 1) & 7;
    }

    pub(crate) fn tick(&mut self) {
        for (ch, pulse) in self.pulse.iter_mut().enumerate() {
            if self.active[ch] {
                pulse.tick();
            }
        }
        if self.active[2] {
            self.wave.tick(&self.wave_ram);
        }
        if self.active[3] {
            self.noise.tick(self.regs[NR43]);
        }
    }

    fn control(&mut self, ch: usize, old: u8, value: u8) {
        let extra_clock = value & 0x40 != 0 && self.next_step & 1 != 0;
        if extra_clock && old & 0x40 == 0 {
            self.clock_length(ch);
        }
        if value & 0x80 == 0 {
            return;
        }
        if self.length[ch] == 0 {
            self.length[ch] = if ch == 2 { 256 } else { 64 };
            self.length[ch] -= u16::from(extra_clock);
        }
        let was_active = self.active[ch];
        self.active[ch] = self.dac_enabled(ch);
        match ch {
            0 | 1 => {
                self.pulse[ch].trigger();
                self.pulse[ch]
                    .envelope
                    .trigger(self.regs[ch * 5 + 2], self.next_step);
                if ch == 0 {
                    self.active[ch] &= self.sweep.trigger(self.pulse[0].frequency, self.regs[NR10]);
                }
            }
            2 => self.wave.trigger(was_active, &mut self.wave_ram),
            _ => {
                self.noise.trigger(self.regs[NR43]);
                self.noise.envelope.trigger(self.regs[NR42], self.next_step);
            }
        }
    }

    pub(crate) fn write(&mut self, address: u16, value: u8) {
        if address >= 0xFF30 {
            if let Some(i) = self.wave_index(address) {
                self.wave_ram[i] = value;
            }
            return;
        }
        if address == 0xFF26 {
            if self.powered && value & 0x80 == 0 {
                *self = Self {
                    length: self.length,
                    wave_ram: self.wave_ram,
                    ..Self::default()
                };
            }
            self.powered = value & 0x80 != 0;
            return;
        }

        let i = usize::from(address - 0xFF10);
        let ch = i / 5;
        if matches!(i, NR11 | NR21 | NR31 | NR41) {
            self.length[ch] = if ch == 2 {
                256 - u16::from(value)
            } else {
                64 - u16::from(value & 63)
            };
        }
        if !self.powered {
            return;
        }

        let old = self.regs[i];
        self.regs[i] = value;
        match i {
            NR10 if self.sweep.subtracted && value & 8 == 0 && old & 8 != 0 => {
                self.active[0] = false
            }
            NR12 | NR22 | NR30 | NR42 if !self.dac_enabled(ch) => self.active[ch] = false,
            NR13 | NR14 | NR23 | NR24 | NR33 | NR34 => {
                let freq = if ch == 2 {
                    &mut self.wave.frequency
                } else {
                    &mut self.pulse[ch].frequency
                };
                if i % 5 == 3 {
                    *freq = (*freq & 0x700) | u16::from(value);
                } else {
                    *freq = (*freq & 0xFF) | (u16::from(value & 7) << 8);
                    self.control(ch, old, value);
                }
            }
            NR44 => self.control(ch, old, value),
            _ => {}
        }
    }

    /// Stereo mixer output before the coupling capacitors, in DAC units.
    pub(crate) fn mix(&self) -> [i16; 2] {
        let samples = [
            self.pulse[0].sample(self.regs[NR11] >> 6),
            self.pulse[1].sample(self.regs[NR21] >> 6),
            self.wave.sample((self.regs[NR32] >> 5) & 3),
            self.noise.sample(),
        ];
        let mut out = [0; 2];
        for (ch, raw) in samples.into_iter().enumerate() {
            if !self.dac_enabled(ch) {
                continue;
            }
            let digital = if self.active[ch] { raw } else { 0 };
            let dac = 15 - i16::from(digital) * 2;
            if self.regs[NR51] & (0x10 << ch) != 0 {
                out[0] += dac;
            }
            if self.regs[NR51] & (1 << ch) != 0 {
                out[1] += dac;
            }
        }
        out[0] *= 1 + i16::from((self.regs[NR50] >> 4) & 7);
        out[1] *= 1 + i16::from(self.regs[NR50] & 7);
        out
    }
}
