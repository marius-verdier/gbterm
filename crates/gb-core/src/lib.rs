mod apu;
pub mod bus;
pub mod cartridge;
pub mod cpu;
pub mod gameboy;
pub mod joypad;
pub mod ppu;
pub mod serial;
pub mod timer;

pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}
