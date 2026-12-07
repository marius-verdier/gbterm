mod constants;

#[cfg(test)]
pub(crate) mod test_utils;

use constants::*;
use std::io::{Error, ErrorKind, Result};
use std::path;

pub fn rom_size_bytes(code: u8) -> Option<usize> {
    if code > 0x08 {
        return None;
    }

    Some((32 * 1024) << code)
}

pub fn ram_size_bytes(code: u8) -> Option<usize> {
    match code {
        0x00 => Some(0),
        0x02 => Some(8 * 1024),
        0x03 => Some(32 * 1024),
        0x04 => Some(128 * 1024),
        0x05 => Some(64 * 1024),
        _ => None,
    }
}

#[derive(Debug)]
pub enum CartridgeType {
    RomOnly,
    Mbc1,
    Mbc2,
    Mbc3RamBattery,
    Mbc5 { rumble: bool },
    Unknown(u8),
}

pub struct Cartridge {
    rom: Vec<u8>,
    ram: Vec<u8>,
    header: CartridgeHeader,
    // rom
    active_bank: u8,
    upper_bank: u8,
    mbc1_mode: bool,
    mbc1_multicart: bool,
    // ram
    ram_enabled: bool,
    active_ram_bank: u8,
}

pub struct CartridgeHeader {
    pub title: String,
    pub cartridge_type: CartridgeType,
    pub rom_size: usize,
    pub ram_size: usize,
    pub cgb_support: CgbSupport,

    pub computed_checksum: u8,
    pub stored_checksum: u8,
}

#[derive(Debug)]
pub enum CgbSupport {
    DmgOnly,
    Supported,
    Required,
}

impl CartridgeType {
    pub fn from_code(code: u8) -> Self {
        match code {
            0x00 => Self::RomOnly,
            0x01..=0x03 => Self::Mbc1,
            0x05 | 0x06 => Self::Mbc2,
            0x13 => Self::Mbc3RamBattery,
            0x19..=0x1B => Self::Mbc5 { rumble: false },
            0x1C..=0x1E => Self::Mbc5 { rumble: true },
            _ => Self::Unknown(code),
        }
    }
}

impl Cartridge {
    pub fn new(rom: Vec<u8>) -> Option<Self> {
        let header = CartridgeHeader::parse(&rom)?;

        let logo = &rom[0x104..0x134];
        let mbc1_multicart = matches!(header.cartridge_type, CartridgeType::Mbc1)
            && header.rom_size == 0x100000
            && logo.iter().any(|&byte| byte != 0)
            && rom.get(0x40104..0x40134) == Some(logo)
            && header.checksum_valid();
        let ram = vec![
            0;
            if matches!(header.cartridge_type, CartridgeType::Mbc2) {
                512
            } else {
                header.ram_size
            }
        ];
        Some(Self {
            rom,
            ram,
            header,
            // rom
            active_bank: 1u8,
            upper_bank: 0,
            mbc1_mode: false,
            mbc1_multicart,
            // ram
            ram_enabled: false,
            active_ram_bank: 0,
        })
    }

    pub fn from_rom_file(path: impl AsRef<path::Path>) -> Result<Self> {
        let rom = std::fs::read(path)?;

        let cartridge =
            Self::new(rom).ok_or_else(|| Error::new(ErrorKind::InvalidData, "Invalid ROM"))?;

        Ok(cartridge)
    }

    pub fn header(&self) -> &CartridgeHeader {
        &self.header
    }

    /// Returns the low byte of the active switchable ROM bank.
    pub fn active_bank(&self) -> u8 {
        self.active_rom_bank() as u8
    }

    pub fn active_rom_bank(&self) -> usize {
        self.rom_bank(true)
    }

    pub fn rom_len(&self) -> usize {
        self.rom.len()
    }

    pub fn header_checksum_match(&self) -> bool {
        self.header().checksum_valid()
    }

    pub(crate) fn battery_ram(&self) -> Option<&[u8]> {
        // The mapper type alone does not distinguish battery-backed RAM from volatile RAM.
        let has_battery = matches!(
            self.rom[CARTRIDGE_TYPE_OFFSET],
            0x03 | 0x06 | 0x13 | 0x1B | 0x1E
        );
        (has_battery && !self.ram.is_empty()).then_some(self.ram.as_slice())
    }

