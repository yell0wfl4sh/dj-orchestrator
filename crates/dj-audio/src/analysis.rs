use std::f32::consts::PI;

use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};
use dj_core::transition::AcousticSummary;

use crate::dsp::Biquad;
use crate::AudioBuffer;

/// Full DSP analysis of an audio track used for beat-locked mixing, vocal pacing,
/// structural cueing, low-end hygiene, and deterministic transition routing.
#[derive(Debug, Clone)]
pub struct TrackAnalysis {
    pub bpm: f32,
    pub first_beat_secs: f64,
    /// Exact tracked bar downbeat timestamps (seconds) for zero-drift `bar_index_at`.
    pub bar_times: Vec<f64>,
    pub key: CamelotKey,
    /// Normalized 12-pitch-class harmonic fingerprint (`C..B`) for seamless tonal continuity.
    pub chroma: [f32; 12],
    /// Normalized vocal prominence (`0.0` = instrumental club tool, `1.0` = vocal-heavy).
    pub vocal_density: f32,
    /// Native `<180 Hz` kick punch strength (`0.0..=1.0`).
    pub kick_dominance: f32,
    /// Spectral balance between sub (`20–120 Hz`) and midrange (`500–2000 Hz`) in dB.
    pub sub_to_mid_db: f32,
    /// Stereo correlation below `120 Hz` (`-1.0..=1.0`, `>= 0.95` = tight mono sub).
    pub low_mono_corr: f32,
    /// Consistency of quarter-note 4/4 kick energy (`0.0` = broken/beatless, `1.0` = locked 4x4).
    pub four_on_floor_score: f32,
    /// Harmonic density/concentration (`0.0` = percussive/atonal, `1.0` = dense chordal/melodic).
    pub harmonic_rigidity: f32,
    /// Offbeat-to-onbeat `<120 Hz` sub sustain ratio (`0.0..=1.0`, high = rolling warehouse rumble).
    pub sub_rumble_ratio: f32,
    pub energy: f32,
    pub rms_db: f32,
    /// Linear gain multiplier normalizing active body loudness to `-11.5 dBFS` K-weighted target.
    pub auto_gain: f32,
    /// Bar-aligned optimal entry point skipping dead or beatless intros.
    pub pick_in_secs: f64,
    /// Bar-aligned main high-impact drop / phrase arrival.
    pub drop_secs: f64,
    /// Bar-aligned clean exit phrase boundary.
    pub mix_out_secs: f64,
    /// Bar-aligned start of the cleanest vocal-free 2-bar rhythmic loop.
    pub clean_loop_secs: f64,
    /// Normalized per-bar vocal intensity (`0.0..=1.0`).
    pub bar_vocal_level: Vec<f32>,
    /// Normalized per-bar native kick strength (`0.0..=1.0`).
    pub bar_kick_level: Vec<f32>,
    /// Per-bar vocal chorus mask (`true` while a sustained chorus phrase is active).
    pub bar_is_chorus: Vec<bool>,
    pub cues: Vec<CuePoint>,
}

/// Auxiliary club acoustic telemetry computed from stereo PCM.
#[derive(Debug, Clone, Copy)]
pub struct ClubTelemetry {
    pub sub_to_mid_db: f32,
    pub low_mono_corr: f32,
    pub four_on_floor_score: f32,
    pub harmonic_rigidity: f32,
    pub sub_rumble_ratio: f32,
}

impl TrackAnalysis {
    /// Zero-drift bar index lookup using persisted `bar_times` binary search when available.
    pub fn bar_index_at(&self, pos_secs: f64) -> usize {
        if !self.bar_times.is_empty() {
            return self
                .bar_times
                .partition_point(|&t| t <= pos_secs + 1e-4)
                .saturating_sub(1);
        }
        let bar_secs = (60.0 / f64::from(self.bpm.max(60.0))) * 4.0;
        ((pos_secs - self.first_beat_secs) / bar_secs)
            .floor()
            .max(0.0) as usize
    }

    /// Returns `true` if `pos_secs` falls inside an active sustained vocal chorus block.
    pub fn is_in_chorus(&self, pos_secs: f64) -> bool {
        let idx = self.bar_index_at(pos_secs);
        self.bar_is_chorus.get(idx).copied().unwrap_or(false)
    }

    /// Returns `true` if vocals are actively singing at `pos_secs`.
    pub fn is_vocal_active(&self, pos_secs: f64) -> bool {
        let idx = self.bar_index_at(pos_secs);
        let level = self.bar_vocal_level.get(idx).copied().unwrap_or(0.0);
        level >= 0.25
    }

    /// Returns the bar-level vocal energy (`0.0..=1.0`) at `pos_secs`.
    pub fn vocal_level_at(&self, pos_secs: f64) -> f32 {
        let idx = self.bar_index_at(pos_secs);
        self.bar_vocal_level.get(idx).copied().unwrap_or(0.0)
    }

    /// Returns `true` if `pos_secs` is a clean instrumental groove bar safe to loop.
    pub fn is_clean_instrumental_bar(&self, pos_secs: f64) -> bool {
        let idx = self.bar_index_at(pos_secs);
        let level = self.bar_vocal_level.get(idx).copied().unwrap_or(0.5);
        level < 0.25
    }

    /// Returns the track's native kick punch strength (`0.0..=1.0`) at `pos_secs`.
    pub fn native_kick_at(&self, pos_secs: f64) -> f32 {
        let idx = self.bar_index_at(pos_secs);
        self.bar_kick_level
            .get(idx)
            .copied()
            .unwrap_or(self.kick_dominance)
    }

