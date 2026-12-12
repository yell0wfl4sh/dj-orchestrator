use std::f32::consts::PI;

use crate::dsp::Biquad;
use crate::sample_cubic;

/// FL-Studio-style beat-locked loop slice captured from a deck.
///
/// Supports seamless zero-click loop playback and optional kick/percussion isolation
/// so a track's rhythmic kicks & groove keep pumping while the next track enters underneath.
#[derive(Debug, Clone)]
pub struct BeatLoopSlice {
    frames: Vec<[f32; 2]>,
    phase: f64,
    kick_filter: Biquad,
    kick_only_mix: f32,
}

impl BeatLoopSlice {
    /// Captures a `loop_beats` slice from `source` starting at `start_sample` (beat-aligned),
    /// applying a short crossfade at the seam so it loops seamlessly without clicks.
    pub fn capture(
        source: &[[f32; 2]],
        start_sample: f64,
        beat_samples: f64,
        loop_beats: f64,
        sample_rate: f32,
    ) -> Self {
        let len = (beat_samples * loop_beats).round().max(256.0) as usize;
        let mut frames = Vec::with_capacity(len);

        for i in 0..len {
            frames.push(sample_cubic(source, start_sample + i as f64));
        }

        // Crossfade the final 6 ms into the start of the loop for click-free looping.
        let fade_len = ((sample_rate * 0.006) as usize).min(len / 8).max(8);
        for i in 0..fade_len {
            let t = i as f32 / fade_len as f32;
            let fade_in = 0.5 - 0.5 * (PI * t).cos();
            let fade_out = 1.0 - fade_in;
            let tail_idx = len - fade_len + i;
            let tail = frames[tail_idx];
            let head = frames[i];
            frames[tail_idx] = [
                tail[0] * fade_out + head[0] * fade_in,
                tail[1] * fade_out + head[1] * fade_in,
            ];
        }

        Self {
            frames,
            phase: 0.0,
            kick_filter: Biquad::lowpass(sample_rate, 210.0, 0.85),
            kick_only_mix: 0.0,
        }
    }

    /// Sets how strongly to isolate the kick/sub (`0.0` = full beat loop, `1.0` = kick-only loop).
    pub fn set_kick_isolation(&mut self, amount: f32) {
        self.kick_only_mix = amount.clamp(0.0, 1.0);
    }

    /// Shortens the active loop length by half (e.g. 4-beat -> 2-beat -> 1-beat FL build roll).
    pub fn halve_length(&mut self) {
        if self.frames.len() >= 1024 {
            self.frames.truncate(self.frames.len() / 2);
            self.phase %= self.frames.len() as f64;
        }
    }

    /// Reads the next stereo frame advancing by `rate` (pitch ratio to stay locked to master BPM).
    #[inline]
    pub fn next_frame(&mut self, rate: f64) -> [f32; 2] {
        if self.frames.is_empty() {
            return [0.0, 0.0];
        }
        let raw = sample_cubic(&self.frames, self.phase);
        self.phase += rate.max(0.25);
        let len = self.frames.len() as f64;
        if self.phase >= len {
            self.phase -= len * (self.phase / len).floor();
        }

        if self.kick_only_mix <= 0.001 {
            return raw;
        }
        let kick = self.kick_filter.process(raw);
        let m = self.kick_only_mix;
        [
            raw[0] * (1.0 - m) + kick[0] * m * 1.15,
            raw[1] * (1.0 - m) + kick[1] * m * 1.15,
        ]
    }
}

/// Studio-style 909 driving techno drum & tuned Berlin sub-rumble rack locked to the beat phase.
///
/// Turns raw original Hindi/Indian songs into club-ready KI/KI techno mixes on the fly:
/// - Punchy TR-909 kick with pitch sweep & transient beater click
/// - Key-tuned rolling Berlin techno sub-rumble sidechain-ducked behind the kick
/// - Crisp offbeat 909 open hi-hat + layered 2&4 techno clap + 16th-note trance shaker
/// - Pre-drop tension mode (`kick_muted`) that pulls the kick for 1 bar before a Drop!
#[derive(Debug, Clone)]
pub struct TechnoDrumBed {
    sample_rate: f32,
    rng_state: u32,
    hat_hp: Biquad,
    shaker_hp: Biquad,
    clap_hp: Biquad,
    clap_lp: Biquad,
    rumble_lp: Biquad,
    rumble_phase: f32,
    rumble_root_hz: f32,
    rumble_amount: f32,
    kick_muted: bool,
    level: f32,
    target_level: f32,
    smooth: f32,
}