    pub(crate) fn load_battery_ram(&mut self, data: &[u8]) -> Result<()> {
        let expected_bytes = self
            .battery_ram()
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "Cartridge has no battery RAM"))?
            .len();
        if data.len() != expected_bytes {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!(
                    "Battery RAM save has {} bytes, expected {expected_bytes}",
                    data.len()
                ),
            ));
        }
        self.ram.copy_from_slice(data);
        Ok(())
    }

    pub fn read(&self, address: u16) -> Option<u8> {
        match address {
            ROM_BANK_0_START..ROM_SWITCHABLE_BANK_START => {
                let bank = self.rom_bank(false);
                self.rom
                    .get(bank * ROM_BANK_SIZE + usize::from(address))
                    .copied()
            }
            ROM_SWITCHABLE_BANK_START..=ROM_SWITCHABLE_BANK_END => {
                let bank = self.active_rom_bank();
                let offset = usize::from(address) & (ROM_BANK_SIZE - 1);
                self.rom.get(bank * ROM_BANK_SIZE + offset).copied()
            }
            EXTERNAL_RAM_START..=EXTERNAL_RAM_END => self.ram_index(address).map(|index| {
                let value = self.ram[index];
                if matches!(self.header.cartridge_type, CartridgeType::Mbc2) {
                    value | 0xF0
                } else {
                    value
                }
            }),
            _ => None,
        }
    }

    fn rom_bank(&self, switchable: bool) -> usize {
        let low = usize::from(self.active_bank);
        let upper = usize::from(self.upper_bank);
        let bank = match self.header.cartridge_type {
            CartridgeType::Mbc1 => {
                let shift = if self.mbc1_multicart { 4 } else { 5 };
                if switchable {
                    (upper << shift) | (low & ((1 << shift) - 1))
                } else if self.mbc1_mode {
                    upper << shift
                } else {
                    0
                }
            }
            CartridgeType::Mbc2 if switchable => low,
            CartridgeType::Mbc5 { .. } if switchable => (upper << 8) | low,
            _ => return if switchable { low } else { 0 },
        };
        bank & (self.header.rom_size / ROM_BANK_SIZE - 1)
    }

    fn ram_index(&self, address: u16) -> Option<usize> {
        if !self.ram_enabled || self.ram.is_empty() {
            return None;
        }
        let offset = usize::from(address - EXTERNAL_RAM_START);
        let index = match self.header.cartridge_type {
            CartridgeType::Mbc1 | CartridgeType::Mbc5 { .. } => {
                let bank = if matches!(self.header.cartridge_type, CartridgeType::Mbc1) {
                    if self.mbc1_mode { self.upper_bank } else { 0 }
                } else {
                    self.active_ram_bank
                };
                (usize::from(bank) * RAM_BANK_SIZE + offset) & (self.ram.len() - 1)
            }
            CartridgeType::Mbc2 => offset & 0x1FF,
            _ => usize::from(self.active_ram_bank) * RAM_BANK_SIZE + offset,
        };
        (index < self.ram.len()).then_some(index)
    }

    pub fn write(&mut self, address: u16, value: u8) {
        if (EXTERNAL_RAM_START..=EXTERNAL_RAM_END).contains(&address) {
            if let Some(index) = self.ram_index(address) {
                self.ram[index] = value;
            }
            return;
        }

        let ram_enable = value & 0x0F == 0x0A;
        match self.header.cartridge_type {
            CartridgeType::Mbc1 => match address {
                0x0000..=0x1FFF => self.ram_enabled = ram_enable,
                0x2000..=0x3FFF => self.active_bank = (value & 0x1F).max(1),
                0x4000..=0x5FFF => self.upper_bank = value & 3,
                0x6000..=0x7FFF => self.mbc1_mode = value & 1 != 0,
                _ => {}
            },
            CartridgeType::Mbc2 => match address {
                0x0000..=0x3FFF if address & 0x100 == 0 => self.ram_enabled = ram_enable,
                0x0000..=0x3FFF => self.active_bank = (value & 0x0F).max(1),
                _ => {}
            },
            CartridgeType::Mbc3RamBattery => match address {
                0x0000..=0x1FFF => self.ram_enabled = ram_enable,
                0x2000..=0x3FFF => self.active_bank = (value & 0x7F).max(1),
                0x4000..=0x5FFF if value <= 3 => self.active_ram_bank = value,
                _ => {}
            },
            CartridgeType::Mbc5 { rumble } => match address {
                0x0000..=0x1FFF => self.ram_enabled = value == 0x0A,
                0x2000..=0x2FFF => self.active_bank = value,
                0x3000..=0x3FFF => self.upper_bank = value & 1,
                0x4000..=0x5FFF => self.active_ram_bank = value & if rumble { 7 } else { 15 },
                _ => {}
            },
            CartridgeType::RomOnly | CartridgeType::Unknown(_) => {}
        }
    }
}