    /// Returns `true` during the final bar directly before the track's main Drop.
    pub fn is_pre_drop_tension_bar(&self, pos_secs: f64) -> bool {
        let bar_secs = (60.0 / f64::from(self.bpm.max(60.0))) * 4.0;
        let dist = self.drop_secs - pos_secs;
        self.drop_secs > self.first_beat_secs + bar_secs * 2.0 && dist > 0.05 && dist <= bar_secs
    }

    /// Converts analysis telemetry into a compact [`AcousticSummary`] for `dj-core` routing.
    pub fn acoustic_summary(&self, tempo_jitter_ms: f32) -> AcousticSummary {
        AcousticSummary {
            bpm: self.bpm,
            key: self.key,
            energy: self.energy,
            vocal_density: self.vocal_density,
            kick_dominance: self.kick_dominance,
            sub_to_mid_db: self.sub_to_mid_db,
            four_on_floor_score: self.four_on_floor_score,
            harmonic_rigidity: self.harmonic_rigidity,
            sub_rumble_ratio: self.sub_rumble_ratio,
            tempo_jitter_ms,
        }
    }

    pub fn into_metadata(
        &self,
        id: impl Into<String>,
        title: impl Into<String>,
        artist: impl Into<String>,
        uri: impl Into<String>,
        duration_secs: f64,
    ) -> TrackMetadata {
        TrackMetadata {
            id: TrackId::new(id),
            title: title.into(),
            artist: artist.into(),
            bpm: self.bpm,
            key: self.key,
            energy: self.energy,
            duration_secs,
            uri: uri.into(),
            cues: self.cues.clone(),
        }
    }
}

