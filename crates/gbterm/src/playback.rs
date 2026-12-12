use std::sync::Arc;
use std::time::{Duration, Instant};

use gb_core::gameboy::GameBoy;

const DMG_CLOCK_HZ: u128 = gb_core::gameboy::DMG_CLOCK_HZ as u128;
const NANOS_PER_SECOND: u128 = 1_000_000_000;
const FRAME_CYCLES: u128 = 70_224;
const INPUT_POLL_CYCLES: u128 = DMG_CLOCK_HZ / 250;

pub struct Playback {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    audio: Option<crate::audio::Output>,
    warning: Option<Arc<str>>,
    clock: Instant,
    cycles: u128,
    discarded_cycles: u128,
}

pub struct Update {
    pub frame_ready: bool,
    pub warning_changed: bool,
    pub wait: Duration,
}

impl Playback {
    pub fn new(game: &mut GameBoy, mute: bool) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let (audio, warning) = if mute {
            (None, None)
        } else {
            match crate::audio::Output::open() {
                Ok(output) => {
                    game.set_audio_sample_rate(output.rate);
                    (Some(output), None)
                }
                Err(error) => (None, Some(Arc::from(format!("Sound unavailable: {error}")))),
            }
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let warning = (!mute).then(|| Arc::from("Sound unavailable on this platform"));
        Self {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            audio,
            warning,
            clock: Instant::now(),
            cycles: 0,
            discarded_cycles: 0,
        }
    }

    pub fn warning(&self) -> Option<&Arc<str>> {
        self.warning.as_ref()
    }

    pub fn pause(&self) {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(output) = &self.audio {
            output.discard_queued();
        }
    }

    pub fn resume(&mut self) {
        // Time spent paused must never become an emulation budget.
        self.clock = Instant::now();
        self.cycles = 0;
        self.discarded_cycles = 0;
    }

    pub fn advance(&mut self, game: &mut GameBoy) -> Update {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let (budget, warning_changed) = self.audio_budget(game);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let (budget, warning_changed) = (None, false);
        let target = if let Some(budget) = budget {
            self.cycles + budget
        } else {
            let elapsed = self.clock.elapsed().as_nanos() * DMG_CLOCK_HZ / NANOS_PER_SECOND
                - self.discarded_cycles;
            let target = elapsed.min(self.cycles + FRAME_CYCLES);
            self.discarded_cycles += elapsed - target;
            target
        };
        let mut frame_ready = false;
        while self.cycles < target {
            self.cycles += u128::from(game.step());
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(output) = &mut self.audio {
                output.enqueue(game.audio_samples());
            }
            frame_ready |= game.take_frame_ready();
        }

        let wait = if budget.is_some() {
            Duration::from_millis(2)
        } else {
            let next = (self.cycles + self.discarded_cycles + INPUT_POLL_CYCLES) * NANOS_PER_SECOND
                / DMG_CLOCK_HZ;
            Duration::from_nanos(next.saturating_sub(self.clock.elapsed().as_nanos()) as u64)
        };
        Update {
            frame_ready,
            warning_changed,
            wait,
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn audio_budget(&mut self, game: &mut GameBoy) -> (Option<u128>, bool) {
        let Some(output) = self.audio.as_mut() else {
            return (None, false);
        };
        match output.free_frames() {
            Ok(free) => {
                // Leave room for the last instruction to run over the budget.
                let ticks = free as u128 * DMG_CLOCK_HZ / u128::from(output.rate);
                (Some(ticks.saturating_sub(24).min(FRAME_CYCLES)), false)
            }
            Err(error) => {
                self.audio = None;
                game.set_audio_sample_rate(0);
                self.warning = Some(Arc::from(format!("Sound unavailable: {error}")));
                self.resume();
                (None, true)
            }
        }
    }
}
