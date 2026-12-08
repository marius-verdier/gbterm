//! Timing events from the most recently visited instance of a selected scanline.

#[derive(Clone, Copy, Debug)]
pub enum ScanlineEvent {
    StatRequest,
    StatVector,
    BackgroundEnable(bool),
    Pixel { x: u8, shade: u8 },
}

#[derive(Clone, Copy, Debug)]
pub struct ScanlineSample {
    pub dot: u16,
    pub event: ScanlineEvent,
}

pub(super) struct ScanlineTrace {
    ly: u8,
    samples: Vec<ScanlineSample>,
}

impl ScanlineTrace {
    pub(super) fn new(ly: u8) -> Self {
        Self {
            ly,
            samples: Vec::new(),
        }
    }

    pub(super) fn start_line(&mut self, ly: u8) {
        if ly == self.ly {
            self.samples.clear();
        }
    }

    pub(super) fn record(&mut self, ly: u8, dot: u16, event: ScanlineEvent) {
        if ly == self.ly {
            self.samples.push(ScanlineSample { dot, event });
        }
    }

    pub(super) fn samples(&self) -> &[ScanlineSample] {
        &self.samples
    }
}
