use std::f32::consts::{FRAC_1_SQRT_2, PI};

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

    /// 2nd-order unity-magnitude all-pass filter matching LR4 crossover phase response.
    pub fn allpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        f.set_allpass(sample_rate, freq, q);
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

    pub fn set_allpass(&mut self, sample_rate: f32, freq: f32, q: f32) {
        let nyquist = sample_rate * 0.45;
        let clamped_freq = freq.clamp(20.0, nyquist);
        let w0 = 2.0 * PI * clamped_freq / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let a0 = 1.0 + alpha;
        self.b0 = (1.0 - alpha) / a0;
        self.b1 = (-2.0 * cos_w0) / a0;
        self.b2 = (1.0 + alpha) / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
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
        let q = FRAC_1_SQRT_2;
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

/// Pro club LR4 isolator crossover frequencies (`100 Hz / 400 Hz / 3000 Hz`).
pub const ISOLATOR_SUB_HZ: f32 = 100.0;
pub const ISOLATOR_LOW_MID_HZ: f32 = 400.0;
pub const ISOLATOR_MID_HZ: f32 = 3_000.0;

/// Four-band club isolator gains (`0.0` = kill, `1.0` = unity, up to `1.4` = boost).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandGains {
    /// `< 100 Hz`: Sub-bass & kick fundamental (strict single-owner mutex).
    pub sub: f32,
    /// `100–400 Hz`: Kick punch, bassline harmonics & low-mid warmth.
    pub low_mid: f32,
    /// `400–3000 Hz`: Acid 303 resonance, vocals, synths & snare body.
    pub mid: f32,
    /// `> 3000 Hz`: Hi-hats, rides, percussion air & trance shimmer.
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

/// Phase-compensated 4-band LR4 (`100 / 400 / 3000 Hz`) club isolator with click-free smoothing.
///
/// Lower bands pass through cascaded 2nd-order all-pass filters matching the upper crossover
/// splits, guaranteeing a flat 0.0 dB unity transfer function and exact phase coherence with
/// [`AllPassPhaseMatcher`].
#[derive(Debug, Clone)]
pub struct FourBandIsolator {
    split_sub: Lr4Split,
    split_low_mid: Lr4Split,
    split_mid: Lr4Split,
    sub_ap_lm: Biquad,
    sub_ap_mid: Biquad,
    lm_ap_mid: Biquad,
    current: BandGains,
    target: BandGains,
    smooth_coeff: f32,
}

impl FourBandIsolator {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            split_sub: Lr4Split::new(sample_rate, ISOLATOR_SUB_HZ),
            split_low_mid: Lr4Split::new(sample_rate, ISOLATOR_LOW_MID_HZ),
            split_mid: Lr4Split::new(sample_rate, ISOLATOR_MID_HZ),
            sub_ap_lm: Biquad::allpass(sample_rate, ISOLATOR_LOW_MID_HZ, FRAC_1_SQRT_2),
            sub_ap_mid: Biquad::allpass(sample_rate, ISOLATOR_MID_HZ, FRAC_1_SQRT_2),
            lm_ap_mid: Biquad::allpass(sample_rate, ISOLATOR_MID_HZ, FRAC_1_SQRT_2),
            current: BandGains::unity(),
            target: BandGains::unity(),
            // ~8 ms smoothing time constant for click-free downbeat bass swaps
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
        self.sub_ap_lm.reset();
        self.sub_ap_mid.reset();
        self.lm_ap_mid.reset();
        self.current = self.target;
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let c = self.smooth_coeff;
        self.current.sub += (self.target.sub - self.current.sub) * c;
        self.current.low_mid += (self.target.low_mid - self.current.low_mid) * c;
        self.current.mid += (self.target.mid - self.current.mid) * c;
        self.current.high += (self.target.high - self.current.high) * c;

        let (sub_raw, above_sub) = self.split_sub.split(input);
        let (lm_raw, above_lm) = self.split_low_mid.split(above_sub);
        let (mid, high) = self.split_mid.split(above_lm);

        let sub = self.sub_ap_mid.process(self.sub_ap_lm.process(sub_raw));
        let low_mid = self.lm_ap_mid.process(lm_raw);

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

/// Cascaded 2nd-order all-pass network matching [`FourBandIsolator`]'s exact phase response
/// (`100 Hz + 400 Hz + 3000 Hz`) so bypassed vocal stems re-sum with zero comb filtering.
#[derive(Debug, Clone)]
pub struct AllPassPhaseMatcher {
    ap_sub: Biquad,
    ap_lm: Biquad,
    ap_mid: Biquad,
}

impl AllPassPhaseMatcher {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            ap_sub: Biquad::allpass(sample_rate, ISOLATOR_SUB_HZ, FRAC_1_SQRT_2),
            ap_lm: Biquad::allpass(sample_rate, ISOLATOR_LOW_MID_HZ, FRAC_1_SQRT_2),
            ap_mid: Biquad::allpass(sample_rate, ISOLATOR_MID_HZ, FRAC_1_SQRT_2),
        }
    }

    pub fn reset(&mut self) {
        self.ap_sub.reset();
        self.ap_lm.reset();
        self.ap_mid.reset();
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let s1 = self.ap_sub.process(input);
        let s2 = self.ap_lm.process(s1);
        self.ap_mid.process(s2)
    }
}

