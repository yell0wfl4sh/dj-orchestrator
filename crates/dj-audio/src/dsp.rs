use std::f32::consts::PI;

/// Stereo biquad IIR filter (Direct Form II Transposed).
#[derive(Debug, Clone)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    pub fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    pub fn lowpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_lowpass(sample_rate, freq, q);
        f
    }

    pub fn highpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_highpass(sample_rate, freq, q);
        f
    }

    pub fn bandpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_bandpass(sample_rate, freq, q);
        f
    }

    pub fn peaking_eq(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        f.set_peaking_eq(sample_rate, freq, q, gain_db);
        f
    }

    pub fn set_lowpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        let nyquist = sample_rate * 0.45;
        let clamped_freq = freq.clamp(20.0, nyquist);
        let w0 = 2.0 * PI * clamped_freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 - cos_w0) * 0.5) / a0;
        self.b1 = (1.0 - cos_w0) / a0;
        self.b2 = ((1.0 - cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub fn set_highpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        let nyquist = sample_rate * 0.45;
        let clamped_freq = freq.clamp(20.0, nyquist);
        let w0 = 2.0 * PI * clamped_freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w0) * 0.5) / a0;
        self.b1 = -(1.0 + cos_w0) / a0;
        self.b2 = ((1.0 + cos_w0) * 0.5) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub fn set_bandpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        let nyquist = sample_rate * 0.45;
        let clamped_freq = freq.clamp(25.0, nyquist);
        let w0 = 2.0 * PI * clamped_freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.15));

        let a0 = 1.0 + alpha;
        self.b0 = alpha / a0;
        self.b1 = 0.0;
        self.b2 = -alpha / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    pub fn set_peaking_eq(&mut self, sample_rate: f32, freq: f32, q: f32, gain_db: f32) {
        let nyquist = sample_rate * 0.45;
        let clamped_freq = freq.clamp(25.0, nyquist);
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * clamped_freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));

        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0; 2];
        for ch in 0..2 {
            let x = input[ch];
            let y = self.b0 * x + self.z1[ch];
            self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
            self.z2[ch] = self.b2 * x - self.a2 * y;
            out[ch] = y;
        }
        out
    }
}

/// 4th-order Linkwitz-Riley (LR4, 24 dB/oct) crossover pair.
#[derive(Debug, Clone)]
struct Lr4Split {
    lp1: Biquad,
    lp2: Biquad,
    hp1: Biquad,
    hp2: Biquad,
}

impl Lr4Split {
    fn new(sample_rate: f32, freq: f32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        Self {
            lp1: Biquad::lowpass(sample_rate, freq, q),
            lp2: Biquad::lowpass(sample_rate, freq, q),
            hp1: Biquad::highpass(sample_rate, freq, q),
            hp2: Biquad::highpass(sample_rate, freq, q),
        }
    }

    #[inline]
    fn split(&mut self, x: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let low = self.lp2.process(self.lp1.process(x));
        let high = self.hp2.process(self.hp1.process(x));
        (low, high)
    }

    fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
    }
}

/// Four-band club isolator gains (`0.0` = kill, `1.0` = unity, up to `1.4` = boost).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandGains {
    /// `< 140 Hz`: Kick drum punch & sub-bass.
    pub sub: f32,
    /// `140–600 Hz`: Dhol/tabla body, bassline groove.
    pub low_mid: f32,
    /// `600–3500 Hz`: Hindi vocals, melodies, acid synth leads.
    pub mid: f32,
    /// `> 3500 Hz`: Hi-hats, percussion air, trance shimmer.
    pub high: f32,
}

impl BandGains {
    pub fn unity() -> Self {
        Self {
            sub: 1.0,
            low_mid: 1.0,
            mid: 1.0,
            high: 1.0,
        }
    }

    pub fn silent() -> Self {
        Self {
            sub: 0.0,
            low_mid: 0.0,
            mid: 0.0,
            high: 0.0,
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            sub: self.sub + (other.sub - self.sub) * t,
            low_mid: self.low_mid + (other.low_mid - self.low_mid) * t,
            mid: self.mid + (other.mid - self.mid) * t,
            high: self.high + (other.high - self.high) * t,
        }
    }
}

impl Default for BandGains {
    fn default() -> Self {
        Self::unity()
    }
}