impl CartridgeHeader {
    pub fn parse(rom: &[u8]) -> Option<Self> {
        if rom.len() < HEADER_CHECKSUM_OFFSET + 1 {
            return None;
        }

        let cartridge_type = CartridgeType::from_code(rom[CARTRIDGE_TYPE_OFFSET]);
        let rom_size = rom_size_bytes(rom[ROM_SIZE_OFFSET])?;
        let ram_size = ram_size_bytes(rom[RAM_SIZE_OFFSET])?;
        let cgb_support = CgbSupport::from_flag(rom[CGB_FLAG_OFFSET]);

        let title_bytes = &rom[TITLE_START_OFFSET..=cgb_support.title_end()];
        let title_end = title_bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(title_bytes.len());
        let title = String::from_utf8_lossy(&title_bytes[..title_end]).to_string();

        let computed_checksum = Self::compute_checksum(rom)?;
        let stored_checksum = rom[HEADER_CHECKSUM_OFFSET];

        Some(Self {
            title,
            cartridge_type,
            rom_size,
            ram_size,
            cgb_support,
            computed_checksum,
            stored_checksum,
        })
    }

    fn compute_checksum(rom: &[u8]) -> Option<u8> {
        let mut checksum = 0u8;

        for byte in &rom[HEADER_CHECKSUM_START..=HEADER_CHECKSUM_END] {
            checksum = checksum.wrapping_sub(*byte).wrapping_sub(1);
        }

        Some(checksum)
    }

    pub fn checksum_valid(&self) -> bool {
        self.stored_checksum == self.computed_checksum
    }
}

impl CgbSupport {
    pub fn from_flag(flag: u8) -> Self {
        match flag {
            0x80 => Self::Supported,
            0xC0 => Self::Required,
            _ => Self::DmgOnly,
        }
    }

    pub fn title_end(&self) -> usize {
        match self {
            Self::DmgOnly => CGB_FLAG_OFFSET,
            Self::Supported | Self::Required => CGB_FLAG_OFFSET - 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_utils::make_test_rom;
    use super::*;

    #[test]
    fn reads_default_rom_bank() {
        let rom = make_test_rom();
        let cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.read(0x4000), Some(0x01));
    }

    #[test]
    fn switches_rom_bank() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        assert_eq!(cartridge.read(0x4000), Some(0x01));

        cartridge.write(0x2000, 0x05);

        assert_eq!(cartridge.read(0x4000), Some(0x05));
    }

    #[test]
    fn rom_bank_zero_maps_to_one() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0x2000, 0x00);

        assert_eq!(cartridge.read(0x4000), Some(0x01));
    }

    #[test]
    fn rom_bank_number_is_masked() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0x2000, 0x85);

        assert_eq!(cartridge.read(0x4000), Some(0x05));
    }

    #[test]
    fn reads_fixed_bank_zero() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0x2000, 0x05);

        assert_eq!(cartridge.read(0x0000), Some(0x00));
    }

    #[test]
    fn external_ram_is_disabled_by_default() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0xA000, 0x42);
        assert_eq!(cartridge.read(0xA000), None);
    }

    #[test]
    fn reads_and_writes_external_ram_when_enabled() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0x0000, 0x0A);
        cartridge.write(0xA000, 0x42);
        assert_eq!(cartridge.read(0xA000), Some(0x42));
    }

    #[test]
    fn switches_ram_bank() {
        let rom = make_test_rom();
        let mut cartridge = Cartridge::new(rom).unwrap();

        cartridge.write(0x0000, 0x0A);

        cartridge.write(0x4000, 0x01);
        cartridge.write(0xA000, 0x11);
        cartridge.write(0x4000, 0x02);
        cartridge.write(0xA000, 0x22);

        cartridge.write(0x4000, 0x01);
        assert_eq!(cartridge.read(0xA000), Some(0x11));

        cartridge.write(0x4000, 0x02);
        assert_eq!(cartridge.read(0xA000), Some(0x22));
    }
}