/// Elliptical LR4 master sub-bass mono-maker (`< cutoff_hz` summed strictly to mono,
/// `>= cutoff_hz` stereo untouched) guaranteeing phase-coherent club sub playback.
#[derive(Debug, Clone)]
pub struct SubBassMonoMaker {
    sample_rate: f32,
    cutoff_hz: f32,
    split: Lr4Split,
}

impl SubBassMonoMaker {
    pub fn new(sample_rate: f32, cutoff_hz: f32) -> Self {
        let c = cutoff_hz.clamp(0.0, 180.0);
        Self {
            sample_rate,
            cutoff_hz: c,
            split: Lr4Split::new(sample_rate, c.max(40.0)),
        }
    }

    pub fn set_cutoff(&mut self, cutoff_hz: f32) {
        let c = cutoff_hz.clamp(0.0, 180.0);
        if (c - self.cutoff_hz).abs() > 1.0 {
            self.cutoff_hz = c;
            if c >= 40.0 {
                self.split = Lr4Split::new(self.sample_rate, c);
            }
        }
    }

    pub fn reset(&mut self) {
        self.split.reset();
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        if self.cutoff_hz < 40.0 {
            return input;
        }
        let (low, high) = self.split.split(input);
        let mono_low = 0.5 * (low[0] + low[1]);
        [mono_low + high[0], mono_low + high[1]]
    }
}

/// Smoothly modulated `220 Hz` low-mid scoop preventing mud buildup during dual-deck transitions.
#[derive(Debug, Clone)]
pub struct LowMidMudScoop {
    sample_rate: f32,
    current_db: f32,
    target_db: f32,
    last_coeff_db: f32,
    smooth: f32,
    counter: u8,
    eq: Biquad,
}

impl LowMidMudScoop {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            current_db: 0.0,
            target_db: 0.0,
            last_coeff_db: 0.0,
            smooth: 1.0 - (-1.0 / (0.045 * sample_rate)).exp(),
            counter: 0,
            eq: Biquad::peaking_eq(sample_rate, 220.0, 1.0, 0.0),
        }
    }

    pub fn set_gain_db(&mut self, db: f32) {
        self.target_db = db.clamp(-6.0, 0.0);
    }

    pub fn reset(&mut self) {
        self.current_db = 0.0;
        self.target_db = 0.0;
        self.last_coeff_db = 0.0;
        self.eq.set_peaking_eq(self.sample_rate, 220.0, 1.0, 0.0);
        self.eq.reset();
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.current_db += (self.target_db - self.current_db) * self.smooth;
        if self.current_db.abs() < 0.02 && self.target_db.abs() < 0.02 {
            return input;
        }
        self.counter = self.counter.wrapping_add(1);
        if self.counter & 31 == 0 && (self.current_db - self.last_coeff_db).abs() > 0.05 {
            self.last_coeff_db = self.current_db;
            self.eq
                .set_peaking_eq(self.sample_rate, 220.0, 1.0, self.current_db);
        }
        self.eq.process(input)
    }
}

/// Smooth musical bipolar DJ filter (`-1.0` = deep LPF, `0.0` = clean bypass, `+1.0` = airy HPF).
///
/// Uses controlled club resonance (`Q = 0.85`) and smooth per-sample knob chasing so sweeps
/// sound analog and transparent without zipper clicks.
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

