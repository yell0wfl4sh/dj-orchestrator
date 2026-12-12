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

/// Studio-grade TR-909 + tight mono Berlin Techno Rumble + Transition Riser/Drop-Crash rack.
///
/// Sound design tuned directly against Berlin club / FL Studio mastering references:
/// - Punchy TR-909 kick (tight ~195 ms decay tuned ~53 Hz, 240 Hz boxiness scoop, crisp 3.1 kHz beater click)
/// - 100% mono kick-fed Berlin sub-rumble (`34–108 Hz`, 24 dB/oct LPF), hard-ducked behind the dry kick
/// - Warm LPF'd 909 offbeat hat (`<9.8 kHz`, zero cheap fizz) + adaptive clap/shaker (`perc_blend`)
/// - Studio transition FX: rising band-passed stereo sweep, build snare roll, and Bar 13 Drop Impact Crash!
#[derive(Debug, Clone)]
pub struct TechnoDrumBed {
    sample_rate: f32,
    rng_state: u32,
    kick_lp: Biquad,
    kick_scoop: Biquad,
    kick_click_bp: Biquad,
    hat_hp: Biquad,
    hat_lp: Biquad,
    shaker_hp: Biquad,
    clap_hp: Biquad,
    clap_lp: Biquad,
    rumble_lp1: Biquad,
    rumble_lp2: Biquad,
    rumble_hp: Biquad,
    riser_bp: Biquad,
    crash_hp: Biquad,
    crash_lp: Biquad,
    rumble_buf: Vec<f32>,
    rumble_idx: usize,
    rumble_delay_a: usize,
    rumble_delay_b: usize,
    rumble_delay_c: usize,
    rumble_amount: f32,
    perc_blend: f32,
    ride_lift: f32,
    kick_muted: bool,
    riser_amount: f32,
    build_roll: f32,
    crash_env: f32,
    sub_drop_phase: f32,
    sub_drop_env: f32,
    drop_boost_env: f32,
    metal_phases: [f32; 4],
    level: f32,
    target_level: f32,
    smooth: f32,
}

impl TechnoDrumBed {
    pub fn new(sample_rate: f32) -> Self {
        let buf_len = (sample_rate * 1.2) as usize;
        Self {
            sample_rate,
            rng_state: 0x1234_5678,
            kick_lp: Biquad::lowpass(sample_rate, 3_200.0, 0.707),
            kick_scoop: Biquad::peaking_eq(sample_rate, 240.0, 1.1, -3.5),
            // Warmer 2.0 kHz analog beater click (punchy without brittle plastic edge!)
            kick_click_bp: Biquad::bandpass(sample_rate, 2_050.0, 1.2),
            hat_hp: Biquad::highpass(sample_rate, 5_800.0, 0.85),
            hat_lp: Biquad::lowpass(sample_rate, 9_800.0, 0.707),
            shaker_hp: Biquad::highpass(sample_rate, 7_200.0, 0.9),
            clap_hp: Biquad::highpass(sample_rate, 820.0, 0.75),
            clap_lp: Biquad::lowpass(sample_rate, 3_600.0, 0.8),
            rumble_lp1: Biquad::lowpass(sample_rate, 114.0, 0.707),
            rumble_lp2: Biquad::lowpass(sample_rate, 114.0, 0.707),
            rumble_hp: Biquad::highpass(sample_rate, 34.0, 0.707),
            riser_bp: Biquad::bandpass(sample_rate, 600.0, 1.4),
            crash_hp: Biquad::highpass(sample_rate, 1_900.0, 0.707),
            crash_lp: Biquad::lowpass(sample_rate, 8_800.0, 0.707),
            rumble_buf: vec![0.0; buf_len],
            rumble_idx: 0,
            rumble_delay_a: ((sample_rate * 0.11) as usize).min(buf_len - 2),
            rumble_delay_b: ((sample_rate * 0.17) as usize).min(buf_len - 2),
            rumble_delay_c: ((sample_rate * 0.24) as usize).min(buf_len - 2),
            rumble_amount: 0.42,
            perc_blend: 0.55,
            ride_lift: 0.0,
            kick_muted: false,
            riser_amount: 0.0,
            build_roll: 0.0,
            crash_env: 0.0,
            sub_drop_phase: 0.0,
            sub_drop_env: 0.0,
            drop_boost_env: 0.0,
            metal_phases: [0.0; 4],
            level: 0.0,
            target_level: 0.0,
            smooth: 1.0 - (-1.0 / (0.020 * sample_rate)).exp(),
        }
    }

    pub fn set_level(&mut self, level: f32) {
        self.target_level = level.clamp(0.0, 1.0);
    }