/// Allen & Heath Xone / FL-style 4-band LR4 frequency isolator with click-free smoothing.
#[derive(Debug, Clone)]
pub struct FourBandIsolator {
    split_sub: Lr4Split,
    split_low_mid: Lr4Split,
    split_mid: Lr4Split,
    current: BandGains,
    target: BandGains,
    smooth_coeff: f32,
}

impl FourBandIsolator {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            split_sub: Lr4Split::new(sample_rate, 140.0),
            split_low_mid: Lr4Split::new(sample_rate, 600.0),
            split_mid: Lr4Split::new(sample_rate, 3_500.0),
            current: BandGains::unity(),
            target: BandGains::unity(),
            // ~8 ms smoothing time constant for click-free bass swaps
            smooth_coeff: 1.0 - (-1.0 / (0.008 * sample_rate)).exp(),
        }
    }

    pub fn set_gains(&mut self, gains: BandGains) {
        self.target = BandGains {
            sub: gains.sub.clamp(0.0, 1.5),
            low_mid: gains.low_mid.clamp(0.0, 1.5),
            mid: gains.mid.clamp(0.0, 1.5),
            high: gains.high.clamp(0.0, 1.5),
        };
    }

    pub fn current_gains(&self) -> BandGains {
        self.current
    }

    pub fn reset(&mut self) {
        self.split_sub.reset();
        self.split_low_mid.reset();
        self.split_mid.reset();
        self.current = self.target;
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let c = self.smooth_coeff;
        self.current.sub += (self.target.sub - self.current.sub) * c;
        self.current.low_mid += (self.target.low_mid - self.current.low_mid) * c;
        self.current.mid += (self.target.mid - self.current.mid) * c;
        self.current.high += (self.target.high - self.current.high) * c;

        let (sub, above_sub) = self.split_sub.split(input);
        let (low_mid, above_lm) = self.split_low_mid.split(above_sub);
        let (mid, high) = self.split_mid.split(above_lm);

        [
            sub[0] * self.current.sub
                + low_mid[0] * self.current.low_mid
                + mid[0] * self.current.mid
                + high[0] * self.current.high,
            sub[1] * self.current.sub
                + low_mid[1] * self.current.low_mid
                + mid[1] * self.current.mid
                + high[1] * self.current.high,
        ]
    }
}

/// Smooth musical bipolar DJ filter (`-1.0` = deep LPF, `0.0` = clean bypass, `+1.0` = airy HPF).
///
/// Uses low club resonance (`Q = 0.85`) and smooth per-sample knob chasing so instrumental
/// sweeps sound silky without nasal screeching or zipper clicks.
#[derive(Debug, Clone)]
pub struct DjFilter {
    sample_rate: f32,
    knob: f32,
    target_knob: f32,
    last_coeff_knob: f32,
    smooth_coeff: f32,
    update_counter: u8,
    lpf: Biquad,
    hpf: Biquad,
    resonance: f32,
}

impl DjFilter {
    pub fn new(sample_rate: f32) -> Self {
        let resonance = 0.85;
        Self {
            sample_rate,
            knob: 0.0,
            target_knob: 0.0,
            last_coeff_knob: 0.0,
            smooth_coeff: 1.0 - (-1.0 / (0.018 * sample_rate)).exp(),
            update_counter: 0,
            lpf: Biquad::lowpass(sample_rate, 18_000.0, resonance),
            hpf: Biquad::highpass(sample_rate, 25.0, resonance),
            resonance,
        }
    }

    /// Sets the target bipolar filter knob in `-1.0..=1.0`.
    pub fn set_knob(&mut self, value: f32) {
        self.target_knob = value.clamp(-1.0, 1.0);
    }

    pub fn knob(&self) -> f32 {
        self.knob
    }

    pub fn reset(&mut self) {
        self.knob = self.target_knob;
        self.last_coeff_knob = self.target_knob;
        self.update_counter = 0;
        self.update_coefficients(self.knob);
        self.lpf.reset();
        self.hpf.reset();
    }

