const READ_MASKS: [u8; 0x17] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, 0xFF, 0x3F, 0x00, 0xFF, 0xBF, 0x7F, 0xFF, 0x9F, 0xFF, 0xBF, 0xFF,
    0xFF, 0x00, 0x00, 0xBF, 0x00, 0x00, 0x70,
];

const STATUS: usize = 0x16;

pub(crate) struct Apu {
    registers: [u8; 0x17],
    wave_ram: [u8; 0x10],
}

impl Apu {
    pub(crate) fn new() -> Self {
        Self {
            registers: [0; 0x17],
            wave_ram: [0; 0x10],
        }
    }

    pub(crate) fn after_boot() -> Self {
        let mut apu = Self::new();
        apu.registers[0x01] = 0x80;
        apu.registers[0x02] = 0xF3;
        apu.registers[0x14] = 0x77;
        apu.registers[0x15] = 0xF3;
        apu.registers[STATUS] = 0x81;
        apu
    }

    pub(crate) fn read(&self, address: u16) -> u8 {
        match address {
            0xFF10..=0xFF26 => {
                let index = usize::from(address - 0xFF10);
                self.registers[index] | READ_MASKS[index]
            }
            0xFF30..=0xFF3F => self.wave_ram[usize::from(address - 0xFF30)],
            _ => unreachable!(),
        }
    }

    pub(crate) fn write(&mut self, address: u16, value: u8) {
        match address {
            0xFF26 => {
                if value & 0x80 == 0 {
                    self.registers.fill(0);
                } else {
                    self.registers[STATUS] |= 0x80;
                }
            }
            0xFF10..=0xFF25 if self.registers[STATUS] & 0x80 != 0 => {
                self.registers[usize::from(address - 0xFF10)] = value;
            }
            0xFF30..=0xFF3F => self.wave_ram[usize::from(address - 0xFF30)] = value,
            _ => {}
        }
    }
}