    /// Configures Berlin sub-rumble amount, adaptive percussion density, and pre-drop kick tension mute.
    pub fn configure_groove(&mut self, _root_hz: f32, rumble_amount: f32, kick_muted: bool) {
        self.rumble_amount = rumble_amount.clamp(0.0, 0.90);
        self.kick_muted = kick_muted;
    }

    /// Adapts synthetic hat/clap/shaker density (`0.35` moderate -> `1.0` peak-time / drum bridge).
    pub fn set_perc_blend(&mut self, blend: f32) {
        self.perc_blend = blend.clamp(0.0, 1.0);
    }

    /// Engages driving offbeat 909 ride / energy lift on Chorus 2 & post-Drop peak sections!
    pub fn set_ride_lift(&mut self, amount: f32) {
        self.ride_lift = amount.clamp(0.0, 1.0);
    }

    /// Drives the dark club tension sweep (`0..1`), accelerating snare build (`0..1`),
    /// and fires a chest-caving Drop Sub-Boom + Crash Impact + 8-bar punch lift when `trigger_drop_impact` is true!
    pub fn set_transition_fx(
        &mut self,
        riser_progress: f32,
        build_roll: f32,
        trigger_drop_impact: bool,
    ) {
        let r = riser_progress.clamp(0.0, 1.0);
        if (r - self.riser_amount).abs() > 0.008 {
            // Darker, warmer Berlin club tension sweep (340 Hz -> 2.7 kHz, no cheesy EDM hiss!)
            let freq = 340.0 * (2_700.0_f32 / 340.0).powf(r);
            self.riser_bp.set_bandpass(self.sample_rate, freq, 1.5);
        }
        self.riser_amount = r;
        self.build_roll = build_roll.clamp(0.0, 1.0);
        if trigger_drop_impact {
            self.crash_env = 1.0;
            self.sub_drop_env = 1.0;
            self.sub_drop_phase = 0.0;
            self.drop_boost_env = 1.0;
        }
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
        let has_fx =
            self.riser_amount > 0.005 || self.crash_env > 0.002 || self.sub_drop_env > 0.002;
        if self.level < 0.0005 && !has_fx {
            return [0.0, 0.0];
        }

        let beat_secs = 60.0 / bpm.clamp(70.0, 190.0);
        let t = (beat_phase as f32) * beat_secs;

        let buf_len = self.rumble_buf.len();
        self.rumble_delay_a =
            ((beat_secs * 0.25 * self.sample_rate) as usize).clamp(64, buf_len - 2);
        self.rumble_delay_b =
            ((beat_secs * 0.375 * self.sample_rate) as usize).clamp(64, buf_len - 2);
        self.rumble_delay_c =
            ((beat_secs * 0.50 * self.sample_rate) as usize).clamp(64, buf_len - 2);

        // 1) Peak-Time Warm Club TR-909 Kick (56 Hz chest punch, 240 Hz scoop, warm 2.0 kHz click)
        // Balanced headroom so the kick punches deeply without slamming MasterLimiter into vocal pumping!
        let drop_boost = 1.0 + 0.10 * self.drop_boost_env;
        if self.drop_boost_env > 0.001 {
            self.drop_boost_env *= (-1.0 / (14.0 * self.sample_rate)).exp();
        }
        let kick_raw = if !self.kick_muted && t < 0.22 {
            let fast_p = (-t * 138.0).exp();
            let body_p = (-t * 30.0).exp();
            let amp_env = (-t * 13.8).exp();
            let phase = 2.0
                * PI
                * (55.0 * t + (148.0 / 138.0) * (1.0 - fast_p) + (48.0 / 30.0) * (1.0 - body_p));
            let click_imp = (-t * 480.0).exp() * (0.22 + self.white_noise() * 0.05);
            let click = self.kick_click_bp.process([click_imp, click_imp])[0] * 0.72;
            let body = phase.sin() * amp_env * 1.36;
            let sat = (body + click + 0.08 * body * body).tanh();
            let shaped = self.kick_scoop.process(self.kick_lp.process([sat, sat]))[0];
            shaped * 0.72 * drop_boost
        } else {
            0.0
        };

        // 2) Saturated Mono Berlin Sub-Rumble (asymmetric saturation BEFORE 114 Hz 24dB/oct LPF for 70-110 Hz growl!)
        let idx_a = (self.rumble_idx + buf_len - self.rumble_delay_a) % buf_len;
        let idx_b = (self.rumble_idx + buf_len - self.rumble_delay_b) % buf_len;
        let idx_c = (self.rumble_idx + buf_len - self.rumble_delay_c) % buf_len;
        let delayed = self.rumble_buf[idx_a] * 0.48
            + self.rumble_buf[idx_b] * 0.34
            + self.rumble_buf[idx_c] * 0.18;
        let driven = (delayed * 2.05 + 0.16 * delayed * delayed).tanh();
        let lp1 = self.rumble_lp1.process([driven, driven]);
        let lp2 = self.rumble_lp2.process(lp1);
        let dark = self.rumble_hp.process(lp2)[0];
        self.rumble_buf[self.rumble_idx] = (kick_raw * 0.98 + dark * 0.50).clamp(-1.2, 1.2);
        self.rumble_idx = (self.rumble_idx + 1) % buf_len;

        let rumble = if !self.kick_muted && self.rumble_amount > 0.01 {
            let bp = beat_phase as f32;
            let duck = if bp < 0.20 {
                0.0
            } else {
                ((bp - 0.20) / 0.16).clamp(0.0, 1.0)
            };
            let tail = (1.0 - ((bp - 0.87).max(0.0) / 0.13)).clamp(0.0, 1.0);
            dark * 0.46 * self.rumble_amount * duck * tail * drop_boost
        } else {
            0.0
        };

        // 3) Warm LPF'd TR-909 Offbeat Open Hi-Hat + Peak-Time Ride Lift!
        let noise = self.white_noise();
        const HAT_FREQS: [f32; 4] = [3_420.0, 4_790.0, 6_310.0, 8_190.0];
        let mut metal = 0.0_f32;
        let inv_sr = 1.0 / self.sample_rate;
        for (i, &f) in HAT_FREQS.iter().enumerate() {
            self.metal_phases[i] = (self.metal_phases[i] + f * inv_sr).fract();
            metal += if self.metal_phases[i] < 0.5 {
                0.25
            } else {
                -0.25
            };
        }
        let offbeat_t = ((beat_phase as f32 - 0.5).rem_euclid(1.0)) * beat_secs;
        let hat_env = if offbeat_t < 0.14 {
            (-offbeat_t * 27.0).exp()
        } else {
            0.0
        };
        let ride_env = if self.ride_lift > 0.05 && offbeat_t < 0.20 {
            (-offbeat_t * 16.0).exp() * 0.35 * self.ride_lift
        } else {
            0.0
        };
        let hat_sig = (noise * 0.72 + metal * 0.28) * (hat_env + ride_env);
        let hat_raw = self
            .hat_lp
            .process(self.hat_hp.process([hat_sig * 0.96, hat_sig * 1.04]));

        // 4) Crisp Layered 2&4 Techno Clap/Snare Snap (restores snappy backbeat when original drums are HPF'd!)
        let roll_active = self.build_roll > 0.05;
        let clap_trigger = roll_active || beat_in_bar == 1 || beat_in_bar == 3;
        let clap = if clap_trigger {
            let (ct, amp) = if roll_active {
                let divs = if self.build_roll > 0.65 { 4.0 } else { 2.0 };
                (
                    ((beat_phase as f32 * divs).fract()) * (beat_secs / divs),
                    0.08 + 0.10 * self.build_roll,
                )
            } else {
                (t, 0.145 * self.perc_blend)
            };
            if ct < 0.11 && amp > 0.003 {
                let snap = (-ct * 160.0).exp() * 0.55;
                let burst = snap
                    + (-ct * 72.0).exp()
                    + (-((ct - 0.011).max(0.0)) * 84.0).exp() * 0.65
                    + (-((ct - 0.022).max(0.0)) * 38.0).exp() * 0.72;
                let cn = self.white_noise() * burst * amp;
                self.clap_lp
                    .process(self.clap_hp.process([cn * 0.94, cn * 1.06]))
            } else {
                [0.0, 0.0]
            }
        } else {
            [0.0, 0.0]
        };

        // 5) Driving 16th-note groove closed-hat/shaker shuffle (scales with perc_blend & ride_lift!)
        let sixteenth_t = ((beat_phase as f32 * 4.0).fract()) * (beat_secs * 0.25);
        let step16 = (beat_phase as f32 * 4.0) as u32;
        let vel = match step16 % 4 {
            2 => 1.0,
            3 => 0.72,
            1 => 0.50,
            _ => 0.30,
        };
        let shaker_env =
            (-sixteenth_t * 78.0).exp() * 0.062 * vel * (self.perc_blend + self.ride_lift * 0.35);
        let n2 = self.white_noise();
        let shaker = self
            .shaker_hp
            .process([n2 * shaker_env * 0.88, n2 * shaker_env * 1.12]);

        // 6) Warm Subtle Club Tension Sweep (no cheesy EDM hiss!)
        let riser = if self.riser_amount > 0.005 {
            let nr1 = self.white_noise();
            let nr2 = self.white_noise();
            let swell = self.riser_amount * self.riser_amount * 0.10;
            let pump = 0.60 + 0.40 * (beat_phase as f32);
            self.riser_bp
                .process([nr1 * swell * pump, nr2 * swell * pump])
        } else {
            [0.0, 0.0]
        };

        // 7) Clean Club Drop Impact: Tight Mono Sub-Boom + Tasteful Air Crash!
        let mut impact = [0.0_f32; 2];
        if self.crash_env > 0.002 {
            let nc1 = self.white_noise() * self.crash_env * 0.13;
            let nc2 = self.white_noise() * self.crash_env * 0.13;
            let c = self.crash_lp.process(self.crash_hp.process([nc1, nc2]));
            impact[0] += c[0];
            impact[1] += c[1];
            self.crash_env *= (-1.0 / (0.68 * self.sample_rate)).exp();
        }
        if self.sub_drop_env > 0.002 {
            let f = 34.0 + 26.0 * self.sub_drop_env;
            self.sub_drop_phase = (self.sub_drop_phase + f * inv_sr).fract();
            let sd =
                ((2.0 * PI * self.sub_drop_phase).sin() * 1.15).tanh() * self.sub_drop_env * 0.26;
            impact[0] += sd;
            impact[1] += sd;
            self.sub_drop_env *= (-1.0 / (0.48 * self.sample_rate)).exp();
        }

        // When perc_blend == 0.0 (e.g. vintage 1970s live drumkits), completely mute synthetic
        // offbeat hats so R.D. Burman's real acoustic cymbals/hats swing cleanly over our 909 sub-kick!
        let hat_gain = 0.12 * (self.perc_blend * 0.95 + 0.25 * self.ride_lift);
        let l = (kick_raw + rumble + hat_raw[0] * hat_gain + clap[0] + shaker[0]) * self.level
            + riser[0]
            + impact[0];
        let r = (kick_raw + rumble + hat_raw[1] * hat_gain + clap[1] + shaker[1]) * self.level
            + riser[1]
            + impact[1];
        [l, r]
    }
}

