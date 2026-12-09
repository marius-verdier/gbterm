/// Integrate the stereo mixer between host samples. The integer phase
/// accumulator preserves pitch when the sample rate doesn't divide the DMG clock.
#[derive(Default)]
pub(crate) struct Sampler {
    rate: u32,
    phase: u32,
    sum: [i32; 2],
    ticks: u32,
    capacitor: [f32; 2],
    high_pass: f32,
    pub samples: Vec<[f32; 2]>,
}

pub const CLOCK_HZ: u32 = 4_194_304;

impl Sampler {
    pub(crate) fn new(rate: u32) -> Self {
        assert!(rate <= CLOCK_HZ, "sample rate exceeds the DMG clock");
        Self {
            rate,
            high_pass: if rate == 0 {
                0.0
            } else {
                0.999958_f64.powf(f64::from(CLOCK_HZ) / f64::from(rate)) as f32
            },
            ..Self::default()
        }
    }

    pub(crate) fn tick(&mut self, apu: &super::Apu) {
        if self.rate == 0 {
            return;
        }
        let input = apu.mix();
        self.sum[0] += i32::from(input[0]);
        self.sum[1] += i32::from(input[1]);
        self.ticks += 1;
        self.phase += self.rate;
        if self.phase >= CLOCK_HZ {
            self.phase -= CLOCK_HZ;
            let mut frame = [0.0; 2];
            for (i, out) in frame.iter_mut().enumerate() {
                // Four signed DACs (15 units each) and up to 8x master gain.
                let level = self.sum[i] as f32 / (480.0 * self.ticks as f32);
                *out = level - self.capacitor[i];
                self.capacitor[i] = level - *out * self.high_pass;
            }
            self.samples.push(frame);
            self.sum = [0; 2];
            self.ticks = 0;
        }
    }
}
