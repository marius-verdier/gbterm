mod registers;

use registers::Registers;

use crate::bus::Bus;
use crate::gameboy::DmgRevision;

pub struct Cpu {
    registers: Registers,
    ime: bool,
    ime_enable_delay: u8,
    halted: bool,
    halt_bug: bool,
    stopped: bool,
    cycles_this_step: u8,
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            registers: Registers::new(),
            ime: false,
            ime_enable_delay: 0,
            halted: false,
            halt_bug: false,
            stopped: false,
            cycles_this_step: 0,
        }
    }

    pub fn get_registers(&self) -> &Registers {
        &self.registers
    }

    pub fn new_dmg() -> Self {
        Self::after_boot(DmgRevision::DmgAbc, false)
    }

    pub(crate) fn after_boot(revision: DmgRevision, zero_checksum: bool) -> Self {
        let mut cpu = Self::new();
        let registers = &mut cpu.registers;
        let (af, bc, de, hl) = match revision {
            DmgRevision::Dmg0 => (0x0100, 0xFF13, 0x00C1, 0x8403),
            DmgRevision::DmgAbc if zero_checksum => (0x0180, 0x0013, 0x00D8, 0x014D),
            DmgRevision::DmgAbc => (0x01B0, 0x0013, 0x00D8, 0x014D),
        };
        registers.set_af(af);
        registers.set_bc(bc);
        registers.set_de(de);
        registers.set_hl(hl);
        registers.sp = 0xFFFE;
        registers.pc = 0x0100;
        cpu
    }

    fn tcycle(&mut self, bus: &mut Bus) {
        bus.tick();
        self.cycles_this_step += 1;
    }

    fn mcycle(&mut self, bus: &mut Bus) {
        for _ in 0..4 {
            self.tcycle(bus);
        }
    }

    fn read8_timed(&mut self, bus: &mut Bus, address: u16) -> u8 {
        self.mcycle(bus);
        bus.cpu_read8(address)
    }

    fn write8_timed(&mut self, bus: &mut Bus, address: u16, value: u8) {
        if Bus::write_precedes_divider_tick(address) {
            // TAC's gate sees the write before the final divider tick of the bus cycle.
            for _ in 0..3 {
                self.tcycle(bus);
            }
            bus.cpu_write8(address, value);
            self.tcycle(bus);
            return;
        }
        if matches!(address, 0xFF42 | 0xFF43 | 0xFF47..=0xFF4B) {
            // The PPU register write strobe opens at T3 of this M-cycle.
            self.tcycle(bus);
            self.tcycle(bus);
            bus.cpu_write8(address, value);
            self.tcycle(bus);
            self.tcycle(bus);
            return;
        }
        if address == 0xFF40 {
            let old = bus.read8(address);
            if old & value & 0x80 != 0 {
                self.tcycle(bus);
                // The DMG's display samples a rising BG enable a T-cycle
                // before the full LCDC write takes effect.
                if (value & !old) & 1 != 0 {
                    bus.cpu_write8(address, old | 1);
                }
                self.tcycle(bus);
                bus.cpu_write8(address, value);
                self.tcycle(bus);
                self.tcycle(bus);
                return;
            }
        }
        self.mcycle(bus);
        bus.cpu_write8(address, value);
    }

    fn fetch_word(&mut self, bus: &mut Bus) -> u16 {
        let low = self.fetch_byte(bus);
        let high = self.fetch_byte(bus);

        (high as u16) << 8 | (low as u16)
    }

    fn push_word(&mut self, bus: &mut Bus, word: u16) {
        let high = (word >> 8) as u8;
        let low = word as u8;

        self.registers.sp = self.registers.sp.wrapping_sub(1);
        self.write8_timed(bus, self.registers.sp, high);

        self.registers.sp = self.registers.sp.wrapping_sub(1);
        self.write8_timed(bus, self.registers.sp, low);
    }

    fn pop_word(&mut self, bus: &mut Bus) -> u16 {
        let low = self.read8_timed(bus, self.registers.sp);
        self.registers.sp = self.registers.sp.wrapping_add(1);
        let high = self.read8_timed(bus, self.registers.sp);
        self.registers.sp = self.registers.sp.wrapping_add(1);

        (high as u16) << 8 | low as u16
    }

    fn finish_interrupt_entry(&mut self, bus: &mut Bus) -> u8 {
        debug_assert_eq!(self.cycles_this_step, 4);
        self.ime = false;
        self.halted = false;
        self.ime_enable_delay = 0;

        // The caller has already spent the first M-cycle on an opcode fetch.
        self.mcycle(bus);

        let [high, low] = self.registers.pc.to_be_bytes();
        self.registers.sp = self.registers.sp.wrapping_sub(1);
        self.write8_timed(bus, self.registers.sp, high);

        // The high-byte push can write IE before the interrupt vector is latched.
        let vector = match bus.next_pending_interrupt() {
            Some(interrupt) => {
                bus.clear_interrupt(interrupt);
                interrupt.vector()
            }
            None => 0,
        };
        self.registers.sp = self.registers.sp.wrapping_sub(1);
        self.write8_timed(bus, self.registers.sp, low);

        self.mcycle(bus);

        self.registers.pc = vector;

        #[cfg(feature = "scanline-trace")]
        if vector == crate::bus::Interrupt::LcdStat.vector() {
            bus.trace_stat_vector();
        }

        20
    }

    fn jr_if(&mut self, bus: &mut Bus, condition: bool) -> u8 {
        let offset = self.fetch_byte(bus) as i8;

        if condition {
            self.registers.pc = self.registers.pc.wrapping_add_signed(offset as i16);

            12
        } else {
            8
        }
    }

    fn jp_if(&mut self, bus: &mut Bus, condition: bool) -> u8 {
        let address = self.fetch_word(bus);

        if condition {
            self.registers.pc = address;

            16
        } else {
            12
        }
    }

    fn inc(&mut self, value: u8) -> u8 {
        let result = value.wrapping_add(1);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag((value & 0x0F) == 0x0F);

        result
    }

    fn dec(&mut self, value: u8) -> u8 {
        let result = value.wrapping_sub(1);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(true);
        self.registers.set_half_carry_flag((value & 0x0F) == 0);

        result
    }

    fn add_a(&mut self, value: u8) {
        let a = self.registers.a;
        let result = a.wrapping_add(value);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers
            .set_half_carry_flag((a & 0x0F) + (value & 0x0F) > 0x0F);
        self.registers
            .set_carry_flag((a as u16) + (value as u16) > 0xFF);

        self.registers.a = result;
    }

    fn adc_a(&mut self, value: u8) {
        let a = self.registers.a;
        let carry = u8::from(self.registers.carry_flag());

        let result = a.wrapping_add(value).wrapping_add(carry);

        self.registers.set_zero_flag(result == 0);

        self.registers.set_subtract_flag(false);

        self.registers
            .set_half_carry_flag((a & 0x0F) + (value & 0x0F) + carry > 0x0F);

        self.registers
            .set_carry_flag((a as u16) + (value as u16) + (carry as u16) > 0xFF);

        self.registers.a = result;
    }

    fn sub_a(&mut self, value: u8) {
        let a = self.registers.a;
        let result = a.wrapping_sub(value);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(true);

        self.registers
            .set_half_carry_flag((a & 0x0F) < (value & 0x0F));
        self.registers.set_carry_flag(a < value);

        self.registers.a = result;
    }

    fn sbc_a(&mut self, value: u8) {
        let a = self.registers.a;
        let carry = u8::from(self.registers.carry_flag());

        let result = a.wrapping_sub(value).wrapping_sub(carry);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(true);

        self.registers
            .set_half_carry_flag((a & 0x0F) < ((value & 0x0F) + carry));
        self.registers
            .set_carry_flag((a as u16) < (value as u16 + carry as u16));

        self.registers.a = result;
    }

    fn and_a(&mut self, value: u8) {
        self.registers.a &= value;

        self.registers.set_zero_flag(self.registers.a == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(true);
        self.registers.set_carry_flag(false);
    }

    fn xor_a(&mut self, value: u8) {
        self.registers.a ^= value;

        self.registers.set_zero_flag(self.registers.a == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(false);
    }

    fn or_a(&mut self, value: u8) {
        self.registers.a |= value;

        self.registers.set_zero_flag(self.registers.a == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(false);
    }

    fn cp_a(&mut self, value: u8) {
        let a = self.registers.a;
        let result = a.wrapping_sub(value);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(true);

        self.registers
            .set_half_carry_flag((a & 0x0F) < (value & 0x0F));
        self.registers.set_carry_flag(a < value);
    }

    fn call_if(&mut self, bus: &mut Bus, condition: bool) -> u8 {
        let address = self.fetch_word(bus);
        if condition {
            self.mcycle(bus);
            self.push_word(bus, self.registers.pc);
            self.registers.pc = address;
            24
        } else {
            12
        }
    }

    fn ret_if(&mut self, bus: &mut Bus, condition: bool) -> u8 {
        self.mcycle(bus);
        if condition {
            self.registers.pc = self.pop_word(bus);
            self.mcycle(bus);
            20
        } else {
            8
        }
    }

    fn complete_cycles(&mut self, bus: &mut Bus, target_cycles: u8) {
        while self.cycles_this_step < target_cycles {
            self.mcycle(bus);
        }

        debug_assert_eq!(self.cycles_this_step, target_cycles);
    }

    fn rst(&mut self, bus: &mut Bus, address: u16) -> u8 {
        self.mcycle(bus);
        self.push_word(bus, self.registers.pc);
        self.registers.pc = address;

        16
    }

    fn rlca(&mut self) {
        let a = self.registers.a;
        let carry = (a & 0x80) != 0;

        self.registers.a = a.rotate_left(1);

        self.registers.set_zero_flag(false);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);
    }

    fn rrca(&mut self) {
        let a = self.registers.a;
        let carry = (a & 0x01) != 0;

        self.registers.a = a.rotate_right(1);

        self.registers.set_zero_flag(false);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);
    }

    fn rla(&mut self) {
        let a = self.registers.a;
        let old_carry = u8::from(self.registers.carry_flag());
        let carry = (a & 0x80) != 0;

        self.registers.a = (a << 1) | old_carry;

        self.registers.set_zero_flag(false);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);
    }

    fn rra(&mut self) {
        let a = self.registers.a;
        let old_carry = u8::from(self.registers.carry_flag());
        let carry = (a & 0x01) != 0;

        self.registers.a = (a >> 1) | (old_carry << 7);

        self.registers.set_zero_flag(false);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);
    }

    fn add_hl(&mut self, value: u16) {
        let hl = self.registers.hl();
        let result = hl.wrapping_add(value);

        self.registers.set_subtract_flag(false);
        self.registers
            .set_half_carry_flag((hl & 0x0FFF) + (value & 0x0FFF) > 0x0FFF);
        self.registers
            .set_carry_flag((hl as u32) + (value as u32) > 0xFFFF);

        self.registers.set_hl(result);
    }

    fn add_sp_offset(&mut self, offset: i8) -> u16 {
        let sp = self.registers.sp;
        let offset_u8 = offset as u8;

        let result = sp.wrapping_add_signed(offset as i16);

        self.registers.set_zero_flag(false);
        self.registers.set_subtract_flag(false);
        self.registers
            .set_half_carry_flag((sp & 0x000F) + ((offset_u8 as u16) & 0x000F) > 0x000F);
        self.registers
            .set_carry_flag((sp & 0x00FF) + (offset_u8 as u16) > 0x00FF);

        result
    }

    fn cpl(&mut self) {
        self.registers.a = !self.registers.a;

        self.registers.set_subtract_flag(true);
        self.registers.set_half_carry_flag(true);
    }

    fn scf(&mut self) {
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(true);
    }

    fn ccf(&mut self) {
        let carry = self.registers.carry_flag();

        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(!carry);
    }

    fn daa(&mut self) {
        let mut a = self.registers.a;
        let mut corr = 0;
        let mut carry = self.registers.carry_flag();

        if !self.registers.subtract_flag() {
            if self.registers.half_carry_flag() || (a & 0x0F) > 0x09 {
                corr |= 0x06;
            }

            if self.registers.carry_flag() || a > 0x99 {
                corr |= 0x60;
                carry = true;
            }

            a = a.wrapping_add(corr);
        } else {
            if self.registers.half_carry_flag() {
                corr |= 0x06;
            }

            if self.registers.carry_flag() {
                corr |= 0x60;
            }

            a = a.wrapping_sub(corr);
        }

        self.registers.a = a;
        self.registers.set_zero_flag(a == 0);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);
    }

    fn update_ime_delay(&mut self) {
        if self.ime_enable_delay == 0 {
            return;
        }

        self.ime_enable_delay -= 1;

        if self.ime_enable_delay == 0 {
            self.ime = true;
        }
    }

    fn rlc(&mut self, value: u8) -> u8 {
        let carry = (value & 0x80) != 0;
        let result = value.rotate_left(1);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn rrc(&mut self, value: u8) -> u8 {
        let carry = (value & 0x01) != 0;

        let result = value.rotate_right(1);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn rl(&mut self, value: u8) -> u8 {
        let old_carry = u8::from(self.registers.carry_flag());
        let carry = (value & 0x80) != 0;

        let result = (value << 1) | old_carry;

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn rr(&mut self, value: u8) -> u8 {
        let old_carry = u8::from(self.registers.carry_flag());
        let carry = (value & 0x01) != 0;

        let result = (value >> 1) | (old_carry << 7);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn sla(&mut self, value: u8) -> u8 {
        let carry = (value & 0x80) != 0;
        let result = value << 1;

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn sra(&mut self, value: u8) -> u8 {
        let carry = (value & 0x01) != 0;
        let result = (value >> 1) | (value & 0x80);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn swap(&mut self, value: u8) -> u8 {
        let result = value.rotate_left(4);

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(false);

        result
    }

    fn srl(&mut self, value: u8) -> u8 {
        let carry = (value & 0x01) != 0;
        let result = value >> 1;

        self.registers.set_zero_flag(result == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(false);
        self.registers.set_carry_flag(carry);

        result
    }

    fn bit(&mut self, value: u8, bit: u8) {
        let mask = 1 << bit;

        self.registers.set_zero_flag(value & mask == 0);
        self.registers.set_subtract_flag(false);
        self.registers.set_half_carry_flag(true);
    }

    fn res(value: u8, bit: u8) -> u8 {
        value & !(1 << bit)
    }

    fn set(value: u8, bit: u8) -> u8 {
        value | (1 << bit)
    }

    fn exec_cb(&mut self, bus: &mut Bus, opcode: u8) -> u8 {
        match opcode {
            0x00..=0x07 => {
                // RLC r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.rlc(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.rlc(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x08..=0x0F => {
                // RRC r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.rrc(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.rrc(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x10..=0x17 => {
                // RL r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.rl(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.rl(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x18..=0x1F => {
                // RR r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.rr(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.rr(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x20..=0x27 => {
                // SLA r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.sla(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.sla(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x28..=0x2F => {
                // SRA r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.sra(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.sra(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x30..=0x37 => {
                // SWAP
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.swap(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.swap(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x38..=0x3F => {
                // SRL r
                let register_code = opcode & 0b111;
                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);
                    let result = self.srl(value);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.srl(value);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0x40..=0x7F => {
                // BIT b,r
                let bit = (opcode >> 3) & 0b111;
                let register_code = opcode & 0b111;

                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.bit(value, bit);
                    12
                } else {
                    let value = self.read_register_from_code(register_code);
                    self.bit(value, bit);
                    8
                }
            }

            0x80..=0xBF => {
                // RES b,r
                let bit = (opcode >> 3) & 0b111;
                let register_code = opcode & 0b111;

                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    let result = Self::res(value, bit);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = Self::res(value, bit);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }

            0xC0..=0xFF => {
                // SET b,r
                let bit = (opcode >> 3) & 0b111;
                let register_code = opcode & 0b111;

                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    let result = Self::set(value, bit);

                    self.write8_timed(bus, address, result);
                    16
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = Self::set(value, bit);

                    self.write_register_from_code(register_code, result);
                    8
                }
            }
        }
    }

    pub fn step(&mut self, bus: &mut Bus) -> u8 {
        self.step_with_opcode(bus).0
    }

    pub(crate) fn step_with_opcode(&mut self, bus: &mut Bus) -> (u8, Option<u8>) {
        self.cycles_this_step = 0;
        if self.halted || self.stopped {
            if bus.next_pending_interrupt().is_none() {
                self.mcycle(bus);
                return (4, None);
            }
            self.halted = false;
            self.stopped = false;
        }

        // IF & IE are transparent during T1/T2 of an opcode fetch. An IRQ
        // sampled here consumes the fetch as the first interrupt M-cycle.
        self.tcycle(bus);
        self.tcycle(bus);
        let fetch_interrupted = self.ime && bus.next_pending_interrupt().is_some();
        self.tcycle(bus);
        self.tcycle(bus);
        if fetch_interrupted {
            let cycles = self.finish_interrupt_entry(bus);
            return (cycles, None);
        }
        let opcode = self.read_pc_and_advance(bus);

        let cycles = match opcode {
            0x00 => 4, // NOP
            0x01 => {
                // LD BC,d16
                let value = self.fetch_word(bus);
                self.registers.set_bc(value);
                12
            }

            0x11 => {
                // LD DE,d16
                let value = self.fetch_word(bus);
                self.registers.set_de(value);
                12
            }

            0x21 => {
                // LD HL,d16
                let value = self.fetch_word(bus);
                self.registers.set_hl(value);
                12
            }

            0x31 => {
                // LD SP,d16
                let value = self.fetch_word(bus);
                self.registers.sp = value;
                12
            }

            0x06 => {
                // LD B,d8
                let value = self.fetch_byte(bus);
                self.registers.b = value;
                8
            }

            0x0E => {
                // LD C,d8
                let value = self.fetch_byte(bus);
                self.registers.c = value;
                8
            }

            0x16 => {
                // LD D,d8
                let value = self.fetch_byte(bus);
                self.registers.d = value;
                8
            }

            0x1E => {
                // LD E,d8
                let value = self.fetch_byte(bus);
                self.registers.e = value;
                8
            }

            0x26 => {
                // LD H,d8
                let value = self.fetch_byte(bus);
                self.registers.h = value;
                8
            }

            0x2E => {
                // LD L,d8
                let value = self.fetch_byte(bus);
                self.registers.l = value;
                8
            }

            0x3E => {
                // LD A,d8
                let value = self.fetch_byte(bus);
                self.registers.a = value;
                8
            }

            0x76 => {
                // HALT + HALT BUG
                if !self.ime && bus.pending_interrupts() != 0 {
                    self.halt_bug = true;
                } else {
                    self.halted = true;
                }

                4
            }

            0x40..=0x7F => {
                // LD R, R
                let destination = (opcode >> 3) & 0b111;
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.write_register_from_code(destination, value);

                    8
                } else if destination == 6 {
                    let value = self.read_register_from_code(source);
                    let address = self.registers.hl();

                    self.write8_timed(bus, address, value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.write_register_from_code(destination, value);

                    4
                }
            }

            0xF3 => {
                // DI
                self.ime = false;
                self.ime_enable_delay = 0;

                4
            }

            0xFB => {
                // EI
                if self.ime_enable_delay == 0 {
                    self.ime_enable_delay = 2;
                }

                4
            }

            0xD9 => {
                // RETI
                self.registers.pc = self.pop_word(bus);
                self.ime = true;
                self.ime_enable_delay = 0;

                16
            }

            0xC3 => {
                // JP a16 -> absolute
                let address = self.fetch_word(bus);
                self.registers.pc = address;

                16
            }

            0x18 => {
                // JR r8 -> relative
                let offset = self.fetch_byte(bus) as i8;

                self.registers.pc = self.registers.pc.wrapping_add_signed(offset as i16);

                12
            }

            0x20 => self.jr_if(bus, !self.registers.zero_flag()),
            0x28 => self.jr_if(bus, self.registers.zero_flag()),
            0x30 => self.jr_if(bus, !self.registers.carry_flag()),
            0x38 => self.jr_if(bus, self.registers.carry_flag()),

            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                // INC r
                let register_code = (opcode >> 3) & 0b111;

                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    let result = self.inc(value);
                    self.write8_timed(bus, address, result);

                    12
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.inc(value);

                    self.write_register_from_code(register_code, result);

                    4
                }
            }
            // INC rr
            0x03 => {
                self.registers.set_bc(self.registers.bc().wrapping_add(1));
                8
            }
            0x13 => {
                self.registers.set_de(self.registers.de().wrapping_add(1));
                8
            }
            0x23 => {
                self.registers.set_hl(self.registers.hl().wrapping_add(1));
                8
            }
            0x33 => {
                self.registers.sp = self.registers.sp.wrapping_add(1);
                8
            }

            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                // DEC r
                let register_code = (opcode >> 3) & 0b111;

                if register_code == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    let result = self.dec(value);
                    self.write8_timed(bus, address, result);

                    12
                } else {
                    let value = self.read_register_from_code(register_code);
                    let result = self.dec(value);

                    self.write_register_from_code(register_code, result);

                    4
                }
            }
            // DEC rr
            0x0B => {
                self.registers.set_bc(self.registers.bc().wrapping_sub(1));
                8
            }
            0x1B => {
                self.registers.set_de(self.registers.de().wrapping_sub(1));
                8
            }
            0x2B => {
                self.registers.set_hl(self.registers.hl().wrapping_sub(1));
                8
            }
            0x3B => {
                self.registers.sp = self.registers.sp.wrapping_sub(1);
                8
            }

            0x80..=0x87 => {
                // ADD A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.add_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.add_a(value);

                    4
                }
            }

            // ADD HL,rr
            0x09 => {
                self.add_hl(self.registers.bc());
                8
            }
            0x19 => {
                self.add_hl(self.registers.de());
                8
            }
            0x29 => {
                self.add_hl(self.registers.hl());
                8
            }
            0x39 => {
                self.add_hl(self.registers.sp);
                8
            }

            0x88..=0x8F => {
                // ADC A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.adc_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.adc_a(value);

                    4
                }
            }

            0x90..=0x97 => {
                // SUB A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.sub_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.sub_a(value);

                    4
                }
            }

            0x98..=0x9F => {
                // SBC A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.sbc_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.sbc_a(value);

                    4
                }
            }

            0xA0..=0xA7 => {
                // AND A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.and_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.and_a(value);

                    4
                }
            }

            0xA8..=0xAF => {
                // XOR A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.xor_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.xor_a(value);

                    4
                }
            }

            0xB0..=0xB7 => {
                // OR A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.or_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.or_a(value);

                    4
                }
            }

            0xB8..=0xBF => {
                // CP A, r
                let source = opcode & 0b111;

                if source == 6 {
                    let address = self.registers.hl();
                    let value = self.read8_timed(bus, address);

                    self.cp_a(value);

                    8
                } else {
                    let value = self.read_register_from_code(source);
                    self.cp_a(value);

                    4
                }
            }

            0xC6 => {
                // ADD A,d8
                let value = self.fetch_byte(bus);
                self.add_a(value);

                8
            }

            0xCE => {
                // ADC A,d8
                let value = self.fetch_byte(bus);
                self.adc_a(value);

                8
            }

            0xD6 => {
                // SUB A,d8
                let value = self.fetch_byte(bus);
                self.sub_a(value);

                8
            }

            0xDE => {
                // SBC A,d8
                let value = self.fetch_byte(bus);
                self.sbc_a(value);

                8
            }

            0xE6 => {
                // AND d8
                let value = self.fetch_byte(bus);
                self.and_a(value);

                8
            }

            0xEE => {
                // XOR d8
                let value = self.fetch_byte(bus);
                self.xor_a(value);

                8
            }

            0xF6 => {
                // OR d8
                let value = self.fetch_byte(bus);
                self.or_a(value);

                8
            }

            0xFE => {
                // CP d8
                let value = self.fetch_byte(bus);
                self.cp_a(value);

                8
            }

            0xC5 => {
                // PUSH BC
                self.mcycle(bus);
                self.push_word(bus, self.registers.bc());
                16
            }

            0xD5 => {
                // PUSH DE
                self.mcycle(bus);
                self.push_word(bus, self.registers.de());
                16
            }

            0xE5 => {
                // PUSH HL
                self.mcycle(bus);
                self.push_word(bus, self.registers.hl());
                16
            }

            0xF5 => {
                // PUSH AF
                self.mcycle(bus);
                self.push_word(bus, self.registers.af());
                16
            }

            0xC1 => {
                // POP BC
                let value = self.pop_word(bus);
                self.registers.set_bc(value);
                12
            }

            0xD1 => {
                // POP DE
                let value = self.pop_word(bus);
                self.registers.set_de(value);
                12
            }

            0xE1 => {
                // POP HL
                let value = self.pop_word(bus);
                self.registers.set_hl(value);
                12
            }

            0xF1 => {
                // POP AF
                let value = self.pop_word(bus);
                self.registers.set_af(value);
                12
            }

            0xCD => {
                // CALL a16
                let address = self.fetch_word(bus);
                self.mcycle(bus);
                self.push_word(bus, self.registers.pc);

                self.registers.pc = address;

                24
            }

            0xC9 => {
                self.registers.pc = self.pop_word(bus);
                16
            }

            // CALL cc,a16
            0xC4 => self.call_if(bus, !self.registers.zero_flag()),
            0xCC => self.call_if(bus, self.registers.zero_flag()),
            0xD4 => self.call_if(bus, !self.registers.carry_flag()),
            0xDC => self.call_if(bus, self.registers.carry_flag()),

            // RET cc
            0xC0 => self.ret_if(bus, !self.registers.zero_flag()),
            0xC8 => self.ret_if(bus, self.registers.zero_flag()),
            0xD0 => self.ret_if(bus, !self.registers.carry_flag()),
            0xD8 => self.ret_if(bus, self.registers.carry_flag()),

            // RST
            0xC7 => self.rst(bus, 0x00),
            0xCF => self.rst(bus, 0x08),
            0xD7 => self.rst(bus, 0x10),
            0xDF => self.rst(bus, 0x18),
            0xE7 => self.rst(bus, 0x20),
            0xEF => self.rst(bus, 0x28),
            0xF7 => self.rst(bus, 0x30),
            0xFF => self.rst(bus, 0x38),

            // RLCA
            0x07 => {
                self.rlca();
                4
            }
            // RRCA
            0x0F => {
                self.rrca();
                4
            }
            // RLA
            0x17 => {
                self.rla();
                4
            }
            // RRA
            0x1F => {
                self.rra();
                4
            }

            // CB
            0xCB => {
                let cb_opcode = self.fetch_byte(bus);
                self.exec_cb(bus, cb_opcode)
            }

            // LD Memory
            0x02 => {
                // BC, A
                self.write8_timed(bus, self.registers.bc(), self.registers.a);
                8
            }
            0x12 => {
                // DE, A
                self.write8_timed(bus, self.registers.de(), self.registers.a);
                8
            }
            0x0A => {
                // A, BC
                self.registers.a = self.read8_timed(bus, self.registers.bc());
                8
            }
            0x1A => {
                // A, DE
                self.registers.a = self.read8_timed(bus, self.registers.de());
                8
            }
            0x22 => {
                // HL+, A
                let address = self.registers.hl();

                self.write8_timed(bus, address, self.registers.a);
                self.registers.set_hl(address.wrapping_add(1));

                8
            }
            0x32 => {
                // HL-, A
                let address = self.registers.hl();

                self.write8_timed(bus, address, self.registers.a);
                self.registers.set_hl(address.wrapping_sub(1));

                8
            }
            0x2A => {
                // A,HL+
                let address = self.registers.hl();

                self.registers.a = self.read8_timed(bus, address);
                self.registers.set_hl(address.wrapping_add(1));

                8
            }
            0x3A => {
                // A,HL-
                let address = self.registers.hl();

                self.registers.a = self.read8_timed(bus, address);
                self.registers.set_hl(address.wrapping_sub(1));

                8
            }
            0x36 => {
                // HL,d8
                let value = self.fetch_byte(bus);
                let address = self.registers.hl();

                self.write8_timed(bus, address, value);

                12
            }
            0xEA => {
                // a16,A
                let address = self.fetch_word(bus);
                self.write8_timed(bus, address, self.registers.a);

                16
            }
            0xFA => {
                // A,a16
                let address = self.fetch_word(bus);
                self.registers.a = self.read8_timed(bus, address);

                16
            }
            0x08 => {
                // a16,SP
                let address = self.fetch_word(bus);
                let sp = self.registers.sp;

                self.write8_timed(bus, address, sp as u8);
                self.write8_timed(bus, address.wrapping_add(1), (sp >> 8) as u8);

                20
            }

            // LDH
            0xE0 => {
                // a8, A
                let offset = self.fetch_byte(bus);
                let address = 0xFF00u16 + offset as u16;

                self.write8_timed(bus, address, self.registers.a);

                12
            }
            0xF0 => {
                // A, a8
                let offset = self.fetch_byte(bus);
                let address = 0xFF00u16 + offset as u16;

                self.registers.a = self.read8_timed(bus, address);

                12
            }
            0xE2 => {
                // C, A
                let address = 0xFF00u16 + self.registers.c as u16;

                self.write8_timed(bus, address, self.registers.a);
                8
            }
            0xF2 => {
                // A, C
                let address = 0xFF00u16 + self.registers.c as u16;

                self.registers.a = self.read8_timed(bus, address);
                8
            }

            0xF9 => {
                // LD SP, HL
                self.registers.sp = self.registers.hl();
                8
            }

            0xE8 => {
                // ADD SP,r8
                let offset = self.fetch_byte(bus) as i8;
                self.registers.sp = self.add_sp_offset(offset);

                16
            }

            0xF8 => {
                // LD HL, SP+r8
                let offset = self.fetch_byte(bus) as i8;
                let result = self.add_sp_offset(offset);

                self.registers.set_hl(result);
                12
            }

            0x27 => {
                // DAA
                self.daa();
                4
            }
            0x2F => {
                // CPL
                self.cpl();
                4
            }
            0x37 => {
                // SCF
                self.scf();
                4
            }
            0x3F => {
                // CCF
                self.ccf();
                4
            }

            // JP NZ,a16
            0xC2 => self.jp_if(bus, !self.registers.zero_flag()),
            //JP Z,a16
            0xCA => self.jp_if(bus, self.registers.zero_flag()),
            // JP NC,a16
            0xD2 => self.jp_if(bus, !self.registers.carry_flag()),
            // JP C,a16
            0xDA => self.jp_if(bus, self.registers.carry_flag()),
            // JP HL
            0xE9 => {
                self.registers.pc = self.registers.hl();
                4
            }

            0x10 => {
                // STOP
                // self.fetch_byte(bus);
                self.stopped = true;
                4
            }
            _ => todo!("Opcode {opcode:02X} not implemented"),
        };

        self.complete_cycles(bus, cycles);

        self.update_ime_delay();

        (cycles, Some(opcode))
    }

    fn fetch_byte(&mut self, bus: &mut Bus) -> u8 {
        self.mcycle(bus);
        self.read_pc_and_advance(bus)
    }

    fn read_pc_and_advance(&mut self, bus: &Bus) -> u8 {
        let read_opcode = bus.cpu_read8(self.registers.pc);

        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.registers.pc = self.registers.pc.wrapping_add(1);
        }

        read_opcode
    }

    fn read_register_from_code(&self, code: u8) -> u8 {
        match code {
            0 => self.registers.b,
            1 => self.registers.c,
            2 => self.registers.d,
            3 => self.registers.e,
            4 => self.registers.h,
            5 => self.registers.l,
            6 => unreachable!("register code 6 represents HL"),
            7 => self.registers.a,
            _ => unreachable!("register code does not match"),
        }
    }
    fn write_register_from_code(&mut self, code: u8, value: u8) {
        match code {
            0 => self.registers.b = value,
            1 => self.registers.c = value,
            2 => self.registers.d = value,
            3 => self.registers.e = value,
            4 => self.registers.h = value,
            5 => self.registers.l = value,
            6 => unreachable!("register code 6 represents HL"),
            7 => self.registers.a = value,
            _ => unreachable!("register code does not match"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bus::{Interrupt, test_utils::make_test_bus},
        cartridge::{Cartridge, test_utils::make_test_rom},
        gameboy::GameBoy,
    };

    #[test]
    fn test_opcode_fetch_and_pc_increment() {
        let mut cpu = Cpu::new();
        let mut bus = make_test_bus();

        cpu.registers.pc = 0x4000;
        assert_eq!(cpu.fetch_byte(&mut bus), 0x01);
        assert_eq!(cpu.registers.pc, 0x4001);
    }

    #[test]
    fn lcdc_write_enables_background_before_end_of_cpu_cycle() {
        let mut rom = make_test_rom();
        rom[0x100] = 0x77; // LD [HL], A
        let mut bus = Bus::new(Cartridge::new(rom).unwrap());
        let mut cpu = Cpu::new_dmg();
        cpu.registers.set_hl(0xFF40);
        cpu.registers.a = 0x91;

        for address in (0x8000..0x8010).step_by(2) {
            bus.write8(address, 0xFF);
        }
        bus.write8(0xFF47, 0xE4);
        bus.write8(0xFF40, 0x90);
        for _ in 0..96 {
            bus.tick();
        }

        assert_eq!(cpu.step(&mut bus), 8);
        for _ in 0..16 {
            bus.tick();
        }

        assert_eq!(bus.framebuffer()[..10], [0; 10]);
        assert_eq!(bus.framebuffer()[10..16], [1; 6]);
    }

    #[test]
    fn executes_nop() {
        let mut cpu = Cpu::new_dmg();
        let mut bus = make_test_bus();

        let cycles = cpu.step(&mut bus);

        assert_eq!(cycles, 4);
        assert_eq!(cpu.registers.pc, 0x0101);
    }

    #[test]
    fn executes_all_ld_rr_d16() {
        let mut rom = crate::cartridge::test_utils::make_test_rom();

        rom[0x0100] = 0x01;
        rom[0x0101] = 0x34;
        rom[0x0102] = 0x12;

        rom[0x0103] = 0x11;
        rom[0x0104] = 0x78;
        rom[0x0105] = 0x56;

        rom[0x0106] = 0x21;
        rom[0x0107] = 0xBC;
        rom[0x0108] = 0x9A;

        rom[0x0109] = 0x31;
        rom[0x010A] = 0xFE;
        rom[0x010B] = 0xFF;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.bc(), 0x1234);

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.de(), 0x5678);

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.hl(), 0x9ABC);

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.sp, 0xFFFE);

        assert_eq!(cpu.registers.pc, 0x010C);
    }

    #[test]
    fn executes_all_ld_r_d8() {
        let mut rom = crate::cartridge::test_utils::make_test_rom();

        rom[0x0100] = 0x06;
        rom[0x0101] = 0x11;

        rom[0x0102] = 0x0E;
        rom[0x0103] = 0x22;

        rom[0x0104] = 0x16;
        rom[0x0105] = 0x33;

        rom[0x0106] = 0x1E;
        rom[0x0107] = 0x44;

        rom[0x0108] = 0x26;
        rom[0x0109] = 0x55;

        rom[0x010A] = 0x2E;
        rom[0x010B] = 0x66;

        rom[0x010C] = 0x3E;
        rom[0x010D] = 0x77;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.b, 0x11);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.c, 0x22);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.d, 0x33);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.e, 0x44);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.h, 0x55);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.l, 0x66);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x77);
    }

    #[test]
    fn pushes_word_on_stack() {
        let mut cpu = Cpu::new_dmg();
        let mut bus = make_test_bus();

        assert_eq!(cpu.registers.sp, 0xFFFE);

        cpu.push_word(&mut bus, 0x1234);

        assert_eq!(cpu.registers.sp, 0xFFFC);
        assert_eq!(bus.read8(0xFFFC), 0x34);
        assert_eq!(bus.read8(0xFFFD), 0x12);
    }

    #[test]
    fn interrupt_service() {
        let mut cpu = Cpu::new_dmg();
        let mut bus = make_test_bus();

        cpu.registers.pc = 0x1234;
        cpu.ime = true;

        bus.request_interrupt(Interrupt::Timer);
        bus.enable_interrupt(Interrupt::Timer);

        let cycles = cpu.step(&mut bus);
        assert_eq!(cpu.cycles_this_step, cycles);

        assert_eq!(cpu.registers.pc, 0x0050);
        assert_eq!(cpu.registers.sp, 0xFFFC);
        assert_eq!(bus.read8(0xFFFC), 0x34);
        assert_eq!(bus.read8(0xFFFD), 0x12);

        assert!(!cpu.ime);
        assert_eq!(cycles, 20);
    }

    #[test]
    fn stat_request_during_opcode_fetch_uses_the_t2_sample() {
        for irq_dot in 1..=4 {
            let mut cpu = Cpu::new_dmg();
            let mut bus = make_test_bus();
            cpu.ime = true;
            cpu.registers.pc = 0xC000;
            bus.write8(0xC000, 0x3C); // INC A
            bus.write8(0xFF40, 0);
            bus.write8(0xFF40, 0x80);
            bus.write8(0xFF41, 0x20);
            bus.write8(0xFFFF, 0x02);
            bus.write8(0xFF0F, 0);
            // On the shortened LCD-on line the line-end pulse is at dot 450.
            for _ in 0..450 - irq_dot {
                bus.tick();
            }

            let before = cpu.registers.a;
            let result = cpu.step_with_opcode(&mut bus);
            if irq_dot <= 2 {
                assert_eq!(result, (20, None));
                assert_eq!(cpu.registers.a, before);
                assert_eq!(cpu.registers.pc, 0x48);
                assert_eq!(bus.read8(0xFFFC), 0);
            } else {
                assert_eq!(result, (4, Some(0x3C)));
                assert_eq!(cpu.registers.a, before.wrapping_add(1));
                assert_eq!(cpu.step_with_opcode(&mut bus), (20, None));
                assert_eq!(bus.read8(0xFFFC), 1);
            }
            assert_eq!(bus.read8(0xFFFD), 0xC0);
        }
    }

    #[test]
    fn step_services_pending_interrupt_when_ime_is_enabled() {
        let mut cpu = Cpu::new_dmg();
        let mut bus = make_test_bus();

        cpu.registers.pc = 0x1234;
        cpu.ime = true;

        bus.request_interrupt(Interrupt::Timer);
        bus.enable_interrupt(Interrupt::Timer);

        let cycles = cpu.step(&mut bus);

        assert_eq!(cycles, 20);
        assert_eq!(cpu.registers.pc, 0x0050);
        assert_eq!(cpu.registers.sp, 0xFFFC);

        assert_eq!(bus.read8(0xFFFC), 0x34);
        assert_eq!(bus.read8(0xFFFD), 0x12);

        assert!(!cpu.ime);
    }

    #[test]
    fn executes_jp_a16() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xC3;
        rom[0x0101] = 0x34;
        rom[0x0102] = 0x12;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        let cycles = cpu.step(&mut bus);

        assert_eq!(cycles, 16);
        assert_eq!(cpu.registers.pc, 0x1234)
    }

    #[test]
    fn exec_jr_offset() {
        let mut rom = crate::cartridge::test_utils::make_test_rom();

        rom[0x0100] = 0x18;
        rom[0x0101] = 0x05;
        rom[0x0107] = 0x18;
        rom[0x0108] = 0xFD;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.pc, 0x0107);

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.pc, 0x0106);
    }

    #[test]
    fn executes_inc_register_and_memory() {
        let mut rom = crate::cartridge::test_utils::make_test_rom();

        rom[0x0100] = 0x04; // INC B
        rom[0x0101] = 0x34; // INC [HL]

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.b = 0x0F;
        cpu.registers.set_hl(0xC123);

        bus.write8(0xC123, 0xFF);

        cpu.registers.set_carry_flag(true);

        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.b, 0x10);
        assert!(cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(bus.read8(0xC123), 0x00);
        assert!(cpu.registers.zero_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());
    }

    #[test]
    fn executes_dec_register_and_memory() {
        let mut rom = crate::cartridge::test_utils::make_test_rom();

        rom[0x0100] = 0x05; // DEC B
        rom[0x0101] = 0x35; // DEC [HL]

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.b = 0x10;
        cpu.registers.set_hl(0xC123);

        bus.write8(0xC123, 0x01);

        cpu.registers.set_carry_flag(true);

        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.b, 0x0F);
        assert!(cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(cpu.registers.subtract_flag());

        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(bus.read8(0xC123), 0x00);
        assert!(cpu.registers.zero_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());
        assert!(cpu.registers.subtract_flag());
    }

    #[test]
    fn executes_add_adc_sub_sbc_sequence() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0x80; // ADD A,B
        rom[0x0101] = 0x89; // ADC A,C
        rom[0x0102] = 0x92; // SUB D
        rom[0x0103] = 0x9B; // SBC A,E

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.a = 0xFF;
        cpu.registers.b = 0x01;
        cpu.registers.c = 0x0F;
        cpu.registers.d = 0x20;
        cpu.registers.e = 0x0F;

        // 0xFF + 0x01 = 0x00, carry = 1
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0x00);
        assert!(cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());

        // 0x00 + 0x0F + carry(1) = 0x10
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0x10);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // 0x10 - 0x20 = 0xF0, borrow = 1
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xF0);
        assert!(!cpu.registers.zero_flag());
        assert!(cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());

        // 0xF0 - 0x0F - carry(1) = 0xE0
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xE0);
        assert!(!cpu.registers.zero_flag());
        assert!(cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn executes_and_xor_or_cp_sequence() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xA0; // AND B
        rom[0x0101] = 0xA9; // XOR C
        rom[0x0102] = 0xB2; // OR D
        rom[0x0103] = 0xBB; // CP E

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.a = 0xAC;
        cpu.registers.b = 0xF0;
        cpu.registers.c = 0x0F;
        cpu.registers.d = 0x33;
        cpu.registers.e = 0xBF;

        // AC & F0 = A0
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xA0);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // A0 ^ 0F = AF
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xAF);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // AF | 33 = BF
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xBF);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // BF - BF = 0 pour les flags,
        // mais CP ne modifie PAS A
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xBF);
        assert!(cpu.registers.zero_flag());
        assert!(cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn executes_call_and_ret() {
        let mut rom = make_test_rom();

        // 0x0100: CALL 0x0200
        rom[0x0100] = 0xCD;
        rom[0x0101] = 0x00;
        rom[0x0102] = 0x02;

        // Adresse de retour
        rom[0x0103] = 0x00; // NOP

        // 0x0200: RET
        rom[0x0200] = 0xC9;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        assert_eq!(cpu.registers.pc, 0x0100);
        assert_eq!(cpu.registers.sp, 0xFFFE);

        // CALL 0x0200
        assert_eq!(cpu.step(&mut bus), 24);

        assert_eq!(cpu.registers.pc, 0x0200);
        assert_eq!(cpu.registers.sp, 0xFFFC);

        // CALL doit avoir sauvegardé l'adresse de retour 0x0103
        assert_eq!(bus.read8(0xFFFC), 0x03);
        assert_eq!(bus.read8(0xFFFD), 0x01);

        // RET
        assert_eq!(cpu.step(&mut bus), 16);

        assert_eq!(cpu.registers.pc, 0x0103);
        assert_eq!(cpu.registers.sp, 0xFFFE);

        // Vérifie qu'on est réellement revenu au bon endroit :
        // 0x0103 contient NOP
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn executes_cb_rlc_register_and_memory() {
        let mut rom = make_test_rom();

        // CB 00 → RLC B
        rom[0x0100] = 0xCB;
        rom[0x0101] = 0x00;

        // CB 06 → RLC [HL]
        rom[0x0102] = 0xCB;
        rom[0x0103] = 0x06;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.b = 0x81;
        cpu.registers.set_hl(0xC123);

        bus.write8(0xC123, 0x00);

        // RLC B
        // 1000_0001 → 0000_0011
        assert_eq!(cpu.step(&mut bus), 8);

        assert_eq!(cpu.registers.b, 0x03);
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        assert_eq!(cpu.registers.pc, 0x0102);

        // RLC [HL]
        // 0000_0000 → 0000_0000
        // Z should be 1
        assert_eq!(cpu.step(&mut bus), 16);

        assert_eq!(bus.read8(0xC123), 0x00);
        assert!(!cpu.registers.carry_flag());
        assert!(cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        assert_eq!(cpu.registers.pc, 0x0104);
    }

    #[test]
    fn executes_cb_shift_and_swap_operations() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xCB;
        rom[0x0101] = 0x20; // SLA B

        rom[0x0102] = 0xCB;
        rom[0x0103] = 0x29; // SRA C

        rom[0x0104] = 0xCB;
        rom[0x0105] = 0x32; // SWAP D

        rom[0x0106] = 0xCB;
        rom[0x0107] = 0x3B; // SRL E

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.b = 0x81;
        cpu.registers.c = 0x83;
        cpu.registers.d = 0xA3;
        cpu.registers.e = 0x83;

        // SLA B
        // 1000_0001 -> 0000_0010
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.b, 0x02);
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        // SRA C
        // 1000_0011 -> 1100_0001
        // The most significant bit is preserved
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.c, 0xC1);
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        // SWAP D
        // 1010_0011 -> 0011_1010
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.d, 0x3A);
        assert!(!cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        // SRL E
        // 1000_0011 -> 0100_0001
        // Unlike SRA, the most significant bit becomes 0
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.e, 0x41);
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        // Four CB-prefixed instructions, 2 bytes each
        assert_eq!(cpu.registers.pc, 0x0108);
    }

    #[test]
    fn executes_memory_load_instructions() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0x02; // LD (BC),A
        rom[0x0101] = 0x0A; // LD A,(BC)

        rom[0x0102] = 0x22; // LD (HL+),A
        rom[0x0103] = 0x3A; // LD A,(HL-)

        rom[0x0104] = 0x36; // LD (HL),d8
        rom[0x0105] = 0x77;

        rom[0x0106] = 0xEA; // LD (a16),A
        rom[0x0107] = 0x00;
        rom[0x0108] = 0xC2;

        rom[0x0109] = 0xFA; // LD A,(a16)
        rom[0x010A] = 0x00;
        rom[0x010B] = 0xC2;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.a = 0x42;
        cpu.registers.set_bc(0xC100);
        cpu.registers.set_hl(0xC200);

        // LD (BC),A
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(bus.read8(0xC100), 0x42);

        // Change A to ensure LD A,(BC) actually reloads it
        cpu.registers.a = 0x00;

        // LD A,(BC)
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x42);

        // LD (HL+),A
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(bus.read8(0xC200), 0x42);
        assert_eq!(cpu.registers.hl(), 0xC201);

        // Prepare memory for LD A,(HL-)
        bus.write8(0xC201, 0x99);

        // LD A,(HL-)
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x99);
        assert_eq!(cpu.registers.hl(), 0xC200);

        // LD (HL),d8
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(bus.read8(0xC200), 0x77);

        cpu.registers.a = 0x55;

        // LD (0xC200),A
        assert_eq!(cpu.step(&mut bus), 16);
        assert_eq!(bus.read8(0xC200), 0x55);

        cpu.registers.a = 0x00;

        // LD A,(0xC200)
        assert_eq!(cpu.step(&mut bus), 16);
        assert_eq!(cpu.registers.a, 0x55);

        assert_eq!(cpu.registers.pc, 0x010C);
    }

    #[test]
    fn executes_ldh_instructions() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xE0; // LDH (a8),A
        rom[0x0101] = 0x06; // -> 0xFF06

        rom[0x0102] = 0xF0; // LDH A,(a8)
        rom[0x0103] = 0x06; // -> 0xFF06

        rom[0x0104] = 0xE2; // LD (C),A
        rom[0x0105] = 0xF2; // LD A,(C)

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.a = 0x42;
        cpu.registers.c = 0x06;

        // LDH (0xFF00 + 0x06),A
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(bus.read8(0xFF06), 0x42);

        cpu.registers.a = 0x00;

        // LDH A,(0xFF00 + 0x06)
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.a, 0x42);

        cpu.registers.a = 0x77;

        // LD (0xFF00 + C),A
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(bus.read8(0xFF06), 0x77);

        cpu.registers.a = 0x00;

        // LD A,(0xFF00 + C)
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x77);

        assert_eq!(cpu.registers.pc, 0x0106);
    }

    #[test]
    fn executes_sp_and_hl_offset_instructions() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xE8; // ADD SP,r8
        rom[0x0101] = 0x08;

        rom[0x0102] = 0xF8; // LD HL,SP+r8
        rom[0x0103] = 0xF8; // -8

        rom[0x0104] = 0xF9; // LD SP,HL

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.sp = 0xFFF8;

        // ADD SP,+8
        // 0xFFF8 + 0x08 = 0x0000
        assert_eq!(cpu.step(&mut bus), 16);
        assert_eq!(cpu.registers.sp, 0x0000);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());
        assert!(cpu.registers.carry_flag());

        // LD HL,SP-8
        // SP stays unchanged, HL receives 0xFFF8
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.sp, 0x0000);
        assert_eq!(cpu.registers.hl(), 0xFFF8);

        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // LD SP,HL
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.sp, 0xFFF8);

        assert_eq!(cpu.registers.pc, 0x0105);
    }

    #[test]
    fn executes_daa_cpl_scf_and_ccf() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0xC6; // ADD A,d8
        rom[0x0101] = 0x27;

        rom[0x0102] = 0x27; // DAA

        rom[0x0103] = 0xD6; // SUB d8
        rom[0x0104] = 0x27;

        rom[0x0105] = 0x27; // DAA

        rom[0x0106] = 0x2F; // CPL
        rom[0x0107] = 0x37; // SCF
        rom[0x0108] = 0x3F; // CCF

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.a = 0x15;

        // 0x15 + 0x27 = 0x3C in binary
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x3C);

        // DAA converts the binary result into BCD:
        // 15 + 27 = 42 -> 0x42
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0x42);
        assert!(!cpu.registers.zero_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // 0x42 - 0x27 = 0x1B in binary
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x1B);
        assert!(cpu.registers.subtract_flag());

        // DAA converts the subtraction result back to BCD:
        // 42 - 27 = 15 -> 0x15
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0x15);
        assert!(!cpu.registers.zero_flag());
        assert!(cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());
        assert!(!cpu.registers.carry_flag());

        // CPL flips every bit in A
        // 0x15 = 0001_0101
        //      -> 1110_1010 = 0xEA
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.a, 0xEA);
        assert!(cpu.registers.subtract_flag());
        assert!(cpu.registers.half_carry_flag());

        // SCF sets carry and clears N/H
        assert_eq!(cpu.step(&mut bus), 4);
        assert!(cpu.registers.carry_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        // CCF toggles carry and clears N/H
        assert_eq!(cpu.step(&mut bus), 4);
        assert!(!cpu.registers.carry_flag());
        assert!(!cpu.registers.subtract_flag());
        assert!(!cpu.registers.half_carry_flag());

        assert_eq!(cpu.registers.pc, 0x0109);
    }

    #[test]
    fn executes_inc_and_dec_16_bit_registers() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0x13; // INC DE
        rom[0x0101] = 0x23; // INC HL
        rom[0x0102] = 0x1B; // DEC DE
        rom[0x0103] = 0x2B; // DEC HL

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.registers.set_de(0x1234);
        cpu.registers.set_hl(0xABCD);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.de(), 0x1235);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.hl(), 0xABCE);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.de(), 0x1234);

        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.hl(), 0xABCD);
    }

    #[test]
    fn executes_conditional_jp_and_jp_hl() {
        let mut rom = make_test_rom();

        // JP NZ,0x0200
        rom[0x0100] = 0xC2;
        rom[0x0101] = 0x00;
        rom[0x0102] = 0x02;

        // JP Z,0x0300
        rom[0x0200] = 0xCA;
        rom[0x0201] = 0x00;
        rom[0x0202] = 0x03;

        // JP HL
        rom[0x0203] = 0xE9;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        // NZ is true, so the first jump is taken
        cpu.registers.set_zero_flag(false);

        assert_eq!(cpu.step(&mut bus), 16);
        assert_eq!(cpu.registers.pc, 0x0200);

        // Z is false, so this jump is not taken.
        // The two-byte address operand must still be consumed.
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.registers.pc, 0x0203);

        // JP HL jumps directly to the value stored in HL
        cpu.registers.set_hl(0x3456);

        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.registers.pc, 0x3456);
    }

    #[test]
    fn cpu_cycles_advance_hardware_clock() {
        let mut rom = make_test_rom();

        for address in 0x0100..0x0140 {
            rom[address] = 0x00; // NOP
        }

        let cartridge = Cartridge::new(rom).unwrap();
        let mut gb = GameBoy::new(cartridge);

        gb.get_mut_bus().write8(0xFF04, 0);
        assert_eq!(gb.get_bus().read8(0xFF04), 0x00);

        // 64 NOPs × 4 T-cycles = 256 T-cycles
        for _ in 0..64 {
            assert_eq!(gb.step(), 4);
        }

        assert_eq!(gb.get_bus().read8(0xFF04), 0x01);
    }

    #[test]
    fn triggers_halt_bug_when_interrupt_is_pending_with_ime_disabled() {
        let mut rom = make_test_rom();

        rom[0x0100] = 0x76; // HALT
        rom[0x0101] = 0x3E; // LD A,d8
        rom[0x0102] = 0x42;

        let cartridge = Cartridge::new(rom).unwrap();
        let mut bus = Bus::new(cartridge);
        let mut cpu = Cpu::new_dmg();

        cpu.ime = false;

        bus.enable_interrupt(Interrupt::Timer);
        bus.request_interrupt(Interrupt::Timer);

        // HALT triggers the HALT bug instead of actually halting.
        assert_eq!(cpu.step(&mut bus), 4);
        assert!(!cpu.halted);
        assert_eq!(cpu.registers.pc, 0x0101);

        // Because of the HALT bug, the opcode fetch does not increment PC.
        //
        // LD A,d8 reads:
        // opcode    = 0x3E at 0x0101
        // immediate = 0x3E at 0x0101 again
        //
        // So A becomes 0x3E instead of 0x42.
        assert_eq!(cpu.step(&mut bus), 8);
        assert_eq!(cpu.registers.a, 0x3E);
        assert_eq!(cpu.registers.pc, 0x0102);
    }

    fn run_blargg_test(filename: &str) {
        let fixtures = std::env::var_os("GBTERM_BLARGG_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "../../rom/tests/blargg".into());
        let path = fixtures.join(filename);
        let rom = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("Blargg test ROM {}: {error}", path.display()));

        let cartridge = Cartridge::new(rom).unwrap();
        let mut gb = GameBoy::new(cartridge);

        for _ in 0..10_000_000 {
            gb.step();

            let output = gb.serial_output();

            if output.contains("Passed") {
                return;
            }

            if output.contains("Failed") {
                panic!("Blargg test failed: {filename}\n\nSerial output:\n{output}");
            }
        }

        panic!(
            "Blargg test timed out: {filename}\n\nSerial output:\n{}",
            gb.serial_output()
        );
    }

    #[test]
    fn passes_blargg_01_special() {
        run_blargg_test("01-special.gb");
    }

    #[test]
    fn passes_blargg_02_interrupts() {
        run_blargg_test("02-interrupts.gb");
    }

    #[test]
    fn passes_blargg_03_op_sp_hl() {
        run_blargg_test("03-op sp,hl.gb");
    }

    #[test]
    fn passes_blargg_04_op_r_imm() {
        run_blargg_test("04-op r,imm.gb");
    }

    #[test]
    fn passes_blargg_05_op_rp() {
        run_blargg_test("05-op rp.gb");
    }

    #[test]
    fn passes_blargg_06_ld_r_r() {
        run_blargg_test("06-ld r,r.gb");
    }

    #[test]
    fn passes_blargg_07_jr_jp_call_ret_rst() {
        run_blargg_test("07-jr,jp,call,ret,rst.gb");
    }

    #[test]
    fn passes_blargg_08_misc_instrs() {
        run_blargg_test("08-misc instrs.gb");
    }

    #[test]
    fn passes_blargg_09_op_r_r() {
        run_blargg_test("09-op r,r.gb");
    }

    #[test]
    fn passes_blargg_10_bit_ops() {
        run_blargg_test("10-bit ops.gb");
    }

    #[test]
    fn passes_blargg_11_op_a_hl() {
        run_blargg_test("11-op a,(hl).gb");
    }

    #[test]
    fn passes_blargg_instr_timing() {
        run_blargg_test("instr_timing.gb");
    }

    #[test]
    fn passes_blargg_mem_timing_read() {
        run_blargg_test("01-read_timing.gb");
    }

    #[test]
    fn passes_blargg_mem_timing_write() {
        run_blargg_test("02-write_timing.gb");
    }

    #[test]
    fn passes_blargg_mem_timing_modify() {
        run_blargg_test("03-modify_timing.gb");
    }

    #[test]
    fn cpu_can_execute_from_hram_during_dma() {
        let mut bus = make_test_bus();
        let mut cpu = Cpu::new();

        // Program in HRAM:
        // LD A, $42
        // NOP
        bus.write8(0xFF80, 0x3E);
        bus.write8(0xFF81, 0x42);
        bus.write8(0xFF82, 0x00);

        cpu.registers.pc = 0xFF80;

        // Prepare some DMA source data.
        bus.write8(0xC000, 0x99);

        // Start OAM DMA from C000.
        bus.write8(0xFF46, 0xC0);

        assert!(!bus.dma_active());

        // LD A,$42 = 8 T-cycles.
        cpu.step(&mut bus);

        assert_eq!(cpu.registers.a, 0x42);
        assert_eq!(cpu.registers.pc, 0xFF82);

        // DMA must also have progressed while the CPU was executing.
        assert_eq!(bus.read8(0xFE00), 0x99);

        // CPU can continue fetching from HRAM.
        cpu.step(&mut bus);

        assert_eq!(cpu.registers.pc, 0xFF83);
        assert!(bus.dma_active());
    }
}
