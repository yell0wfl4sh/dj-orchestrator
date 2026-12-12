use std::f32::consts::PI;

use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};

use crate::dsp::Biquad;
use crate::AudioBuffer;

/// Full DSP analysis of an audio track used for beat-locked mixing and harmonic selection.
#[derive(Debug, Clone)]
pub struct TrackAnalysis {
    pub bpm: f32,
    pub first_beat_secs: f64,
    pub key: CamelotKey,
    pub energy: f32,
    pub rms_db: f32,
    /// Linear gain multiplier to normalize loudness to `-11 dBFS` RMS target.
    pub auto_gain: f32,
    pub cues: Vec<CuePoint>,
}

impl TrackAnalysis {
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

/// Analyzes BPM, downbeat phase, Camelot key, energy, auto-gain, and cue points directly from PCM.
pub fn analyze_buffer(buffer: &AudioBuffer) -> TrackAnalysis {
    if buffer.frames.is_empty() || buffer.sample_rate == 0 {
        return TrackAnalysis {
            bpm: 128.0,
            first_beat_secs: 0.0,
            key: CamelotKey::new(8, CamelotMode::A).expect("valid key"),
            energy: 0.5,
            rms_db: -14.0,
            auto_gain: 1.0,
            cues: Vec::new(),
        };
    }

    let sr = buffer.sample_rate as f32;
    let duration_secs = buffer.duration_secs();

    // Compute mono mix and low-passed kick channel for onset/beat-grid extraction.
    let mut low_lp = Biquad::lowpass(sr, 180.0, 0.8);
    let mut rms_sum = 0.0_f64;
    let hop = 512usize;
    let num_frames = buffer.frames.len() / hop;
    let mut kick_env = Vec::with_capacity(num_frames);
    let mut full_env = Vec::with_capacity(num_frames);

    for chunk in buffer.frames.chunks_exact(hop) {
        let mut kick_e = 0.0_f32;
        let mut full_e = 0.0_f32;
        for &frame in chunk {
            let mono = (frame[0] + frame[1]) * 0.5;
            rms_sum += f64::from(mono) * f64::from(mono);
            full_e += mono * mono;
            let low = low_lp.process(frame);
            let low_m = (low[0] + low[1]) * 0.5;
            kick_e += low_m * low_m;
        }
        kick_env.push((kick_e / hop as f32).sqrt());
        full_env.push((full_e / hop as f32).sqrt());
    }

    let rms = (rms_sum / buffer.frames.len() as f64).sqrt().max(1e-6) as f32;
    let rms_db = 20.0 * rms.log10();
    // Target -11.5 dBFS RMS (~0.266 linear) so old Hindi masters match loud modern techno tracks.
    let target_rms = 0.266_f32;
    let auto_gain = (target_rms / rms).clamp(0.45, 2.8);

    // Positive onset strength function (weighted toward kicks + percussive transients).
    let mut onset = Vec::with_capacity(kick_env.len());
    onset.push(0.0_f32);
    for i in 1..kick_env.len() {
        let dk = (kick_env[i] - kick_env[i - 1]).max(0.0);
        let df = (full_env[i] - full_env[i - 1]).max(0.0);
        onset.push(dk * 2.2 + df * 0.8);
    }

    let env_rate = sr / hop as f32;
    let bpm = estimate_bpm(&onset, env_rate);
    let first_beat_secs = estimate_first_beat(&onset, env_rate, bpm);
    let key = estimate_camelot_key(buffer);
    let cues = detect_cues(&full_env, env_rate, bpm, first_beat_secs, duration_secs);

    // Energy score combines RMS loudness, tempo drive, and onset punchiness.
    let loudness_norm = ((rms_db + 26.0) / 18.0).clamp(0.0, 1.0);
    let tempo_norm = ((bpm - 95.0) / 50.0).clamp(0.0, 1.0);
    let mean_onset = if onset.is_empty() {
        0.0
    } else {
        onset.iter().sum::<f32>() / onset.len() as f32
    };
    let punch_norm = (mean_onset / (rms * 0.35).max(1e-4)).clamp(0.0, 1.0);
    let energy = (loudness_norm * 0.45 + tempo_norm * 0.35 + punch_norm * 0.20).clamp(0.15, 0.98);

    TrackAnalysis {
        bpm,
        first_beat_secs,
        key,
        energy,
        rms_db,
        auto_gain,
        cues,
    }
}

/// Estimates BPM via autocorrelation of the onset envelope, folded into club-friendly range.
fn estimate_bpm(onset: &[f32], env_rate: f32) -> f32 {
    if onset.len() < 128 {
        return 128.0;
    }

    // Use up to middle 60 seconds (skipping silent intros/outros) for fast, accurate tempo lock.
    let max_samples = (env_rate * 60.0) as usize;
    let start = if onset.len() > max_samples {
        (onset.len() - max_samples) / 2
    } else {
        0
    };
    let end = (start + max_samples).min(onset.len());
    let slice = &onset[start..end];

    let mut best_bpm = 128.0_f32;
    let mut best_score = -1.0_f32;

    // Scan 72..=164 BPM in 0.5 BPM increments using harmonic comb autocorrelation.
    let mut scores = vec![0.0_f32; 329];
    let mut candidate_x2 = 144u32;
    while candidate_x2 <= 328 {
        let bpm = candidate_x2 as f32 * 0.5;
        let lag = (env_rate * 60.0 / bpm).round() as usize;
        if lag < 4 || lag * 4 >= slice.len() {
            candidate_x2 += 1;
            continue;
        }

        // Sum correlation at 1x, 2x, and 4x beat lags (emphasizes steady 4/4 phrasing).
        let mut corr = 0.0_f32;
        let count = slice.len() - lag * 4;
        for i in 0..count {
            let x = slice[i];
            corr += x * (slice[i + lag] + 0.7 * slice[i + lag * 2] + 0.5 * slice[i + lag * 4]);
        }
        corr /= count.max(1) as f32;

        // Gentle techno/club tempo prior centered around 132 BPM to avoid subharmonic confusion.
        let prior = 1.0 + 0.14 * (-((bpm - 132.0) / 28.0).powi(2)).exp();
        let score = corr * prior;
        scores[candidate_x2 as usize] = score;

        if score > best_score {
            best_score = score;
            best_bpm = bpm;
        }
        candidate_x2 += 1;
    }

    // Disambiguate 3/2 subharmonic trap (e.g. 91 BPM detected on a 136.5 BPM techno track).
    if (84.0..=106.0).contains(&best_bpm) {
        let triple_half_idx = ((best_bpm * 1.5) * 2.0).round() as usize;
        if (144..=328).contains(&triple_half_idx) {
            let local_peak = (triple_half_idx.saturating_sub(2)..=(triple_half_idx + 2).min(328))
                .map(|idx| (idx, scores[idx]))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((idx, s)) = local_peak {
                if s >= best_score * 0.72 {
                    best_bpm = idx as f32 * 0.5;
                }
            }
        }
    }

    // Fold very slow half-time tracks into playable double-time range.
    if best_bpm < 88.0 {
        best_bpm * 2.0
    } else if best_bpm > 162.0 {
        best_bpm * 0.5
    } else {
        best_bpm
    }
}

/// Finds beat-grid phase offset (`0..beat_secs`) aligning to peak kick onset energy.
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

/// Estimates musical key via Goertzel chromagram + Krumhansl-Schmuckler profiles -> Camelot wheel.
fn estimate_camelot_key(buffer: &AudioBuffer) -> CamelotKey {
    let sr = buffer.sample_rate as f32;
    let mut chroma = [0.0_f64; 12];

    // Analyze up to 20 seconds from the musical body of the track.
    let max_samples = (buffer.sample_rate as usize * 20).min(buffer.frames.len());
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
        for (pc, bin) in chroma.iter_mut().enumerate() {
            // Sum octaves 2..=4 (C2..B4) for robust melodic/harmonic pitch-class energy.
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

    // Krumhansl-Schmuckler tonal profiles (C = 0 .. B = 11).
    const MAJOR_PROFILE: [f64; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MINOR_PROFILE: [f64; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];

    // Pitch class (0=C..11=B) to Camelot number for Major (B) and Minor (A).
    const MAJOR_CAMELOT: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
    const MINOR_CAMELOT: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];

    let mut best_corr = f64::NEG_INFINITY;
    let mut best_key = CamelotKey::new(8, CamelotMode::A).expect("valid key");

    for root in 0..12 {
        let maj_corr = pearson_rotated(&chroma, &MAJOR_PROFILE, root);
        if maj_corr > best_corr {
            best_corr = maj_corr;
            best_key = CamelotKey::new(MAJOR_CAMELOT[root], CamelotMode::B).expect("valid key");
        }
        let min_corr = pearson_rotated(&chroma, &MINOR_PROFILE, root);
        if min_corr > best_corr {
            best_corr = min_corr;
            best_key = CamelotKey::new(MINOR_CAMELOT[root], CamelotMode::A).expect("valid key");
        }
    }

    best_key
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

/// Locates musical cue points aligned to the beat grid (`Intro`, `Drop`, `Breakdown`, `MixOut`).
fn detect_cues(
    full_env: &[f32],
    env_rate: f32,
    bpm: f32,
    first_beat_secs: f64,
    duration_secs: f64,
) -> Vec<CuePoint> {
    if full_env.is_empty() || duration_secs < 4.0 {
        return vec![CuePoint::new("Intro", CueKind::Intro, first_beat_secs)];
    }

    let beat_secs = 60.0 / f64::from(bpm.max(60.0));
    let bar_secs = beat_secs * 4.0;
    let snap_to_bar = |secs: f64| -> f64 {
        let bars = ((secs - first_beat_secs) / bar_secs).round().max(0.0);
        (first_beat_secs + bars * bar_secs).clamp(0.0, (duration_secs - 1.0).max(0.0))
    };

    let peak_env = full_env.iter().copied().fold(0.0_f32, f32::max).max(1e-5);

    // Intro: first audible beat above 12% peak energy.
    let intro_idx = full_env
        .iter()
        .position(|&e| e > peak_env * 0.12)
        .unwrap_or(0);
    let intro_secs = snap_to_bar(intro_idx as f64 / f64::from(env_rate));

    // Drop: first strong sustained section (> 65% peak energy).
    let drop_idx = full_env
        .iter()
        .position(|&e| e > peak_env * 0.65)
        .unwrap_or(intro_idx);
    let drop_secs = snap_to_bar(drop_idx as f64 / f64::from(env_rate));

    // MixOut: 16 bars before the last audible section (or 72% into the track for smooth club flow).
    let last_audible_idx = full_env
        .iter()
        .rposition(|&e| e > peak_env * 0.18)
        .unwrap_or(full_env.len().saturating_sub(1));
    let last_audible_secs = last_audible_idx as f64 / f64::from(env_rate);
    let desired_mix_out = (last_audible_secs - bar_secs * 16.0)
        .min(duration_secs * 0.78)
        .max(intro_secs + bar_secs * 8.0);
    let mix_out_secs = snap_to_bar(desired_mix_out.min((duration_secs - bar_secs * 4.0).max(0.0)));

    vec![
        CuePoint::new("Intro", CueKind::Intro, intro_secs),
        CuePoint::new("Drop", CueKind::Drop, drop_secs),
        CuePoint::new("MixOut", CueKind::MixOut, mix_out_secs),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::synth_kiki_desi_track;

    #[test]
    fn detects_bpm_of_synthesized_techno_track() {
        let buf = synth_kiki_desi_track(136.0, 440.0, 20.0, 1);
        let analysis = analyze_buffer(&buf);
        assert!(
            (analysis.bpm - 136.0).abs() <= 2.0,
            "expected ~136 BPM, detected {}",
            analysis.bpm
        );
        assert!(analysis.auto_gain > 0.4 && analysis.auto_gain < 3.0);
        assert!(!analysis.cues.is_empty());
    }
}