impl TechnoDrumBed {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            rng_state: 0x1234_5678,
            hat_hp: Biquad::highpass(sample_rate, 6_200.0, 0.9),
            shaker_hp: Biquad::highpass(sample_rate, 8_500.0, 1.1),
            clap_hp: Biquad::highpass(sample_rate, 1_100.0, 0.8),
            clap_lp: Biquad::lowpass(sample_rate, 5_200.0, 0.8),
            rumble_lp: Biquad::lowpass(sample_rate, 130.0, 0.9),
            rumble_phase: 0.0,
            rumble_root_hz: 55.0,
            rumble_amount: 0.42,
            kick_muted: false,
            level: 0.0,
            target_level: 0.0,
            smooth: 1.0 - (-1.0 / (0.025 * sample_rate)).exp(),
        }
    }

    pub fn set_level(&mut self, level: f32) {
        self.target_level = level.clamp(0.0, 1.0);
    }

    /// Configures tuned Berlin sub-rumble (key-locked to active track's Camelot root)
    /// and pre-drop kick tension mute.
    pub fn configure_groove(&mut self, root_hz: f32, rumble_amount: f32, kick_muted: bool) {
        // Fold root frequency cleanly into the heavy club sub-rumble octave (44..=78 Hz).
        let mut r = root_hz.clamp(40.0, 300.0);
        while r > 78.0 {
            r *= 0.5;
        }
        while r < 44.0 {
            r *= 2.0;
        }
        self.rumble_root_hz = r;
        self.rumble_amount = rumble_amount.clamp(0.0, 0.85);
        self.kick_muted = kick_muted;
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    #[inline]
    fn white_noise(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
    }

    /// Generates one stereo sample synchronized to `beat_phase` (`0.0..1.0`) and `beat_in_bar` (`0..=3`).
    #[inline]
    pub fn next_frame(&mut self, beat_phase: f64, beat_in_bar: u8, bpm: f32) -> [f32; 2] {
        self.level += (self.target_level - self.level) * self.smooth;
        if self.level < 0.0005 {
            return [0.0, 0.0];
        }

        let beat_secs = 60.0 / bpm.clamp(70.0, 190.0);
        let t = (beat_phase as f32) * beat_secs;

        // 1) Punchy TR-909 Techno Kick (pitch sweep 168 Hz -> 47 Hz + crisp beater click)
        let kick = if !self.kick_muted && t < 0.25 {
            let pitch_env = (-t * 44.0).exp();
            let amp_env = (-t * 12.8).exp();
            let phase = 2.0 * PI * (47.0 * t + (121.0 / 44.0) * (1.0 - pitch_env));
            let click = (-t * 340.0).exp() * 0.36;
            let raw = (phase.sin() * amp_env + click) * 1.32;
            raw.tanh() * 0.68
        } else {
            0.0
        };

        // 2) Tuned Berlin Techno Sub-Rumble (rolls on offbeats & 16ths, ducked behind the kick!)
        self.rumble_phase = (self.rumble_phase + self.rumble_root_hz / self.sample_rate).fract();
        let rumble = if !self.kick_muted && self.rumble_amount > 0.01 {
            let bp = beat_phase as f32;
            // Duck cleanly during kick transient (0.0..0.24), swell warmly through offbeat (0.35..0.92)
            let duck = (1.0 - (-bp * 8.5).exp()).clamp(0.0, 1.0);
            let tail_fade = (1.0 - ((bp - 0.88).max(0.0) / 0.12)).clamp(0.0, 1.0);
            let groove_mod = 0.65 + 0.35 * (2.0 * PI * bp * 2.0 - PI * 0.5).sin();
            let sub_osc = (2.0 * PI * self.rumble_phase).sin();
            let sub_harm = (4.0 * PI * self.rumble_phase).sin() * 0.25;
            let n = self.white_noise() * 0.12;
            let raw_r = (sub_osc + sub_harm + n) * duck * tail_fade * groove_mod;
            let filt = self.rumble_lp.process([raw_r, raw_r]);
            (filt[0] * 1.35).tanh() * 0.34 * self.rumble_amount
        } else {
            0.0
        };

        // 3) Crisp Offbeat Open 909 Hi-Hat (hits at beat_phase = 0.5)
        let noise = self.white_noise();
        let offbeat_t = ((beat_phase as f32 - 0.5).rem_euclid(1.0)) * beat_secs;
        let hat_env = if offbeat_t < 0.16 {
            (-offbeat_t * 23.0).exp()
        } else {
            0.0
        };
        let hat_raw = self.hat_hp.process([noise * hat_env, noise * hat_env]);

        // 4) Layered Techno Clap on Beats 2 & 4 (or rapid 16th tension roll during pre-drop kick cut!)
        let clap_trigger = self.kick_muted || beat_in_bar == 1 || beat_in_bar == 3;
        let clap = if clap_trigger {
            let ct = if self.kick_muted {
                // Rising 8th-note tension claps during pre-drop bar!
                ((beat_phase as f32 * 2.0).fract()) * (beat_secs * 0.5)
            } else {
                t
            };
            if ct < 0.14 {
                // Multi-tap 909 clap flam (0ms, 10ms, 21ms bursts)
                let burst = (-ct * 65.0).exp()
                    + (-((ct - 0.010).max(0.0)) * 75.0).exp() * 0.7
                    + (-((ct - 0.021).max(0.0)) * 32.0).exp() * 0.85;
                let cn = self.white_noise() * burst * 0.19;
                self.clap_lp
                    .process(self.clap_hp.process([cn * 0.92, cn * 1.08]))
            } else {
                [0.0, 0.0]
            }
        } else {
            [0.0, 0.0]
        };

        // 5) Subtle 16th-note driving trance shaker
        let sixteenth_t = ((beat_phase as f32 * 4.0).fract()) * (beat_secs * 0.25);
        let shaker_env = (-sixteenth_t * 65.0).exp() * 0.12;
        let n2 = self.white_noise();
        let shaker = self
            .shaker_hp
            .process([n2 * shaker_env * 0.9, n2 * shaker_env * 1.1]);

        let l = (kick + rumble + hat_raw[0] * 0.24 + clap[0] + shaker[0]) * self.level;
        let r = (kick + rumble + hat_raw[1] * 0.24 + clap[1] + shaker[1]) * self.level;
        [l, r]
    }
}