/// Cosine similarity (`0.0..=1.0`) between two tracks' normalized 12-bin harmonic chroma fingerprints.
pub fn chroma_similarity(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for i in 0..12 {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    let denom = (na * nb).sqrt();
    if denom < 1e-6 {
        0.5
    } else {
        (dot / denom).clamp(0.0, 1.0)
    }
}

/// Maps a Camelot key (`1A..12B`) to a fundamental bass frequency (Hz, octave 2: `65–125 Hz`).
pub fn camelot_root_hz(key: CamelotKey) -> f32 {
    const MAJOR_PC: [u8; 12] = [11, 6, 1, 8, 3, 10, 5, 0, 7, 2, 9, 4];
    const MINOR_PC: [u8; 12] = [8, 3, 10, 5, 0, 7, 2, 9, 4, 11, 6, 1];
    let idx = (key.number.saturating_sub(1) as usize).min(11);
    let pc = match key.mode {
        CamelotMode::B => MAJOR_PC[idx],
        CamelotMode::A => MINOR_PC[idx],
    };
    let midi = 36 + i32::from(pc);
    440.0 * 2.0_f32.powf((midi - 69) as f32 / 12.0)
}

/// Unified active-body K-weighted loudness gain targeting `-11.5 dBFS` with `p99 <= 0.88` peak cap.
///
/// Used consistently across both pure-Rust stereo analysis and Demucs 4-stem loading so every
/// track sits at uniform perceived club loudness without sudden level jumps.
pub fn compute_unified_loudness_gain(
    buffer: &AudioBuffer,
    pick_in_secs: f64,
    mix_out_secs: f64,
) -> (f32, f32) {
    if buffer.frames.is_empty() || buffer.sample_rate == 0 {
        return (-14.0, 1.0);
    }
    let sr_f = buffer.sample_rate as f32;
    let sr = f64::from(buffer.sample_rate);
    let mut s0 = (pick_in_secs.max(0.0) * sr) as usize;
    let mut s1 = (mix_out_secs.max(0.0) * sr) as usize;
    s0 = s0.min(buffer.frames.len());
    s1 = s1.min(buffer.frames.len());
    if s1 <= s0 + (buffer.sample_rate as usize * 6) {
        s0 = 0;
        s1 = buffer.frames.len();
    }

    let slice = &buffer.frames[s0..s1];
    // Simple ITU-R BS.1770-inspired K-weighting front-end: 38 Hz HPF + gentle 2.5 kHz presence shelf
    let mut hp = Biquad::highpass(sr_f, 38.0, 0.5);
    let mut k_pres = Biquad::peaking_eq(sr_f, 2_500.0, 0.65, 3.0);

    let mut sum_sq = 0.0_f64;
    let mut peaks = Vec::with_capacity(slice.len() / 16 + 1);
    for (idx, &frame) in slice.iter().enumerate() {
        let w = k_pres.process(hp.process(frame));
        let m = 0.5 * (f64::from(w[0]) + f64::from(w[1]));
        sum_sq += m * m;
        if idx % 16 == 0 {
            peaks.push(frame[0].abs().max(frame[1].abs()));
        }
    }

    let k_rms = (sum_sq / slice.len().max(1) as f64).sqrt().max(1e-6) as f32;
    let rms_db = 20.0 * k_rms.log10();

    // Target -11.5 dBFS (~0.266 linear) so masters sit consistently without limiter pumping
    let target_rms = 0.266_f32;
    let mut gain = (target_rms / k_rms).clamp(0.45, 2.40);

    if !peaks.is_empty() {
        peaks.sort_by(|a, b| a.total_cmp(b));
        let p99 = peaks[(peaks.len() * 99) / 100].max(1e-4);
        let peak_cap = 0.88 / p99;
        gain = gain.min(peak_cap).clamp(0.45, 2.40);
    }

    (rms_db, gain)
}

/// Computes club low-end, stereo-mono, 4x4 groove, harmonic rigidity, and sub-rumble telemetry.
pub fn compute_club_telemetry(
    buffer: &AudioBuffer,
    bpm: f32,
    first_beat_secs: f64,
    chroma: &[f32; 12],
) -> ClubTelemetry {
    if buffer.frames.is_empty() || buffer.sample_rate == 0 {
        return ClubTelemetry {
            sub_to_mid_db: 8.0,
            low_mono_corr: 0.98,
            four_on_floor_score: 0.70,
            harmonic_rigidity: 0.45,
            sub_rumble_ratio: 0.35,
        };
    }

    let sr = buffer.sample_rate as f32;
    // Analyze up to middle 45s of track for fast, representative club telemetry
    let max_samples = (buffer.sample_rate as usize * 45).min(buffer.frames.len());
    let start = if buffer.frames.len() > max_samples {
        (buffer.frames.len() - max_samples) / 2
    } else {
        0
    };
    let slice = &buffer.frames[start..start + max_samples];

    let mut sub_hp = Biquad::highpass(sr, 22.0, 0.707);
    let mut sub_lp = Biquad::lowpass(sr, 120.0, 0.707);
    let mut mid_hp = Biquad::highpass(sr, 500.0, 0.707);
    let mut mid_lp = Biquad::lowpass(sr, 2_000.0, 0.707);

    let mut sub_pow = 0.0_f64;
    let mut mid_pow = 0.0_f64;
    let mut sum_ll = 0.0_f64;
    let mut sum_rr = 0.0_f64;
    let mut sum_lr = 0.0_f64;

    let beat_secs = 60.0 / f64::from(bpm.clamp(70.0, 185.0));
    let start_secs = start as f64 / f64::from(buffer.sample_rate);
    let mut on_beat_sub = 0.0_f64;
    let mut on_beat_n = 0u64;
    let mut off_beat_sub = 0.0_f64;
    let mut off_beat_n = 0u64;
    let mut beat_slot_energy = [0.0_f64; 4];
    let mut beat_slot_n = [0u64; 4];

    for (i, &frame) in slice.iter().enumerate() {
        let sub = sub_lp.process(sub_hp.process(frame));
        let mid = mid_lp.process(mid_hp.process(frame));
        let sm = 0.5 * (f64::from(sub[0]) + f64::from(sub[1]));
        let mm = 0.5 * (f64::from(mid[0]) + f64::from(mid[1]));
        let se = sm * sm;
        sub_pow += se;
        mid_pow += mm * mm;

        let sl = f64::from(sub[0]);
        let sr_s = f64::from(sub[1]);
        sum_ll += sl * sl;
        sum_rr += sr_s * sr_s;
        sum_lr += sl * sr_s;

        if i % 8 == 0 {
            let t = start_secs + (i as f64 / f64::from(buffer.sample_rate));
            let beats = (t - first_beat_secs) / beat_secs;
            let phase = beats.rem_euclid(1.0);
            let slot = beats.floor().rem_euclid(4.0) as usize;
            if phase < 0.25 {
                on_beat_sub += se;
                on_beat_n += 1;
                beat_slot_energy[slot] += se;
                beat_slot_n[slot] += 1;
            } else if (0.35..=0.85).contains(&phase) {
                off_beat_sub += se;
                off_beat_n += 1;
            }
        }
    }

    let sub_to_mid_db = (10.0 * ((sub_pow + 1e-12) / (mid_pow + 1e-12)).log10()) as f32;
    let denom = (sum_ll * sum_rr).sqrt();
    let low_mono_corr = if denom > 1e-12 {
        (sum_lr / denom).clamp(-1.0, 1.0) as f32
    } else {
        1.0
    };

    // Four-on-the-floor score: uniformity of on-beat kick energy across all 4 quarter-note beats
    let mut slot_means = [0.0_f64; 4];
    let mut slot_max = 1e-12_f64;
    for s in 0..4 {
        slot_means[s] = beat_slot_energy[s] / beat_slot_n[s].max(1) as f64;
        slot_max = slot_max.max(slot_means[s]);
    }
    let avg_ratio = slot_means.iter().map(|&v| v / slot_max).sum::<f64>() / 4.0;
    let min_ratio = slot_means
        .iter()
        .map(|&v| v / slot_max)
        .fold(1.0_f64, f64::min);
    let on_mean = on_beat_sub / on_beat_n.max(1) as f64;
    let off_mean = off_beat_sub / off_beat_n.max(1) as f64;
    let pulse_contrast = (on_mean / (on_mean + off_mean + 1e-12)).clamp(0.0, 1.0);
    let four_on_floor_score =
        ((avg_ratio * 0.45 + min_ratio * 0.35 + pulse_contrast * 0.20) as f32).clamp(0.0, 1.0);

    let sub_rumble_ratio = ((off_mean / (on_mean + 1e-12)).sqrt() as f32).clamp(0.0, 1.0);

    // Harmonic rigidity from inverse normalized chroma entropy (peaky chordal chroma -> high rigidity)
    let c_sum: f32 = chroma.iter().map(|&v| v.max(0.0)).sum::<f32>().max(1e-6);
    let mut entropy = 0.0_f32;
    for &v in chroma {
        let p = v.max(0.0) / c_sum;
        if p > 1e-6 {
            entropy -= p * p.ln();
        }
    }
    let norm_entropy = (entropy / 12.0_f32.ln()).clamp(0.0, 1.0);
    let harmonic_rigidity = (1.0 - norm_entropy).powf(0.75).clamp(0.05, 0.98);

    ClubTelemetry {
        sub_to_mid_db: sub_to_mid_db.clamp(-15.0, 28.0),
        low_mono_corr,
        four_on_floor_score,
        harmonic_rigidity,
        sub_rumble_ratio,
    }
}

/// Analyzes BPM, downbeat phase, bar grid, Camelot key, chroma fingerprint, vocal density,
/// club telemetry, unified loudness gain, and structural cues directly from PCM.
pub fn analyze_buffer(buffer: &AudioBuffer) -> TrackAnalysis {
    if buffer.frames.is_empty() || buffer.sample_rate == 0 {
        return TrackAnalysis {
            bpm: 132.0,
            first_beat_secs: 0.0,
            bar_times: Vec::new(),
            key: CamelotKey::new(8, CamelotMode::A).expect("valid key"),
            chroma: [1.0 / 12.0; 12],
            vocal_density: 0.2,
            kick_dominance: 0.6,
            sub_to_mid_db: 8.0,
            low_mono_corr: 0.98,
            four_on_floor_score: 0.75,
            harmonic_rigidity: 0.45,
            sub_rumble_ratio: 0.35,
            energy: 0.6,
            rms_db: -12.0,
            auto_gain: 1.0,
            pick_in_secs: 0.0,
            drop_secs: 0.0,
            mix_out_secs: 0.0,
            clean_loop_secs: 0.0,
            bar_vocal_level: Vec::new(),
            bar_kick_level: Vec::new(),
            bar_is_chorus: Vec::new(),
            cues: Vec::new(),
        };
    }

    let sr = buffer.sample_rate as f32;
    let duration_secs = buffer.duration_secs();

    let mut low_lp = Biquad::lowpass(sr, 160.0, 0.8);
    let mut snare_hp = Biquad::highpass(sr, 220.0, 0.707);
    let mut snare_lp = Biquad::lowpass(sr, 2_400.0, 0.707);
    let mut vocal_hp = Biquad::highpass(sr, 450.0, 0.707);
    let mut vocal_lp = Biquad::lowpass(sr, 3_200.0, 0.707);

    let hop = 512usize;
    let num_frames = buffer.frames.len() / hop;
    let mut kick_env = Vec::with_capacity(num_frames);
    let mut snare_env = Vec::with_capacity(num_frames);
    let mut vocal_env = Vec::with_capacity(num_frames);
    let mut full_env = Vec::with_capacity(num_frames);

    for chunk in buffer.frames.chunks_exact(hop) {
        let mut kick_e = 0.0_f32;
        let mut snare_e = 0.0_f32;
        let mut vocal_e = 0.0_f32;
        let mut full_e = 0.0_f32;
        for &frame in chunk {
            let mono = (frame[0] + frame[1]) * 0.5;
            full_e += mono * mono;

            let low = low_lp.process(frame);
            let low_m = (low[0] + low[1]) * 0.5;
            kick_e += low_m * low_m;

            let sn = snare_lp.process(snare_hp.process(frame));
            let sn_m = (sn[0] + sn[1]) * 0.5;
            snare_e += sn_m * sn_m;

            let voc = vocal_lp.process(vocal_hp.process(frame));
            let voc_m = (voc[0] + voc[1]) * 0.5;
            vocal_e += voc_m * voc_m;
        }
        kick_env.push((kick_e / hop as f32).sqrt());
        snare_env.push((snare_e / hop as f32).sqrt());
        vocal_env.push((vocal_e / hop as f32).sqrt());
        full_env.push((full_e / hop as f32).sqrt());
    }

    let vocal_density = estimate_vocal_density(&vocal_env, &kick_env, &full_env);
    let mean_kick_e = if kick_env.is_empty() {
        0.0
    } else {
        kick_env.iter().sum::<f32>() / kick_env.len() as f32
    };
    let mean_full_e = if full_env.is_empty() {
        1e-5
    } else {
        (full_env.iter().sum::<f32>() / full_env.len() as f32).max(1e-5)
    };
    let kick_dominance = ((mean_kick_e / mean_full_e) * 1.45).clamp(0.10, 0.98);

    // Kick + backbeat snare onset fusion
    let mut onset = Vec::with_capacity(kick_env.len());
    onset.push(0.0_f32);
    for i in 1..kick_env.len() {
        let dk = (kick_env[i] - kick_env[i - 1]).max(0.0);
        let ds = (snare_env[i] - snare_env[i - 1]).max(0.0);
        let df = (full_env[i] - full_env[i - 1]).max(0.0);
        onset.push(dk * 2.2 + ds * 0.65 + df * 0.45);
    }

    let env_rate = sr / hop as f32;
    let bpm = estimate_bpm(&onset, env_rate);
    let first_beat_secs = estimate_first_beat(&onset, env_rate, bpm);
    let (key, chroma) = estimate_key_and_chroma(buffer);

    let structure = detect_structural_cues(
        &kick_env,
        &full_env,
        &vocal_env,
        env_rate,
        bpm,
        first_beat_secs,
        duration_secs,
        vocal_density,
    );

    let (rms_db, auto_gain) =
        compute_unified_loudness_gain(buffer, structure.pick_in_secs, structure.mix_out_secs);
    let telemetry = compute_club_telemetry(buffer, bpm, first_beat_secs, &chroma);

    let loudness_norm = ((rms_db + 26.0) / 18.0).clamp(0.0, 1.0);
    let tempo_norm = ((bpm - 95.0) / 55.0).clamp(0.0, 1.0);
    let mean_onset = if onset.is_empty() {
        0.0
    } else {
        onset.iter().sum::<f32>() / onset.len() as f32
    };
    let punch_norm = (mean_onset / (mean_full_e * 0.35).max(1e-4)).clamp(0.0, 1.0);
    let energy = (loudness_norm * 0.45 + tempo_norm * 0.35 + punch_norm * 0.20).clamp(0.15, 0.98);

    TrackAnalysis {
        bpm,
        first_beat_secs,
        bar_times: structure.bar_times,
        key,
        chroma,
        vocal_density,
        kick_dominance,
        sub_to_mid_db: telemetry.sub_to_mid_db,
        low_mono_corr: telemetry.low_mono_corr,
        four_on_floor_score: telemetry.four_on_floor_score,
        harmonic_rigidity: telemetry.harmonic_rigidity,
        sub_rumble_ratio: telemetry.sub_rumble_ratio,
        energy,
        rms_db,
        auto_gain,
        pick_in_secs: structure.pick_in_secs,
        drop_secs: structure.drop_secs,
        mix_out_secs: structure.mix_out_secs,
        clean_loop_secs: structure.clean_loop_secs,
        bar_vocal_level: structure.bar_vocal_level,
        bar_kick_level: structure.bar_kick_level,
        bar_is_chorus: structure.bar_is_chorus,
        cues: structure.cues,
    }
}

fn estimate_vocal_density(vocal_env: &[f32], kick_env: &[f32], full_env: &[f32]) -> f32 {
    if vocal_env.len() < 16 {
        return 0.25;
    }
    let mean_voc = vocal_env.iter().sum::<f32>() / vocal_env.len() as f32;
    let mean_kick = kick_env.iter().sum::<f32>() / kick_env.len() as f32;
    let mean_full = (full_env.iter().sum::<f32>() / full_env.len() as f32).max(1e-5);

    let mid_share = (mean_voc / mean_full).clamp(0.0, 1.0);
    let voc_over_kick = (mean_voc / (mean_voc + mean_kick * 1.25 + 1e-5)).clamp(0.0, 1.0);
    let active_frac =
        vocal_env.iter().filter(|&&v| v > mean_voc * 0.65).count() as f32 / vocal_env.len() as f32;

    ((mid_share * 0.40 + voc_over_kick * 0.40 + active_frac * 0.20) * 1.05).clamp(0.05, 0.96)
}

/// Estimates BPM over `[70, 185] BPM` via precomputed onset autocorrelation with
/// fractional-lag interpolation (eliminating `hop=512` integer-lag quantization).
fn estimate_bpm(onset: &[f32], env_rate: f32) -> f32 {
    if onset.len() < 128 {
        return 132.0;
    }

    let max_samples = (env_rate * 60.0) as usize;
    let start = if onset.len() > max_samples {
        (onset.len() - max_samples) / 2
    } else {
        0
    };
    let end = (start + max_samples).min(onset.len());
    let slice = &onset[start..end];

    let min_bpm = 70.0_f32;
    let max_bpm = 185.0_f32;
    let max_lag = ((env_rate * 60.0 / min_bpm) * 4.0).ceil() as usize + 4;
    let max_lag = max_lag.min(slice.len().saturating_sub(2));
    if max_lag < 16 {
        return 132.0;
    }

    // Precompute normalized lag autocorrelation once: O(N * max_lag) -> ~2 ms on 60s track
    let mut ac = vec![0.0_f32; max_lag + 1];
    for (lag, slot) in ac.iter_mut().enumerate().skip(1) {
        let count = slice.len() - lag;
        let mut sum = 0.0_f32;
        for i in 0..count {
            sum += slice[i] * slice[i + lag];
        }
        *slot = sum / count.max(1) as f32;
    }

    let sample_ac = |lag_f: f32| -> f32 {
        let i0 = lag_f.floor() as usize;
        if i0 < 1 || i0 + 1 >= ac.len() {
            return 0.0;
        }
        let frac = lag_f - i0 as f32;
        ac[i0] * (1.0 - frac) + ac[i0 + 1] * frac
    };

    let step = 0.25_f32;
    let num_bins = ((max_bpm - min_bpm) / step) as usize + 1;
    let mut scores = vec![0.0_f32; num_bins];
    let mut best_bin = 0usize;
    let mut best_score = -1.0_f32;

    for (bin, slot) in scores.iter_mut().enumerate() {
        let bpm = min_bpm + bin as f32 * step;
        let lag = env_rate * 60.0 / bpm;
        if lag < 4.0 || (lag * 4.0) as usize + 2 >= ac.len() {
            continue;
        }
        // Weight 1-beat, 2-beat, and 4-beat lags using linear lag interpolation
        let corr =
            sample_ac(lag) * 0.50 + sample_ac(lag * 2.0) * 0.30 + sample_ac(lag * 4.0) * 0.20;
        let prior = 1.0 + 0.08 * (-((bpm - 134.0) / 36.0).powi(2)).exp();
        let score = corr * prior;
        *slot = score;
        if score > best_score {
            best_score = score;
            best_bin = bin;
        }
    }

    // Disambiguate 3:2 and 4:3 subharmonic traps (e.g. 95 BPM detected on 142.5 BPM)
    let raw_best_bpm = min_bpm + best_bin as f32 * step;
    if (80.0..=112.0).contains(&raw_best_bpm) {
        for mult in [1.5_f32, 4.0 / 3.0] {
            let target = raw_best_bpm * mult;
            if target <= max_bpm {
                let idx = ((target - min_bpm) / step).round() as usize;
                let lo = idx.saturating_sub(4);
                let hi = (idx + 4).min(num_bins - 1);
                if let Some((cand_bin, &cand_score)) = scores[lo..=hi]
                    .iter()
                    .enumerate()
                    .map(|(off, s)| (lo + off, s))
                    .max_by(|a, b| a.1.total_cmp(b.1))
                {
                    if cand_score >= best_score * 0.78 {
                        best_bin = cand_bin;
                        best_score = cand_score;
                    }
                }
            }
        }
    }

    // Parabolic refinement around `best_bin`
    let mut refined_bpm = min_bpm + best_bin as f32 * step;
    if best_bin > 0 && best_bin + 1 < num_bins {
        let y0 = scores[best_bin - 1];
        let y1 = scores[best_bin];
        let y2 = scores[best_bin + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-12 {
            let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            refined_bpm += delta * step;
        }
    }

    if refined_bpm < 82.0 && refined_bpm * 2.0 <= 178.0 {
        refined_bpm * 2.0
    } else if refined_bpm > 176.0 {
        refined_bpm * 0.5
    } else {
        refined_bpm
    }
}

fn estimate_first_beat(onset: &[f32], env_rate: f32, bpm: f32) -> f64 {
    if onset.len() < 32 || bpm <= 0.0 {
        return 0.0;
    }
    let beat_period = f64::from(env_rate) * 60.0 / f64::from(bpm);
    let steps = (beat_period.round() as usize).clamp(4, 256);

    let mut best_phase = 0.0_f64;
    let mut best_energy = -1.0_f32;

    for s in 0..steps {
        let phase = (s as f64 / steps as f64) * beat_period;
        let mut energy = 0.0_f32;
        let mut pos = phase;
        let mut beats = 0usize;
        while (pos as usize) < onset.len() && beats < 256 {
            let idx = pos.round() as usize;
            if idx < onset.len() {
                energy += onset[idx];
            }
            pos += beat_period;
            beats += 1;
        }
        if energy > best_energy {
            best_energy = energy;
            best_phase = phase;
        }
    }

    best_phase / f64::from(env_rate)
}

fn estimate_key_and_chroma(buffer: &AudioBuffer) -> (CamelotKey, [f32; 12]) {
    let sr = buffer.sample_rate as f32;
    let mut chroma_raw = [0.0_f64; 12];

    let max_samples = (buffer.sample_rate as usize * 24).min(buffer.frames.len());
    let start = if buffer.frames.len() > max_samples {
        (buffer.frames.len() - max_samples) / 2
    } else {
        0
    };
    let slice = &buffer.frames[start..start + max_samples];
    let window = 4096usize;
    let step = 8192usize;

    let mut pos = 0usize;
    while pos + window <= slice.len() {
        for (pc, bin) in chroma_raw.iter_mut().enumerate() {
            let mut pc_energy = 0.0_f64;
            for octave in 2..=4 {
                let midi = (octave + 1) * 12 + pc as i32;
                let freq = 440.0 * 2.0_f32.powf((midi - 69) as f32 / 12.0);
                pc_energy += goertzel_power(&slice[pos..pos + window], sr, freq);
            }
            *bin += pc_energy;
        }
        pos += step;
    }

    const MAJOR_PROFILE: [f64; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MINOR_PROFILE: [f64; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];
    const MAJOR_CAMELOT: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
    const MINOR_CAMELOT: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];

    let mut best_corr = f64::NEG_INFINITY;
    let mut best_key = CamelotKey::new(8, CamelotMode::A).expect("valid key");

    for root in 0..12 {
        let maj_corr = pearson_rotated(&chroma_raw, &MAJOR_PROFILE, root);
        if maj_corr > best_corr {
            best_corr = maj_corr;
            best_key = CamelotKey::new(MAJOR_CAMELOT[root], CamelotMode::B).expect("valid key");
        }
        let min_corr = pearson_rotated(&chroma_raw, &MINOR_PROFILE, root);
        if min_corr > best_corr {
            best_corr = min_corr;
            best_key = CamelotKey::new(MINOR_CAMELOT[root], CamelotMode::A).expect("valid key");
        }
    }

    let norm = chroma_raw
        .iter()
        .map(|&v| v * v)
        .sum::<f64>()
        .sqrt()
        .max(1e-9);
    let mut chroma_norm = [0.0_f32; 12];
    for i in 0..12 {
        chroma_norm[i] = (chroma_raw[i] / norm) as f32;
    }

    (best_key, chroma_norm)
}

fn goertzel_power(frames: &[[f32; 2]], sample_rate: f32, target_freq: f32) -> f64 {
    let w = 2.0 * PI * target_freq / sample_rate;
    let coeff = 2.0 * w.cos() as f64;
    let mut s1 = 0.0_f64;
    let mut s2 = 0.0_f64;
    for &f in frames {
        let x = f64::from(f[0] + f[1]) * 0.5;
        let s0 = x + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0)
}

fn pearson_rotated(chroma: &[f64; 12], profile: &[f64; 12], root: usize) -> f64 {
    let mut sum_x = 0.0;
    let mut sum_y = 0.0;
    for i in 0..12 {
        sum_x += chroma[(i + root) % 12];
        sum_y += profile[i];
    }
    let mean_x = sum_x / 12.0;
    let mean_y = sum_y / 12.0;

    let mut num = 0.0;
    let mut den_x = 0.0;
    let mut den_y = 0.0;
    for i in 0..12 {
        let dx = chroma[(i + root) % 12] - mean_x;
        let dy = profile[i] - mean_y;
        num += dx * dy;
        den_x += dx * dx;
        den_y += dy * dy;
    }
    let denom = (den_x * den_y).sqrt();
    if denom < 1e-12 {
        0.0
    } else {
        num / denom
    }
}

struct TrackStructure {
    bar_times: Vec<f64>,
    pick_in_secs: f64,
    drop_secs: f64,
    mix_out_secs: f64,
    clean_loop_secs: f64,
    bar_vocal_level: Vec<f32>,
    bar_kick_level: Vec<f32>,
    bar_is_chorus: Vec<bool>,
    cues: Vec<CuePoint>,
}

#[allow(clippy::too_many_arguments)]
fn detect_structural_cues(
    kick_env: &[f32],
    full_env: &[f32],
    vocal_env: &[f32],
    env_rate: f32,
    bpm: f32,
    first_beat_secs: f64,
    duration_secs: f64,
    vocal_density: f32,
) -> TrackStructure {
    if full_env.is_empty() || duration_secs < 12.0 {
        let cues = vec![CuePoint::new("Intro", CueKind::Intro, first_beat_secs)];
        return TrackStructure {
            bar_times: vec![first_beat_secs],
            pick_in_secs: first_beat_secs,
            drop_secs: first_beat_secs,
            mix_out_secs: (duration_secs * 0.65).max(0.0),
            clean_loop_secs: first_beat_secs,
            bar_vocal_level: Vec::new(),
            bar_kick_level: Vec::new(),
            bar_is_chorus: Vec::new(),
            cues,
        };
    }

    let beat_secs = 60.0 / f64::from(bpm.max(60.0));
    let bar_secs = beat_secs * 4.0;
    let bar_env_len = (bar_secs * f64::from(env_rate)).round().max(4.0) as usize;
    let first_bar_idx = (first_beat_secs * f64::from(env_rate)).round() as usize;

    let mut bar_kick = Vec::new();
    let mut bar_vocal = Vec::new();
    let mut bar_full = Vec::new();
    let mut bar_times = Vec::new();
    let mut idx = first_bar_idx;
    let mut bar_num = 0usize;
    while idx + bar_env_len <= full_env.len() {
        let k_avg = kick_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        let v_avg = vocal_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        let f_avg = full_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        bar_kick.push(k_avg);
        bar_vocal.push(v_avg);
        bar_full.push(f_avg);
        bar_times.push(first_beat_secs + bar_num as f64 * bar_secs);
        idx += bar_env_len;
        bar_num += 1;
    }

    let num_bars = bar_kick.len();
    if num_bars < 8 {
        let mix_out = (duration_secs * 0.65).max(first_beat_secs);
        let cues = vec![
            CuePoint::new("Intro", CueKind::Intro, first_beat_secs),
            CuePoint::new("Drop", CueKind::Drop, first_beat_secs),
            CuePoint::new("MixOut", CueKind::MixOut, mix_out),
        ];
        return TrackStructure {
            bar_times,
            pick_in_secs: first_beat_secs,
            drop_secs: first_beat_secs,
            mix_out_secs: mix_out,
            clean_loop_secs: first_beat_secs,
            bar_vocal_level: vec![0.2; num_bars],
            bar_kick_level: vec![0.6; num_bars],
            bar_is_chorus: vec![false; num_bars],
            cues,
        };
    }

    let max_kick = bar_kick.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let max_vocal = bar_vocal.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let max_full = bar_full.iter().copied().fold(0.0_f32, f32::max).max(1e-5);

    let mut bar_vocal_level = Vec::with_capacity(num_bars);
    let mut bar_kick_level = Vec::with_capacity(num_bars);
    for b in 0..num_bars {
        let v_rel = (bar_vocal[b] / max_vocal).clamp(0.0, 1.0);
        let v_dom = (bar_vocal[b] / (bar_vocal[b] + bar_kick[b] * 0.9 + 1e-5)).clamp(0.0, 1.0);
        bar_vocal_level.push((v_rel * 0.65 + v_dom * 0.35).clamp(0.0, 1.0));
        bar_kick_level.push((bar_kick[b] / max_kick).clamp(0.0, 1.0));
    }

    let mut bar_is_chorus = vec![false; num_bars];
    let mut p_start = 0usize;
    while p_start < num_bars {
        let p_end = (p_start + 4).min(num_bars);
        let len = (p_end - p_start) as f32;
        let avg_full = bar_full[p_start..p_end].iter().sum::<f32>() / len / max_full;
        let avg_voc = bar_vocal_level[p_start..p_end].iter().sum::<f32>() / len;
        if avg_full >= 0.64 && avg_voc >= 0.56 {
            for slot in &mut bar_is_chorus[p_start..p_end] {
                *slot = true;
            }
        }
        p_start += 4;
    }

    if num_bars >= 12 {
        for b in 4..(num_bars - 4) {
            if !bar_is_chorus[b] && bar_is_chorus[b - 4] && bar_is_chorus[b + 4] {
                bar_is_chorus[b] = true;
            }
        }
    }

    // Search strictly in the first 45% of bars so Drop/PickIn never lands mid-song!
    let search_limit = ((num_bars as f32 * 0.45) as usize).clamp(4, num_bars.saturating_sub(4));
    let mut best_drop_bar = 0usize;
    let mut best_drop_score = -1.0_f32;

    for b in 0..search_limit {
        let after_end = (b + 4).min(num_bars);
        let after_k =
            bar_kick[b..after_end].iter().sum::<f32>() / (after_end - b) as f32 / max_kick;
        let after_f =
            bar_full[b..after_end].iter().sum::<f32>() / (after_end - b) as f32 / max_full;

        let before_start = b.saturating_sub(4);
        let before_k = if b > before_start {
            bar_kick[before_start..b].iter().sum::<f32>() / (b - before_start) as f32 / max_kick
        } else {
            0.0
        };

        let surge = (after_k - before_k).max(0.0);
        let phrase_bonus = if b.is_multiple_of(8) {
            1.18
        } else if b.is_multiple_of(4) {
            1.10
        } else {
            1.0
        };
        let score = (after_k * 0.55 + after_f * 0.25 + surge * 0.70) * phrase_bonus;
        if score > best_drop_score {
            best_drop_score = score;
            best_drop_bar = b;
        }
    }

    let mut best_loop_bar = best_drop_bar;
    let mut best_loop_score = -1.0_f32;
    let loop_limit = num_bars.saturating_sub(2);
    for b in 0..loop_limit {
        let k = (bar_kick[b] + bar_kick[b + 1]) * 0.5 / max_kick;
        let f = (bar_full[b] + bar_full[b + 1]) * 0.5 / max_full;
        let v = (bar_vocal_level[b] + bar_vocal_level[b + 1]) * 0.5;
        if k < 0.35 || f < 0.35 {
            continue;
        }
        let non_chorus_bonus = if !bar_is_chorus[b] && !bar_is_chorus[b + 1] {
            1.18
        } else {
            0.80
        };
        let score = (k * 0.45 + f * 0.25 + (1.0 - v) * 0.85) * non_chorus_bonus;
        if score > best_loop_score {
            best_loop_score = score;
            best_loop_bar = b;
        }
    }

    // PickIn capped strictly in the opening 30% on a 4-bar phrase boundary
    let first_groove_bar = (0..=best_drop_bar)
        .find(|&b| bar_kick[b] > max_kick * 0.28 || bar_full[b] > max_full * 0.30)
        .unwrap_or(0);
    let pre_drop_bar = best_drop_bar.saturating_sub(8);
    let early_cap = ((num_bars as f32 * 0.30) as usize).max(4);
    let pick_bar = (pre_drop_bar
        .max(first_groove_bar)
        .min(best_drop_bar)
        .min(early_cap)
        / 4)
        * 4;

    let hold_bars: usize = if vocal_density >= 0.48 {
        24
    } else if vocal_density >= 0.32 {
        32
    } else {
        48
    };
    let mut mix_out_bar = (best_drop_bar + hold_bars)
        .min(num_bars.saturating_sub(16))
        .max(pick_bar + 16)
        .min(num_bars.saturating_sub(1));
    let chorus_search_cap = (mix_out_bar + 16).min(num_bars.saturating_sub(4));
    while mix_out_bar < chorus_search_cap && bar_is_chorus[mix_out_bar] {
        mix_out_bar += 1;
    }
    mix_out_bar = (mix_out_bar / 4) * 4;

    let bar_to_secs = |b: usize| -> f64 {
        bar_times
            .get(b)
            .copied()
            .unwrap_or(first_beat_secs + b as f64 * bar_secs)
            .clamp(0.0, (duration_secs - 1.0).max(0.0))
    };

    let pick_in_secs = bar_to_secs(pick_bar);
    let drop_secs = bar_to_secs(best_drop_bar);
    let mix_out_secs = bar_to_secs(mix_out_bar);
    let clean_loop_secs = bar_to_secs(best_loop_bar);

    let cues = vec![
        CuePoint::new("PickIn", CueKind::Intro, pick_in_secs),
        CuePoint::new("Drop", CueKind::Drop, drop_secs),
        CuePoint::new("CleanLoop", CueKind::HotCue(1), clean_loop_secs),
        CuePoint::new("MixOut", CueKind::MixOut, mix_out_secs),
    ];

    TrackStructure {
        bar_times,
        pick_in_secs,
        drop_secs,
        mix_out_secs,
        clean_loop_secs,
        bar_vocal_level,
        bar_kick_level,
        bar_is_chorus,
        cues,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::synth_club_demo_track;

    #[test]
    fn detects_bpm_telemetry_and_bar_grid_of_club_demo_track() {
        let buf = synth_club_demo_track(142.0, 220.0, 24.0, 1);
        let analysis = analyze_buffer(&buf);
        assert!(
            (analysis.bpm - 142.0).abs() <= 1.5,
            "expected ~142 BPM, got {}",
            analysis.bpm
        );
        assert!(
            analysis.low_mono_corr >= 0.95,
            "club demo sub must stay mono, got {}",
            analysis.low_mono_corr
        );
        assert!(
            analysis.sub_to_mid_db >= 2.0,
            "club demo should have club-positive low-end weight, got {} dB",
            analysis.sub_to_mid_db
        );
        assert!(!analysis.bar_times.is_empty());
        assert_eq!(analysis.bar_index_at(analysis.bar_times[2] + 0.05), 2);
    }

    #[test]
    fn bar_index_at_tracks_variable_bar_times_without_drift() {
        let mut analysis = analyze_buffer(&AudioBuffer::new(44_100, Vec::new()));
        analysis.bar_times = vec![0.0, 1.90, 3.85, 5.75, 7.80];
        assert_eq!(analysis.bar_index_at(0.50), 0);
        assert_eq!(analysis.bar_index_at(1.92), 1);
        assert_eq!(analysis.bar_index_at(5.76), 3);
        assert_eq!(analysis.bar_index_at(9.00), 4);
    }
}