/// Dark key-locked Berlin acid-hypnotic tension bed & groove pulse that glues transitions
/// (even key-changing drum bridges by locking directly to the incoming track's key!).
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
    filter_open: f32,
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
            filter_open: 0.30,
            smooth: 1.0 - (-1.0 / (0.08 * sample_rate)).exp(),
            warm_lp: Biquad::lowpass(sample_rate, 480.0, 0.707),
        }
    }

    pub fn set_target(&mut self, root_hz: f32, level: f32) {
        self.set_target_with_filter(root_hz, level, 0.35);
    }

    pub fn set_target_with_filter(&mut self, root_hz: f32, level: f32, filter_open: f32) {
        self.target_freq_hz = root_hz.clamp(55.0, 260.0);
        self.target_level = level.clamp(0.0, 0.35);
        let fo = filter_open.clamp(0.0, 1.0);
        if (fo - self.filter_open).abs() > 0.015 {
            self.filter_open = fo;
            let cutoff = 240.0 * (950.0_f32 / 240.0).powf(fo);
            self.warm_lp.set_lowpass(self.sample_rate, cutoff, 0.707);
        }
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Generates one stereo frame of warm analog sine + soft fifth bridge pad (ZERO harsh sawtooth buzz!).
    #[inline]
    pub fn next_frame(&mut self, beat_phase: f64) -> [f32; 2] {
        self.level += (self.target_level - self.level) * self.smooth;
        self.freq_hz += (self.target_freq_hz - self.freq_hz) * (self.smooth * 0.25);

        if self.level < 0.0005 {
            return [0.0, 0.0];
        }

        let inv_sr = 1.0 / self.sample_rate;
        let f_root = self.freq_hz * 2.0;
        let f_fifth = f_root * 1.498_307;
        let f_oct = f_root * 2.0;
        let f_det = f_root * 1.003;

        self.phase_root = (self.phase_root + f_root * inv_sr).fract();
        self.phase_fifth = (self.phase_fifth + f_fifth * inv_sr).fract();
        self.phase_oct = (self.phase_oct + f_oct * inv_sr).fract();
        self.phase_detune = (self.phase_detune + f_det * inv_sr).fract();

        let s_root = (2.0 * PI * self.phase_root).sin();
        let s_det = (2.0 * PI * self.phase_detune).sin();
        let s_fifth = (2.0 * PI * self.phase_fifth).sin();
        // Pure open octave + fifth (no minor 3rd clash on major Bollywood songs!)
        let s_oct = (2.0 * PI * self.phase_oct).sin();

        let bp = beat_phase as f32;
        let pump = (1.0 - (-(bp * 6.5)).exp()).clamp(0.18, 1.0);
        let raw_l = (s_root * 0.48 + s_fifth * 0.28 + s_oct * 0.10 + s_det * 0.14) * 0.24;
        let raw_r = (s_det * 0.48 + s_fifth * 0.28 + s_oct * 0.10 + s_root * 0.14) * 0.24;

        let warm = self.warm_lp.process([raw_l, raw_r]);
        let g = self.level * pump;
        [warm[0] * g, warm[1] * g]
    }
}
