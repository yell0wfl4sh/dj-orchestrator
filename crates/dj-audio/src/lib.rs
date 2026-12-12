pub mod analysis;
pub mod deck_player;
pub mod dsp;
pub mod io;
pub mod mixer;
pub mod slicer;
pub mod stems;

use std::fmt;

/// Standard internal processing sample rate (44.1 kHz stereo).
pub const ENGINE_SAMPLE_RATE: u32 = 44_100;

/// Stereo floating-point audio buffer (`[-1.0, 1.0]` nominal range).
#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl AudioBuffer {
    pub fn new(sample_rate: u32, frames: Vec<[f32; 2]>) -> Self {
        Self {
            sample_rate,
            frames,
        }
    }

    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.frames.len() as f64 / f64::from(self.sample_rate)
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Resamples the buffer to `target_rate` using cubic Hermite interpolation.
    pub fn resample_to(&self, target_rate: u32) -> Self {
        if self.sample_rate == target_rate || self.frames.is_empty() || self.sample_rate == 0 {
            return self.clone();
        }

        let ratio = f64::from(self.sample_rate) / f64::from(target_rate);
        let out_len = ((self.frames.len() as f64) / ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_len);

        for i in 0..out_len {
            let pos = (i as f64) * ratio;
            out.push(sample_cubic(&self.frames, pos));
        }

        Self {
            sample_rate: target_rate,
            frames: out,
        }
    }
}

/// Cubic Hermite (Catmull-Rom) stereo interpolation at fractional sample index `pos`.
#[inline]
pub fn sample_cubic(frames: &[[f32; 2]], pos: f64) -> [f32; 2] {
    if frames.is_empty() || pos < 0.0 {
        return [0.0, 0.0];
    }
    let idx = pos.floor() as usize;
    if idx >= frames.len() {
        return [0.0, 0.0];
    }
    let t = (pos - idx as f64) as f32;

    let p0 = frames[idx.saturating_sub(1)];
    let p1 = frames[idx];
    let p2 = frames[(idx + 1).min(frames.len() - 1)];
    let p3 = frames[(idx + 2).min(frames.len() - 1)];

    [
        catmull_rom(p0[0], p1[0], p2[0], p3[0], t),
        catmull_rom(p0[1], p1[1], p2[1], p3[1], t),
    ]
}

#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

#[derive(Debug)]
pub enum AudioError {
    Io(String),
    Decode(String),
    Playback(String),
    InvalidAudio(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "audio I/O error: {msg}"),
            Self::Decode(msg) => write!(f, "audio decode error: {msg}"),
            Self::Playback(msg) => write!(f, "audio playback error: {msg}"),
            Self::InvalidAudio(msg) => write!(f, "invalid audio: {msg}"),
        }
    }
}

impl std::error::Error for AudioError {}

pub type AudioResult<T> = std::result::Result<T, AudioError>;
