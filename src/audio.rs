//! Audio output. One output stream for the whole app; the capture monitor and the editor playback
//! both push interleaved 16-bit stereo samples into its buffer.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Interleaved little-endian 16-bit samples from raw bytes (what ffmpeg's `-f s16le` produces).
pub fn s16le_samples(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

/// State shared with the audio callback and with the threads that feed it.
pub struct Shared {
    buf: Mutex<VecDeque<i16>>,
    played_frames: AtomicU64,
    volume_bits: AtomicU32,
}

impl Shared {
    fn new() -> Self {
        Shared {
            buf: Mutex::new(VecDeque::new()),
            played_frames: AtomicU64::new(0),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
        }
    }

    /// Queue interleaved stereo samples. If more than `max_frames` are waiting, the oldest are
    /// dropped, so a live monitor never falls behind.
    pub fn push(&self, samples: &[i16], max_frames: usize) {
        let mut b = self.buf.lock().unwrap();
        b.extend(samples.iter().copied());
        let max = max_frames * 2;
        if b.len() > max {
            let extra = (b.len() - max) & !1;
            b.drain(..extra);
        }
    }

    pub fn clear(&self) {
        self.buf.lock().unwrap().clear();
    }

    pub fn buffered_frames(&self) -> usize {
        self.buf.lock().unwrap().len() / 2
    }

    /// Frames actually played so far: the clock the editor playback is timed by.
    pub fn played_frames(&self) -> u64 {
        self.played_frames.load(Ordering::Relaxed)
    }

    /// Test helper: behave like the sound card and play `frames` frames.
    #[cfg(test)]
    pub fn simulate_play(&self, frames: usize) {
        let mut b = self.buf.lock().unwrap();
        let n = frames.min(b.len() / 2);
        b.drain(..n * 2);
        self.played_frames.fetch_add(n as u64, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn new_for_test() -> Arc<Self> {
        Arc::new(Self::new())
    }

    pub fn set_volume(&self, v: f32) {
        self.volume_bits.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
}

pub struct AudioOut {
    // Held to keep the stream alive.
    _stream: cpal::Stream,
    pub shared: Arc<Shared>,
    /// Sample rate of the device; ffmpeg is asked to produce audio at this rate.
    pub rate: u32,
}

impl AudioOut {
    pub fn new() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("no audio output device")?;
        let cfg = device.default_output_config().map_err(|e| e.to_string())?;
        let rate = cfg.sample_rate().0;
        let channels = cfg.channels() as usize;
        let shared = Arc::new(Shared::new());
        let config = cfg.config();
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, &config, channels, shared.clone()),
            SampleFormat::I16 => build::<i16>(&device, &config, channels, shared.clone()),
            SampleFormat::U16 => build::<u16>(&device, &config, channels, shared.clone()),
            SampleFormat::I32 => build::<i32>(&device, &config, channels, shared.clone()),
            other => Err(format!("unsupported sample format {other:?}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(AudioOut { _stream: stream, shared, rate })
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, String> {
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let vol = shared.volume();
                let mut buf = shared.buf.lock().unwrap();
                let mut played = 0u64;
                for frame in data.chunks_mut(channels) {
                    let (l, r) = if buf.len() >= 2 {
                        played += 1;
                        (buf.pop_front().unwrap(), buf.pop_front().unwrap())
                    } else {
                        (0, 0)
                    };
                    for (i, out) in frame.iter_mut().enumerate() {
                        let s = match i {
                            0 => l as f32 / 32768.0 * vol,
                            1 => r as f32 / 32768.0 * vol,
                            _ => 0.0,
                        };
                        *out = T::from_sample(s);
                    }
                }
                drop(buf);
                shared.played_frames.fetch_add(played, Ordering::Relaxed);
            },
            |e| eprintln!("audio error: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_drops_the_oldest_samples() {
        let s = Shared::new();
        s.push(&[1, 1, 2, 2, 3, 3, 4, 4], 3);
        assert_eq!(s.buffered_frames(), 3);
        assert_eq!(s.buf.lock().unwrap().front().copied(), Some(2)); // the first frame was dropped
        s.clear();
        assert_eq!(s.buffered_frames(), 0);
    }

    #[test]
    fn decodes_little_endian_samples() {
        assert_eq!(s16le_samples(&[0x01, 0x00, 0xff, 0xff, 0x00, 0x80, 0x7f]), [1, -1, i16::MIN]);
        // a stray byte is ignored
    }

    #[test]
    fn volume_is_clamped() {
        let s = Shared::new();
        s.set_volume(3.0);
        assert_eq!(s.volume(), 1.0);
        s.set_volume(-1.0);
        assert_eq!(s.volume(), 0.0);
    }
}