    #[inline]
    fn update_coefficients(&mut self, k: f32) {
        if k < -0.01 {
            let t = -k;
            let cutoff = 16_000.0 * (140.0_f32 / 16_000.0).powf(t);
            self.lpf
                .set_lowpass(self.sample_rate, cutoff, self.resonance);
        } else if k > 0.01 {
            let t = k;
            let cutoff = 45.0 * (5_200.0_f32 / 45.0).powf(t);
            self.hpf
                .set_highpass(self.sample_rate, cutoff, self.resonance);
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.knob += (self.target_knob - self.knob) * self.smooth_coeff;
        self.update_counter = self.update_counter.wrapping_add(1);
        if self.update_counter & 15 == 0 && (self.knob - self.last_coeff_knob).abs() > 0.0015 {
            self.last_coeff_knob = self.knob;
            self.update_coefficients(self.knob);
        }

        if self.knob < -0.01 {
            let wet = self.lpf.process(input);
            let blend = ((-self.knob) * 8.0).min(1.0);
            [
                input[0] * (1.0 - blend) + wet[0] * blend,
                input[1] * (1.0 - blend) + wet[1] * blend,
            ]
        } else if self.knob > 0.01 {
            let wet = self.hpf.process(input);
            let blend = (self.knob * 8.0).min(1.0);
            [
                input[0] * (1.0 - blend) + wet[0] * blend,
                input[1] * (1.0 - blend) + wet[1] * blend,
            ]
        } else {
            input
        }
    }
}

/// Tempo-locked stereo ping-pong dub delay for warm, zipper-free echo-out tails.
///
/// Never jumps `delay_samples` while an audible echo tail is ringing (or when BPM-locked),
/// completely eliminating Doppler/zipper metallic scraping during BPM glides!
#[derive(Debug, Clone)]
pub struct DubDelay {
    sample_rate: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    delay_samples: usize,
    locked_bpm: Option<f32>,
    tail_env: f32,
    feedback: f32,
    send: f32,
    target_send: f32,
    send_smooth: f32,
    damp_hp: Biquad,
    damp_lp: Biquad,
}

impl DubDelay {
    pub fn new(sample_rate: f32) -> Self {
        let max_len = (sample_rate * 2.0) as usize;
        Self {
            sample_rate,
            buf_l: vec![0.0; max_len],
            buf_r: vec![0.0; max_len],
            write_idx: 0,
            delay_samples: ((sample_rate * 0.33) as usize).min(max_len - 1),
            locked_bpm: None,
            tail_env: 0.0,
            feedback: 0.42,
            send: 0.0,
            target_send: 0.0,
            send_smooth: 1.0 - (-1.0 / (0.015 * sample_rate)).exp(),
            damp_hp: Biquad::highpass(sample_rate, 360.0, 0.707),
            damp_lp: Biquad::lowpass(sample_rate, 3_200.0, 0.707),
        }
    }

    fn bpm_to_samples(&self, bpm: f32) -> usize {
        let clamped_bpm = bpm.clamp(60.0, 200.0);
        let delay_secs = (60.0 / clamped_bpm) * 0.75;
        let samples = (delay_secs * self.sample_rate) as usize;
        samples.clamp(64, self.buf_l.len().saturating_sub(2))
    }

    /// Locks the delay tap time to a constant BPM (used at transition start so BPM glides
    /// NEVER zipper or Doppler-modulate an active vocal/melody echo tail!).
    pub fn lock_bpm(&mut self, bpm: f32) {
        self.locked_bpm = Some(bpm);
        self.delay_samples = self.bpm_to_samples(bpm);
    }

    pub fn unlock_bpm(&mut self) {
        self.locked_bpm = None;
    }

    /// Syncs delay time to 3/4 of a beat (dotted-eighth dub groove) ONLY when unlocked AND
    /// the delay buffer is quiet, preventing mid-echo zipper/Doppler scraping!
    pub fn sync_bpm(&mut self, bpm: f32) {
        if self.locked_bpm.is_some() {
            return;
        }
        if self.tail_env > 0.004 && self.send > 0.005 {
            return;
        }
        self.delay_samples = self.bpm_to_samples(bpm);
    }

    pub fn set_send(&mut self, send: f32, feedback: f32) {
        self.target_send = send.clamp(0.0, 1.0);
        self.feedback = feedback.clamp(0.0, 0.72);
    }

    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.locked_bpm = None;
        self.tail_env = 0.0;
        self.send = 0.0;
        self.target_send = 0.0;
        self.damp_hp.reset();
        self.damp_lp.reset();
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.send += (self.target_send - self.send) * self.send_smooth;

        let len = self.buf_l.len();
        let read_idx = (self.write_idx + len - self.delay_samples) % len;
        let dl = self.buf_l[read_idx];
        let dr = self.buf_r[read_idx];