/// Tempo-locked stereo ping-pong dub delay with warm `320–3500 Hz` feedback damping.
///
/// Locks tap length during active tails so BPM shifts never cause metallic Doppler scraping.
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
            feedback: 0.44,
            send: 0.0,
            target_send: 0.0,
            send_smooth: 1.0 - (-1.0 / (0.015 * sample_rate)).exp(),
            damp_hp: Biquad::highpass(sample_rate, 320.0, FRAC_1_SQRT_2),
            damp_lp: Biquad::lowpass(sample_rate, 3_500.0, FRAC_1_SQRT_2),
        }
    }

    fn bpm_to_samples(&self, bpm: f32) -> usize {
        let clamped_bpm = bpm.clamp(60.0, 200.0);
        let delay_secs = (60.0 / clamped_bpm) * 0.75;
        let samples = (delay_secs * self.sample_rate) as usize;
        samples.clamp(64, self.buf_l.len().saturating_sub(2))
    }

    /// Locks the delay tap time to a constant BPM for zipper-free transition echo tails.
    pub fn lock_bpm(&mut self, bpm: f32) {
        self.locked_bpm = Some(bpm);
        self.delay_samples = self.bpm_to_samples(bpm);
    }

    pub fn unlock_bpm(&mut self) {
        self.locked_bpm = None;
    }

    /// Syncs delay time to dotted-eighth (3/4 beat) when unlocked and silent.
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
        self.feedback = feedback.clamp(0.0, 0.70);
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

        self.buf_l[self.write_idx] = input[0] * self.send + filtered[1] * self.feedback;
        self.buf_r[self.write_idx] = input[1] * self.send + filtered[0] * self.feedback;
        self.write_idx = (self.write_idx + 1) % len;

        [input[0] + filtered[0] * 0.62, input[1] + filtered[1] * 0.62]
    }
}

/// Transparent VCA-style club mixbus glue compressor with `135 Hz` sidechain HPF
/// so deep club kicks never pump the midrange or vocals.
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
            sc_hp: Biquad::highpass(sample_rate, 135.0, FRAC_1_SQRT_2),
            env: 0.0,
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

        let threshold = 0.48_f32;
        let comp_gain = if self.env > threshold {
            let over_db = 20.0 * (self.env / threshold).log10();
            let gr_db = over_db * (1.0 - 1.0 / 1.75);
            10.0_f32.powf(-gr_db / 20.0)
        } else {
            1.0
        };
        let g = comp_gain * 1.04;
        [input[0] * g, input[1] * g]
    }
}

/// Transparent soft-knee master peak limiter (`-0.5 dBFS` ceiling).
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
            knee_start: 0.85,
        }
    }

    #[inline]
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let peak = input[0].abs().max(input[1].abs());
        let desired_gain = if peak > self.ceiling {
            self.ceiling / peak
        } else if peak > self.knee_start {
            let span = (self.ceiling - self.knee_start).max(1e-4);
            let t = (peak - self.knee_start) / span;
            let target_peak = self.knee_start + span * (t - 0.18 * t * t);
            (target_peak / peak).min(1.0)
        } else {
            1.0
        };

        if desired_gain < self.gain {
            self.gain = desired_gain;
        } else {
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
    fn isolator_unity_matches_allpass_phase_matcher_without_comb_filtering() {
        let sr = 44_100.0_f32;
        let mut iso = FourBandIsolator::new(sr);
        let mut ap = AllPassPhaseMatcher::new(sr);

        let mut max_diff = 0.0_f32;
        for i in 0..4096 {
            let t = i as f32 / sr;
            let x = 0.35 * (2.0 * PI * 90.0 * t).sin()
                + 0.35 * (2.0 * PI * 400.0 * t).sin()
                + 0.25 * (2.0 * PI * 3_000.0 * t).sin();
            let y_iso = iso.process([x, x]);
            let y_ap = ap.process([x, x]);
            if i > 256 {
                max_diff = max_diff.max((y_iso[0] - y_ap[0]).abs());
            }
        }
        assert!(
            max_diff < 2e-3,
            "isolator unity and all-pass matcher must stay phase-locked, max_diff={max_diff}"
        );
    }

    #[test]
    fn sub_mono_maker_collapses_stereo_sub_to_mono_while_preserving_highs() {
        let sr = 44_100.0_f32;
        let mut mono = SubBassMonoMaker::new(sr, 120.0);
        let mut low_diff_sq = 0.0_f32;
        let mut high_diff_sq = 0.0_f32;
        for i in 0..4096 {
            let t = i as f32 / sr;
            // Pure hard-panned 60 Hz sub (L only)
            let sub_out = mono.process([(2.0 * PI * 60.0 * t).sin(), 0.0]);
            if i > 1024 {
                low_diff_sq += (sub_out[0] - sub_out[1]).powi(2);
            }
        }
        mono.reset();
        for i in 0..4096 {
            let t = i as f32 / sr;
            // Pure hard-panned 2000 Hz stereo lead (L only)
            let hi_out = mono.process([(2.0 * PI * 2_000.0 * t).sin(), 0.0]);
            if i > 1024 {
                high_diff_sq += (hi_out[0] - hi_out[1]).powi(2);
            }
        }
        assert!(
            low_diff_sq / 3072.0 < 0.01,
            "60 Hz stereo sub must collapse cleanly to mono"
        );
        assert!(
            high_diff_sq / 3072.0 > 0.35,
            "2000 Hz stereo image must remain wide"
        );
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
