//! Keep the device callback independent of emulation and terminal I/O.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use cpal::{
    FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};

const DMG_CLOCK_HZ: u32 = gb_core::gameboy::DMG_CLOCK_HZ;

pub struct Output {
    _stream: cpal::Stream,
    producer: Producer<[f32; 2]>,
    errors: mpsc::Receiver<cpal::StreamError>,
    callback_ran: Arc<AtomicBool>,
    last_callback: Instant,
    timeout: Duration,
    pub rate: u32,
}

impl Output {
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no default audio output")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let rate = config.sample_rate.0;
        if rate == 0 || rate > DMG_CLOCK_HZ || config.channels == 0 {
            return Err("invalid default audio format".into());
        }
        let period = (rate / 100).max(1);
        let format = supported.sample_format();
        if let SupportedBufferSize::Range { min, max } = *supported.buffer_size() {
            let period = period.clamp(min, max);
            let low_latency = StreamConfig {
                buffer_size: cpal::BufferSize::Fixed(period),
                ..config.clone()
            };
            // Some drivers accept only discrete sizes within their advertised range.
            if let Ok(output) = Self::start(&device, &low_latency, format, period) {
                return Ok(output);
            }
        }
        Self::start(&device, &config, format, (rate / 32).max(1))
    }

    fn start(
        device: &cpal::Device,
        config: &StreamConfig,
        format: SampleFormat,
        period: u32,
    ) -> Result<Self, String> {
        let rate = config.sample_rate.0;
        let capacity = (period as usize * 3).max(rate as usize / 32).max(1);
        let (mut producer, consumer) = RingBuffer::new(capacity);
        for _ in 0..capacity {
            producer.push([0.0; 2]).unwrap();
        }
        let (events, errors) = mpsc::sync_channel(1);
        let callback_ran = Arc::new(AtomicBool::new(false));
        let signal = callback_ran.clone();
        macro_rules! stream {
            ($sample:ty) => {
                build::<$sample>(device, config, consumer, signal, events)
            };
        }
        let stream = match format {
            SampleFormat::F32 => stream!(f32),
            SampleFormat::F64 => stream!(f64),
            SampleFormat::I8 => stream!(i8),
            SampleFormat::I16 => stream!(i16),
            SampleFormat::I32 => stream!(i32),
            SampleFormat::I64 => stream!(i64),
            SampleFormat::U8 => stream!(u8),
            SampleFormat::U16 => stream!(u16),
            SampleFormat::U32 => stream!(u32),
            SampleFormat::U64 => stream!(u64),
            format => return Err(format!("unsupported device sample format {format}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            producer,
            errors,
            callback_ran,
            rate,
            last_callback: Instant::now(),
            timeout: Duration::from_secs_f64((4.0 * capacity as f64 / f64::from(rate)).max(1.0)),
        })
    }

    /// Free frames are the emulation budget. The output device sets game speed.
    pub fn free_frames(&mut self) -> Result<usize, String> {
        if let Ok(error) = self.errors.try_recv() {
            return Err(error.to_string());
        }
        if self.callback_ran.swap(false, Ordering::Relaxed) {
            self.last_callback = Instant::now();
        } else if self.last_callback.elapsed() > self.timeout {
            return Err("audio device stopped responding".into());
        }
        Ok(self.producer.slots())
    }

    pub fn enqueue(&mut self, frames: &[[f32; 2]]) {
        for &frame in frames {
            let _ = self.producer.push(frame);
        }
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut consumer: Consumer<[f32; 2]>,
    signal: Arc<AtomicBool>,
    errors: mpsc::SyncSender<cpal::StreamError>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let channels = usize::from(config.channels);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            signal.store(true, Ordering::Relaxed);
            fill_output(data, channels, &mut consumer);
        },
        move |e| {
            let _ = errors.try_send(e);
        },
        None,
    )
}

fn fill_output<T: SizedSample + FromSample<f32>>(
    data: &mut [T],
    channels: usize,
    consumer: &mut Consumer<[f32; 2]>,
) {
    for frame in data.chunks_exact_mut(channels) {
        let [left, right] = consumer.pop().unwrap_or([0.0; 2]);
        if channels == 1 {
            frame[0] = T::from_sample(((left + right) * 0.5).clamp(-1.0, 1.0));
        } else {
            frame[0] = T::from_sample(left.clamp(-1.0, 1.0));
            frame[1] = T::from_sample(right.clamp(-1.0, 1.0));
            frame[2..].fill(T::EQUILIBRIUM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_preserves_stereo_and_fills_an_underrun_with_silence() {
        let (mut producer, mut consumer) = RingBuffer::new(2);
        producer.push([0.5, -0.5]).unwrap();
        let mut data = [1.0_f32; 8];
        fill_output(&mut data, 4, &mut consumer);
        assert_eq!(data, [0.5, -0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn mono_device_receives_both_sides_at_its_sample_format() {
        let (mut producer, mut consumer) = RingBuffer::new(2);
        producer.push([0.0, 1.0]).unwrap();
        producer.push([-1.0, 0.0]).unwrap();
        let mut data = [0_i16; 2];
        fill_output(&mut data, 1, &mut consumer);
        assert_eq!(data, [16384, -16384]);
    }
}
