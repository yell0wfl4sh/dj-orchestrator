use std::f32::consts::PI;

use crate::dsp::Biquad;
use crate::sample_cubic;

/// Beat-locked zero-click loop slice captured from a deck.
#[derive(Debug, Clone)]
pub struct BeatLoopSlice {
    frames: Vec<[f32; 2]>,
    phase: f64,
    kick_filter: Biquad,
    kick_only_mix: f32,
}

impl BeatLoopSlice {
    /// Captures a `loop_beats` slice from `source` starting at `start_sample` (beat-aligned),
    /// applying a 6 ms cosine crossfade at the seam for click-free looping.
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

    /// Shortens the active loop length by half (e.g. 4-beat -> 2-beat -> 1-beat build roll).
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

/// Computes tempo-coupled, key-snapped fundamental kick frequency in `[50.0, 76.0] Hz`.
///
/// Faster club tempos tighten kick pitch upward so consecutive sub cycles stay crisp,
/// snapped to the nearest tonic or fifth harmonic of `root_hz` to avoid low-end beating.
pub fn tune_kick_hz(root_hz: f32, bpm: f32) -> f32 {
    let target = (55.0 + 1.15 * (bpm - 128.0).max(0.0)).clamp(52.0, 74.0);
    if !root_hz.is_finite() || root_hz <= 10.0 {
        return target;
    }

    let fold_near = |mut f: f32| -> f32 {
        while f < 46.0 {
            f *= 2.0;
        }
        while f > 92.0 {
            f *= 0.5;
        }
        // Check octave below/above if closer to target within club sub window
        let mut best = f;
        for mult in [0.5_f32, 1.0, 2.0] {
            let cand = f * mult;
            if (48.0..=80.0).contains(&cand) && (cand - target).abs() < (best - target).abs() {
                best = cand;
            }
        }
        best
    };

    let tonic = fold_near(root_hz);
    let fifth = fold_near(root_hz * 1.498_307);
    let chosen = if (tonic - target).abs() <= (fifth - target).abs() {
        tonic
    } else {
        fifth
    };
    chosen.clamp(50.0, 76.0)
}

/// Optional auxiliary TR-909 + mono sub-rumble percussion layer (OFF by default on mastered club tracks).
///
/// When explicitly enabled via `smart_kick_engine: true` for low-sub tracks, tunes its kick
/// fundamental dynamically to the active track's musical key and BPM, clamps kick decay strictly
/// below `40%` of a beat period, and keeps sub-rumble strictly mono `<114 Hz`.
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
    kick_root_hz: f32,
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
            kick_click_bp: Biquad::bandpass(sample_rate, 2_050.0, 1.2),
            hat_hp: Biquad::highpass(sample_rate, 5_800.0, 0.85),
            hat_lp: Biquad::lowpass(sample_rate, 9_800.0, 0.707),
            shaker_hp: Biquad::highpass(sample_rate, 7_200.0, 0.9),
            clap_hp: Biquad::highpass(sample_rate, 820.0, 0.75),
            clap_lp: Biquad::lowpass(sample_rate, 3_600.0, 0.8),
            rumble_lp1: Biquad::lowpass(sample_rate, 112.0, 0.707),
            rumble_lp2: Biquad::lowpass(sample_rate, 112.0, 0.707),
            rumble_hp: Biquad::highpass(sample_rate, 34.0, 0.707),
            riser_bp: Biquad::bandpass(sample_rate, 600.0, 1.4),
            crash_hp: Biquad::highpass(sample_rate, 1_900.0, 0.707),
            crash_lp: Biquad::lowpass(sample_rate, 8_800.0, 0.707),
            rumble_buf: vec![0.0; buf_len],
            rumble_idx: 0,
            rumble_delay_a: ((sample_rate * 0.11) as usize).min(buf_len - 2),
            rumble_delay_b: ((sample_rate * 0.17) as usize).min(buf_len - 2),
            rumble_delay_c: ((sample_rate * 0.24) as usize).min(buf_len - 2),
            kick_root_hz: 55.0,
            rumble_amount: 0.35,
            perc_blend: 0.45,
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

    /// Configures key-locked kick tuning (`root_hz`), mono sub-rumble level, and kick mute state.
    pub fn configure_groove(&mut self, root_hz: f32, rumble_amount: f32, kick_muted: bool) {
        if root_hz.is_finite() && root_hz > 20.0 {
            self.kick_root_hz = root_hz;
        }
        self.rumble_amount = rumble_amount.clamp(0.0, 0.90);
        self.kick_muted = kick_muted;
    }

    pub fn set_perc_blend(&mut self, blend: f32) {
        self.perc_blend = blend.clamp(0.0, 1.0);
    }

    pub fn set_ride_lift(&mut self, amount: f32) {
        self.ride_lift = amount.clamp(0.0, 1.0);
    }

