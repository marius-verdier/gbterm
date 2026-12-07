pub struct Serial {
    data: u8,
    control: u8,
    clock_phase: u16,
    bits_sent: u8,
    outgoing: u8,
    output: String,
}

impl Serial {
    pub fn new() -> Self {
        Self::with_clock_phase(0)
    }

    pub(crate) fn with_clock_phase(clock_phase: u16) -> Self {
        Self {
            data: 0,
            control: 0,
            clock_phase,
            bits_sent: 0,
            outgoing: 0,
            output: String::new(),
        }
    }

    pub fn read_data(&self) -> u8 {
        self.data
    }

    pub fn write_data(&mut self, value: u8) {
        self.data = value;
    }

    pub fn read_control(&self) -> u8 {
        self.control | 0x7E
    }

    /// Writes SC and reports immediate completion. Transfers complete through `tick`.
    pub fn write_control(&mut self, value: u8) -> bool {
        if (self.control ^ value) & 0x80 != 0 {
            self.bits_sent = 0;
            self.outgoing = 0;
        }
        self.control = value & 0x81;
        false
    }

    /// Advances one T-cycle and reports whether a transfer completed.
    pub fn tick(&mut self) -> bool {
        // The DMG internal serial clock runs independently of writes to DIV or SC.
        self.clock_phase = (self.clock_phase + 1) & 0x1FF;
        if self.clock_phase != 0 || self.control != 0x81 {
            return false;
        }

        self.outgoing = (self.outgoing << 1) | (self.data >> 7);
        self.data = (self.data << 1) | 1;
        self.bits_sent += 1;
        if self.bits_sent == 8 {
            self.output.push(self.outgoing as char);
            self.control &= !0x80;
            return true;
        }

        false
    }

    pub fn output(&self) -> &str {
        &self.output
    }
}