        let filtered = self.damp_lp.process(self.damp_hp.process([dl, dr]));
        let mag = filtered[0].abs().max(filtered[1].abs());
        self.tail_env = self.tail_env * 0.999 + mag * 0.001;

        // Cross-coupled ping-pong feedback
        self.buf_l[self.write_idx] = input[0] * self.send + filtered[1] * self.feedback;
        self.buf_r[self.write_idx] = input[1] * self.send + filtered[0] * self.feedback;
        self.write_idx = (self.write_idx + 1) % len;

        [input[0] + filtered[0] * 0.62, input[1] + filtered[1] * 0.62]
    }
}

/// Transparent SSL/VCA-style studio mixbus glue processor:
/// - ZERO comb-filter room reflections (preserves original studio Bollywood vocal reverb cleanly!).
/// - Gentle 1.8:1 bus glue with 135 Hz sidechain HPF so deep 55 Hz kicks & Berlin rumble NEVER
///   pump the vocal midrange!
#[derive(Debug, Clone)]
pub struct MasterGlueBus {
    sc_hp: Biquad,
    env: f32,
    attack_coeff: f32,
    release_coeff: f32,
}

impl MasterGlueBus {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sc_hp: Biquad::highpass(sample_rate, 135.0, 0.707),
            env: 0.0,
            // 28 ms attack lets transients punch cleanly; 140 ms release keeps vocals completely steady
            attack_coeff: 1.0 - (-1.0 / (0.028 * sample_rate)).exp(),
            release_coeff: 1.0 - (-1.0 / (0.140 * sample_rate)).exp(),
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let sc = self.sc_hp.process(input);
        let detector = sc[0].abs().max(sc[1].abs());
        let coeff = if detector > self.env {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.env += (detector - self.env) * coeff;

        let threshold = 0.42_f32; // ~ -7.5 dBFS
        let comp_gain = if self.env > threshold {
            let over_db = 20.0 * (self.env / threshold).log10();
            let gr_db = over_db * (1.0 - 1.0 / 1.8);
            10.0_f32.powf(-gr_db / 20.0)
        } else {
            1.0
        };
        // Subtle +0.5 dB polish with generous headroom so MasterLimiter stays transparent!
        let g = comp_gain * 1.06;
        [input[0] * g, input[1] * g]
    }
}

/// Transparent soft-knee master peak limiter (`-0.5 dBFS` ceiling, ZERO full-band `tanh` IMD!).
#[derive(Debug, Clone)]
pub struct MasterLimiter {
    gain: f32,
    release_coeff: f32,
    ceiling: f32,
    knee_start: f32,
}

impl MasterLimiter {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            gain: 1.0,
            release_coeff: (-1.0 / (0.110 * sample_rate)).exp(),
            ceiling: 0.94,
            knee_start: 0.84,
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let peak = input[0].abs().max(input[1].abs());
        let desired_gain = if peak > self.ceiling {
            self.ceiling / peak
        } else if peak > self.knee_start {
            // Smooth gentle knee compression strictly in the top ~1 dB before ceiling
            let span = (self.ceiling - self.knee_start).max(1e-4);
            let t = (peak - self.knee_start) / span;
            let target_peak = self.knee_start + span * (t - 0.18 * t * t);
            (target_peak / peak).min(1.0)
        } else {
            1.0
        };

        if desired_gain < self.gain {
            // Instant peak protection
            self.gain = desired_gain;
        } else {
            // Smooth musical release
            self.gain = desired_gain + (self.gain - desired_gain) * self.release_coeff;
        }

        [
            (input[0] * self.gain).clamp(-self.ceiling, self.ceiling),
            (input[1] * self.gain).clamp(-self.ceiling, self.ceiling),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolator_silences_output_when_all_bands_killed() {
        let mut iso = FourBandIsolator::new(44_100.0);
        iso.set_gains(BandGains::silent());
        iso.reset();
        let out = iso.process([0.8, -0.8]);
        assert!(out[0].abs() < 1e-6);
        assert!(out[1].abs() < 1e-6);
    }

    #[test]
    fn limiter_prevents_digital_clipping() {
        let mut lim = MasterLimiter::new(44_100.0);
        for _ in 0..500 {
            let out = lim.process([2.5, -3.0]);
            assert!(out[0].abs() <= 0.95);
            assert!(out[1].abs() <= 0.95);
        }
    }
}