/// Subtle key-locked sidechain-pumping hypnotic harmonic pad that acts as an underlying musical
/// thread bridging transitions so two songs feel like one continuous evolving journey.
#[derive(Debug, Clone)]
pub struct HarmonicBridgePad {
    sample_rate: f32,
    freq_hz: f32,
    target_freq_hz: f32,
    phase_root: f32,
    phase_fifth: f32,
    phase_oct: f32,
    phase_detune: f32,
    level: f32,
    target_level: f32,
    smooth: f32,
    warm_lp: Biquad,
}

impl HarmonicBridgePad {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            freq_hz: 110.0,
            target_freq_hz: 110.0,
            phase_root: 0.0,
            phase_fifth: 0.0,
            phase_oct: 0.0,
            phase_detune: 0.0,
            level: 0.0,
            target_level: 0.0,
            smooth: 1.0 - (-1.0 / (0.08 * sample_rate)).exp(),
            warm_lp: Biquad::lowpass(sample_rate, 980.0, 0.9),
        }
    }

    pub fn set_target(&mut self, root_hz: f32, level: f32) {
        self.target_freq_hz = root_hz.clamp(55.0, 260.0);
        self.target_level = level.clamp(0.0, 0.65);
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Generates one stereo frame of warm sidechain-pumping harmonic pad synchronized to `beat_phase`.
    #[inline]
    pub fn next_frame(&mut self, beat_phase: f64) -> [f32; 2] {
        self.level += (self.target_level - self.level) * self.smooth;
        self.freq_hz += (self.target_freq_hz - self.freq_hz) * (self.smooth * 0.25);

        if self.level < 0.0005 {
            return [0.0, 0.0];
        }

        let inv_sr = 1.0 / self.sample_rate;
        // Octave 3 root + warm fifth + octave shimmer (gentle detuned stereo spread)
        let f_root = self.freq_hz * 2.0;
        let f_fifth = f_root * 1.498_307;
        let f_oct = f_root * 2.0;
        let f_det = f_root * 1.004;

        self.phase_root = (self.phase_root + f_root * inv_sr).fract();
        self.phase_fifth = (self.phase_fifth + f_fifth * inv_sr).fract();
        self.phase_oct = (self.phase_oct + f_oct * inv_sr).fract();
        self.phase_detune = (self.phase_detune + f_det * inv_sr).fract();

        let s_root = (2.0 * PI * self.phase_root).sin();
        let s_fifth = (2.0 * PI * self.phase_fifth).sin();
        let s_oct = (2.0 * PI * self.phase_oct).sin();
        let s_det = (2.0 * PI * self.phase_detune).sin();

        // Classic techno kick sidechain pump (ducks cleanly on beat 0.0, swells on offbeat!)
        let pump = (1.0 - (-((beat_phase as f32) * 7.0)).exp()).clamp(0.18, 1.0);
        let raw_l = (s_root * 0.40 + s_fifth * 0.28 + s_oct * 0.16 + s_det * 0.16) * 0.22;
        let raw_r = (s_det * 0.40 + s_fifth * 0.28 + s_oct * 0.16 + s_root * 0.16) * 0.22;

        let warm = self.warm_lp.process([raw_l, raw_r]);
        let g = self.level * pump;
        [warm[0] * g, warm[1] * g]
    }
}