    pub fn set_transition_fx(
        &mut self,
        riser_progress: f32,
        build_roll: f32,
        trigger_drop_impact: bool,
    ) {
        let r = riser_progress.clamp(0.0, 1.0);
        if (r - self.riser_amount).abs() > 0.008 {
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

        // 1) Key-locked & tempo-coupled TR-909 Kick (decay bounded <= 40% of beat period)
        let drop_boost = 1.0 + 0.08 * self.drop_boost_env;
        if self.drop_boost_env > 0.001 {
            self.drop_boost_env *= (-1.0 / (12.0 * self.sample_rate)).exp();
        }
        let f_kick = tune_kick_hz(self.kick_root_hz, bpm);
        let max_kick_len = (beat_secs * 0.40).min(0.22);
        let decay_rate = (2.8 / max_kick_len).clamp(12.5, 22.0);
        let kick_raw = if !self.kick_muted && t < max_kick_len {
            let fast_p = (-t * 145.0).exp();
            let body_p = (-t * 32.0).exp();
            let amp_env = (-t * decay_rate).exp();
            let phase = 2.0 * PI * (f_kick * t + (1.0 - fast_p) + (44.0 / 32.0) * (1.0 - body_p));
            let click_imp = (-t * 480.0).exp() * (0.20 + self.white_noise() * 0.05);
            let click = self.kick_click_bp.process([click_imp, click_imp])[0] * 0.68;
            let body = phase.sin() * amp_env * 1.32;
            let sat = (body + click + 0.08 * body * body).tanh();
            let shaped = self.kick_scoop.process(self.kick_lp.process([sat, sat]))[0];
            shaped * 0.70 * drop_boost
        } else {
            0.0
        };

        // 2) Saturated Mono Sub-Rumble (<112 Hz, ducked tightly behind the dry kick)
        let idx_a = (self.rumble_idx + buf_len - self.rumble_delay_a) % buf_len;
        let idx_b = (self.rumble_idx + buf_len - self.rumble_delay_b) % buf_len;
        let idx_c = (self.rumble_idx + buf_len - self.rumble_delay_c) % buf_len;
        let delayed = self.rumble_buf[idx_a] * 0.48
            + self.rumble_buf[idx_b] * 0.34
            + self.rumble_buf[idx_c] * 0.18;
        let driven = (delayed * 1.95 + 0.14 * delayed * delayed).tanh();
        let lp1 = self.rumble_lp1.process([driven, driven]);
        let lp2 = self.rumble_lp2.process(lp1);
        let dark = self.rumble_hp.process(lp2)[0];
        self.rumble_buf[self.rumble_idx] = (kick_raw * 0.96 + dark * 0.48).clamp(-1.2, 1.2);
        self.rumble_idx = (self.rumble_idx + 1) % buf_len;

        let rumble = if !self.kick_muted && self.rumble_amount > 0.01 {
            let bp = beat_phase as f32;
            let duck = if bp < 0.22 {
                0.0
            } else {
                ((bp - 0.22) / 0.16).clamp(0.0, 1.0)
            };
            let tail = (1.0 - ((bp - 0.87).max(0.0) / 0.13)).clamp(0.0, 1.0);
            dark * 0.44 * self.rumble_amount * duck * tail * drop_boost
        } else {
            0.0
        };

        // 3) Warm LPF'd TR-909 Offbeat Open Hi-Hat + Ride Lift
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

        // 4) Layered 2&4 Clap/Snare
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
                (t, 0.135 * self.perc_blend)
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

        // 5) 16th-note closed-hat groove
        let sixteenth_t = ((beat_phase as f32 * 4.0).fract()) * (beat_secs * 0.25);
        let step16 = (beat_phase as f32 * 4.0) as u32;
        let vel = match step16 % 4 {
            2 => 1.0,
            3 => 0.72,
            1 => 0.50,
            _ => 0.30,
        };
        let shaker_env =
            (-sixteenth_t * 78.0).exp() * 0.055 * vel * (self.perc_blend + self.ride_lift * 0.30);
        let n2 = self.white_noise();
        let shaker = self
            .shaker_hp
            .process([n2 * shaker_env * 0.88, n2 * shaker_env * 1.12]);

        // 6) Subtle Tension Sweep
        let riser = if self.riser_amount > 0.005 {
            let nr1 = self.white_noise();
            let nr2 = self.white_noise();
            let swell = self.riser_amount * self.riser_amount * 0.09;
            let pump = 0.60 + 0.40 * (beat_phase as f32);
            self.riser_bp
                .process([nr1 * swell * pump, nr2 * swell * pump])
        } else {
            [0.0, 0.0]
        };

        // 7) Drop Impact
        let mut impact = [0.0_f32; 2];
        if self.crash_env > 0.002 {
            let nc1 = self.white_noise() * self.crash_env * 0.11;
            let nc2 = self.white_noise() * self.crash_env * 0.11;
            let c = self.crash_lp.process(self.crash_hp.process([nc1, nc2]));
            impact[0] += c[0];
            impact[1] += c[1];
            self.crash_env *= (-1.0 / (0.65 * self.sample_rate)).exp();
        }
        if self.sub_drop_env > 0.002 {
            let f = (f_kick * 0.62) + 24.0 * self.sub_drop_env;
            self.sub_drop_phase = (self.sub_drop_phase + f * inv_sr).fract();
            let sd =
                ((2.0 * PI * self.sub_drop_phase).sin() * 1.15).tanh() * self.sub_drop_env * 0.24;
            impact[0] += sd;
            impact[1] += sd;
            self.sub_drop_env *= (-1.0 / (0.45 * self.sample_rate)).exp();
        }

        let hat_gain = 0.11 * (self.perc_blend * 0.95 + 0.25 * self.ride_lift);
        let l = (kick_raw + rumble + hat_raw[0] * hat_gain + clap[0] + shaker[0]) * self.level
            + riser[0]
            + impact[0];
        let r = (kick_raw + rumble + hat_raw[1] * hat_gain + clap[1] + shaker[1]) * self.level
            + riser[1]
            + impact[1];
        [l, r]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kick_tuning_follows_tempo_and_stays_in_club_sub_band() {
        let slow = tune_kick_hz(55.0, 126.0);
        let fast = tune_kick_hz(65.4, 144.0);
        assert!((50.0..=76.0).contains(&slow));
        assert!((50.0..=76.0).contains(&fast));
        assert!(fast > slow, "faster tempo should tighten kick pitch upward");
    }
}
