#[derive(Default)]
pub(super) struct Envelope {
    pub volume: u8,
    timer: u8,
}

impl Envelope {
    pub fn trigger(&mut self, control: u8, next_step: u8) {
        self.volume = control >> 4;
        self.timer = period(control) + u8::from(next_step == 7);
    }

    pub fn clock(&mut self, control: u8) {
        self.timer = self.timer.saturating_sub(1);
        if self.timer != 0 {
            return;
        }
        self.timer = period(control);
        if control & 7 != 0 {
            self.volume = if control & 8 != 0 {
                (self.volume + 1).min(15)
            } else {
                self.volume.saturating_sub(1)
            };
        }
    }
}

fn period(value: u8) -> u8 {
    let n = value & 7;
    if n == 0 { 8 } else { n }
}

#[derive(Default)]
pub(super) struct Pulse {
    pub frequency: u16,
    timer: u16,
    position: u8,
    pub envelope: Envelope,
}

impl Pulse {
    pub fn trigger(&mut self) {
        self.timer = (2048 - self.frequency) * 4 + (self.timer & 3);
    }

    pub fn tick(&mut self) {
        self.timer = self.timer.saturating_sub(1);
        if self.timer == 0 {
            self.timer = (2048 - self.frequency) * 4;
            self.position = (self.position + 1) & 7;
        }
    }

    pub fn sample(&self, duty: u8) -> u8 {
        let pattern = [0b00000001, 0b10000001, 0b10000111, 0b01111110][usize::from(duty)];
        ((pattern >> (7 - self.position)) & 1) * self.envelope.volume
    }
}

#[derive(Default)]
pub(super) struct Sweep {
    shadow: u16,
    timer: u8,
    enabled: bool,
    pub subtracted: bool,
}

impl Sweep {
    fn calculate(&mut self, control: u8) -> Option<u16> {
        let delta = self.shadow >> (control & 7);
        if control & 8 != 0 {
            self.subtracted = true;
            Some(self.shadow - delta)
        } else {
            let next = self.shadow + delta;
            (next < 2048).then_some(next)
        }
    }

    pub fn trigger(&mut self, frequency: u16, control: u8) -> bool {
        self.shadow = frequency;
        self.timer = period(control >> 4);
        self.enabled = control & 0x77 != 0;
        self.subtracted = false;
        control & 7 == 0 || self.calculate(control).is_some()
    }

    pub fn clock(&mut self, frequency: &mut u16, control: u8) -> bool {
        self.timer = self.timer.saturating_sub(1);
        if self.timer != 0 {
            return true;
        }
        self.timer = period(control >> 4);
        if !self.enabled || control & 0x70 == 0 {
            return true;
        }
        let Some(next) = self.calculate(control) else {
            return false;
        };
        if control & 7 != 0 {
            *frequency = next;
            self.shadow = next;
            return self.calculate(control).is_some();
        }
        true
    }
}

#[derive(Default)]
pub(super) struct Wave {
    pub frequency: u16,
    timer: u16,
    position: u8,
    sample_byte: u8,
    access_ticks: u8,
}

impl Wave {
    pub fn tick(&mut self, ram: &[u8; 16]) {
        self.access_ticks = self.access_ticks.saturating_sub(1);
        self.timer -= 1;
        if self.timer == 0 {
            self.timer = (2048 - self.frequency) * 2;
            self.position = (self.position + 1) & 31;
            self.sample_byte = ram[usize::from(self.position / 2)];
            self.access_ticks = 2;
        }
    }

    pub fn ram_index(&self) -> Option<usize> {
        (self.access_ticks != 0).then_some(usize::from(self.position / 2))
    }

    pub fn trigger(&mut self, active: bool, ram: &mut [u8; 16]) {
        // On DMG a retrigger just before a fetch can overwrite the first
        // byte or aligned four-byte block with data from the next fetch.
        if active && self.timer == 2 {
            let index = usize::from(((self.position + 1) & 31) / 2);
            if index < 4 {
                ram[0] = ram[index];
            } else {
                let start = index & !3;
                ram.copy_within(start..start + 4, 0);
            }
        }
        self.position = 0;
        self.access_ticks = 0;
        self.timer = (2048 - self.frequency) * 2 + 6;
    }

    pub fn sample(&self, volume: u8) -> u8 {
        let nibble = if self.position & 1 == 0 {
            self.sample_byte >> 4
        } else {
            self.sample_byte & 15
        };
        match volume {
            0 => 0,
            n => nibble >> (n - 1),
        }
    }
}

#[derive(Default)]
pub(super) struct Noise {
    timer: u32,
    lfsr: u16,
    pub envelope: Envelope,
}

impl Noise {
    fn period(control: u8) -> u32 {
        let divisor = (u32::from(control & 7) * 16).max(8);
        divisor << (control >> 4)
    }

    pub fn trigger(&mut self, control: u8) {
        self.lfsr = 0x7FFF;
        self.timer = Self::period(control);
    }

    pub fn tick(&mut self, control: u8) {
        self.timer -= 1;
        if self.timer != 0 {
            return;
        }
        self.timer = Self::period(control);
        if control >> 4 >= 14 {
            return;
        }
        let feedback = (self.lfsr ^ (self.lfsr >> 1)) & 1;
        self.lfsr = (self.lfsr >> 1) | (feedback << 14);
        if control & 8 != 0 {
            self.lfsr = (self.lfsr & !(1 << 6)) | (feedback << 6);
        }
    }

    pub fn sample(&self) -> u8 {
        u8::from(self.lfsr & 1 == 0) * self.envelope.volume
    }
}
