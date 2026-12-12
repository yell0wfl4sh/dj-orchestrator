use std::f32::consts::PI;

use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};

use crate::dsp::Biquad;
use crate::AudioBuffer;

/// Full DSP analysis of an audio track used for beat-locked mixing, vocal-density pacing,
/// pick/drop phrase detection, and invisible harmonic/chroma continuity.
#[derive(Debug, Clone)]
pub struct TrackAnalysis {
    pub bpm: f32,
    pub first_beat_secs: f64,
    pub key: CamelotKey,
    /// Normalized 12-pitch-class harmonic fingerprint (`C..B`) for seamless tune continuity.
    pub chroma: [f32; 12],
    /// Normalized vocal/lyric prominence (`0.0` = pure percussive groove, `1.0` = lyrics-heavy).
    pub vocal_density: f32,
    /// How strong the track's own native `<180Hz` kick punch is (`0.0` = acoustic/soft, `1.0` = heavy club kick).
    pub kick_dominance: f32,
    pub energy: f32,
    pub rms_db: f32,
    /// Linear gain multiplier to normalize loudness to `-11.5 dBFS` RMS target.
    pub auto_gain: f32,
    /// Bar-aligned optimal entry point skipping dead or slow vocal intros.
    pub pick_in_secs: f64,
    /// Bar-aligned main high-impact drop that carries club weight.
    pub drop_secs: f64,
    /// Bar-aligned golden exit point after the main hook/drop.
    pub mix_out_secs: f64,
    /// Bar-aligned start of the cleanest instrumental tune/groove section for vocal-free FL looping.
    pub clean_loop_secs: f64,
    /// Normalized per-bar vocal intensity (`0.0..=1.0`) starting at `first_beat_secs`.
    pub bar_vocal_level: Vec<f32>,
    /// Normalized per-bar native kick strength (`0.0..=1.0`) starting at `first_beat_secs`.
    pub bar_kick_level: Vec<f32>,
    /// Per-bar chorus block mask (true while a chorus is actively playing — never cut mid-chorus!).
    pub bar_is_chorus: Vec<bool>,
    pub cues: Vec<CuePoint>,
}

impl TrackAnalysis {
    pub fn bar_index_at(&self, pos_secs: f64) -> usize {
        let bar_secs = (60.0 / f64::from(self.bpm.max(60.0))) * 4.0;
        ((pos_secs - self.first_beat_secs) / bar_secs)
            .floor()
            .max(0.0) as usize
    }

    /// Returns `true` if `pos_secs` falls inside an active high-energy vocal chorus block.
    pub fn is_in_chorus(&self, pos_secs: f64) -> bool {
        let idx = self.bar_index_at(pos_secs);
        self.bar_is_chorus.get(idx).copied().unwrap_or(false)
    }

    /// Returns `true` if words/vocals are actively singing at `pos_secs` (avoid switching on words!).
    ///
    /// Threshold `0.25` catches softer female verses and hook tails while recognizing clean
    /// instrumental breath bars (`< 0.25`) so songs NEVER cut mid-sentence!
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

    /// Returns `true` if `pos_secs` is a clean, mostly instrumental groove bar safe to loop directly.
    pub fn is_clean_instrumental_bar(&self, pos_secs: f64) -> bool {
        let idx = self.bar_index_at(pos_secs);
        let level = self.bar_vocal_level.get(idx).copied().unwrap_or(0.5);
        level < 0.25
    }

    /// Returns the track's own native kick punch strength (`0.0..=1.0`) at `pos_secs`.
    pub fn native_kick_at(&self, pos_secs: f64) -> f32 {
        let idx = self.bar_index_at(pos_secs);
        self.bar_kick_level
            .get(idx)
            .copied()
            .unwrap_or(self.kick_dominance)
    }

    /// Returns `true` during the final bar right before the track's main `Drop` OR right before
    /// the track's first explosive Chorus after a sustained instrumental intro (e.g. iconic
    /// guitar-stab breaks before the main vocal hook!).
    pub fn is_pre_drop_tension_bar(&self, pos_secs: f64) -> bool {
        let bar_secs = (60.0 / f64::from(self.bpm.max(60.0))) * 4.0;
        let dist = self.drop_secs - pos_secs;
        if self.drop_secs > self.first_beat_secs + bar_secs * 2.0 && dist > 0.05 && dist <= bar_secs
        {
            return true;
        }
        // Also pull the 909 kick for 1 bar right before the first explosive Chorus following >= 4
        // vocal-free instrumental bars (lets iconic pre-chorus guitar stabs/fills breathe!).
        if self.bar_is_chorus.len() >= 8 && self.bar_vocal_level.len() >= 8 {
            let cur_bar = self.bar_index_at(pos_secs);
            let next_bar = cur_bar + 1;
            if next_bar < self.bar_is_chorus.len()
                && cur_bar >= 4
                && self.bar_is_chorus[next_bar]
                && !self.bar_is_chorus[cur_bar]
                && self.bar_vocal_level.get(next_bar).copied().unwrap_or(0.0) >= 0.60
            {
                let prev_inst = self.bar_vocal_level[(cur_bar - 3)..=cur_bar]
                    .iter()
                    .all(|&v| v < 0.20);
                if prev_inst {
                    return true;
                }
            }
        }
        false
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
///
/// High chroma similarity means both tracks share the same underlying tonal/melodic center,
/// allowing an almost invisible seamless transition.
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

/// Maps a Camelot key (`1A..12B`) to a fundamental bass/pad frequency (Hz, octave 2: `65–125 Hz`)
/// for subtle key-locked harmonic bridge pads underneath transitions.
pub fn camelot_root_hz(key: CamelotKey) -> f32 {
    // Camelot 1..=12 -> MIDI note index in C2..B2 (36..47)
    const MAJOR_PC: [u8; 12] = [11, 6, 1, 8, 3, 10, 5, 0, 7, 2, 9, 4]; // 1B=B, 8B=C, 9B=G...
    const MINOR_PC: [u8; 12] = [8, 3, 10, 5, 0, 7, 2, 9, 4, 11, 6, 1]; // 1A=G#, 8A=A, 9A=E...
    let idx = (key.number.saturating_sub(1) as usize).min(11);
    let pc = match key.mode {
        CamelotMode::B => MAJOR_PC[idx],
        CamelotMode::A => MINOR_PC[idx],
    };
    let midi = 36 + i32::from(pc); // C2..B2
    440.0 * 2.0_f32.powf((midi - 69) as f32 / 12.0)
}

/// Analyzes BPM, downbeat phase, Camelot key, chroma fingerprint, vocal density, energy,
/// auto-gain, and structural Pick/Drop/MixOut cues directly from PCM.
pub fn analyze_buffer(buffer: &AudioBuffer) -> TrackAnalysis {
    if buffer.frames.is_empty() || buffer.sample_rate == 0 {
        return TrackAnalysis {
            bpm: 128.0,
            first_beat_secs: 0.0,
            key: CamelotKey::new(8, CamelotMode::A).expect("valid key"),
            chroma: [1.0 / 12.0; 12],
            vocal_density: 0.4,
            kick_dominance: 0.5,
            energy: 0.5,
            rms_db: -14.0,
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

    // Extract 3 frequency-band envelopes:
    // - kick (`< 180 Hz`): punchy beats & drops
    // - vocal (`450–3200 Hz`): Hindi vocals & lead melody density
    // - full-band: overall phrasing & loudness
    let mut low_lp = Biquad::lowpass(sr, 180.0, 0.8);
    let mut vocal_hp = Biquad::highpass(sr, 450.0, 0.707);
    let mut vocal_lp = Biquad::lowpass(sr, 3_200.0, 0.707);

    let mut rms_sum = 0.0_f64;
    let hop = 512usize;
    let num_frames = buffer.frames.len() / hop;
    let mut kick_env = Vec::with_capacity(num_frames);
    let mut vocal_env = Vec::with_capacity(num_frames);
    let mut full_env = Vec::with_capacity(num_frames);

    for chunk in buffer.frames.chunks_exact(hop) {
        let mut kick_e = 0.0_f32;
        let mut vocal_e = 0.0_f32;
        let mut full_e = 0.0_f32;
        for &frame in chunk {
            let mono = (frame[0] + frame[1]) * 0.5;
            rms_sum += f64::from(mono) * f64::from(mono);
            full_e += mono * mono;

            let low = low_lp.process(frame);
            let low_m = (low[0] + low[1]) * 0.5;
            kick_e += low_m * low_m;

            let voc = vocal_lp.process(vocal_hp.process(frame));
            let voc_m = (voc[0] + voc[1]) * 0.5;
            vocal_e += voc_m * voc_m;
        }
        kick_env.push((kick_e / hop as f32).sqrt());
        vocal_env.push((vocal_e / hop as f32).sqrt());
        full_env.push((full_e / hop as f32).sqrt());
    }

    let rms = (rms_sum / buffer.frames.len() as f64).sqrt().max(1e-6) as f32;
    let rms_db = 20.0 * rms.log10();
    // Target -11.5 dBFS RMS (~0.266 linear) so old Hindi masters match loud modern techno tracks.
    let target_rms = 0.266_f32;
    let auto_gain = (target_rms / rms).clamp(0.45, 2.8);

    // Compute vocal/lyric density & native kick punch dominance.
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
        chroma,
        vocal_density,
        kick_dominance,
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

/// Estimates how lyrics/vocal-heavy a track is (`0.0..=1.0`) by comparing vocal-band presence
/// and speech-rate envelope variance against kick-drum dominance.
fn estimate_vocal_density(vocal_env: &[f32], kick_env: &[f32], full_env: &[f32]) -> f32 {
    if vocal_env.len() < 16 {
        return 0.4;
    }
    let mean_voc = vocal_env.iter().sum::<f32>() / vocal_env.len() as f32;
    let mean_kick = kick_env.iter().sum::<f32>() / kick_env.len() as f32;
    let mean_full = (full_env.iter().sum::<f32>() / full_env.len() as f32).max(1e-5);

    // Sustained mid-band ratio vs full energy & kick energy
    let mid_share = (mean_voc / mean_full).clamp(0.0, 1.0);
    let voc_over_kick = (mean_voc / (mean_voc + mean_kick * 1.15 + 1e-5)).clamp(0.0, 1.0);

    // Measure sustained vocal activity frames (vocal envelope above 65% of its mean)
    let active_frac =
        vocal_env.iter().filter(|&&v| v > mean_voc * 0.65).count() as f32 / vocal_env.len() as f32;

    ((mid_share * 0.40 + voc_over_kick * 0.40 + active_frac * 0.20) * 1.15).clamp(0.08, 0.96)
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

/// Estimates musical key (Camelot wheel) and normalized 12-bin chroma vector via Goertzel DFT.
fn estimate_key_and_chroma(buffer: &AudioBuffer) -> (CamelotKey, [f32; 12]) {
    let sr = buffer.sample_rate as f32;
    let mut chroma_raw = [0.0_f64; 12];

    // Analyze up to 24 seconds from the musical body of the track.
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

    // L2-normalize chroma vector for fast cosine similarity comparisons.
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
    pick_in_secs: f64,
    drop_secs: f64,
    mix_out_secs: f64,
    clean_loop_secs: f64,
    bar_vocal_level: Vec<f32>,
    bar_kick_level: Vec<f32>,
    bar_is_chorus: Vec<bool>,
    cues: Vec<CuePoint>,
}

/// Reads the track's bar-by-bar musical structure to locate:
/// - **Drop**: Heaviest kick + full-band energy impact bar.
/// - **PickIn**: Pre-drop groove bar skipping slow/empty intros.
/// - **Chorus blocks (`bar_is_chorus`)**: High-energy sustained vocal phrases (NEVER cut mid-chorus!).
/// - **Clean Instrumental Tune Loop (`clean_loop_secs`)**: Cleanest 2-bar rhythmic/melodic riff
///   with lowest vocal bleed for FL-style looping without chopping words.
/// - **MixOut**: Golden post-chorus exit phrase boundary!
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

    // Build per-bar kick, vocal, and full-band energy profile.
    let mut bar_kick = Vec::new();
    let mut bar_vocal = Vec::new();
    let mut bar_full = Vec::new();
    let mut idx = first_bar_idx;
    while idx + bar_env_len <= full_env.len() {
        let k_avg = kick_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        let v_avg = vocal_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        let f_avg = full_env[idx..idx + bar_env_len].iter().sum::<f32>() / bar_env_len as f32;
        bar_kick.push(k_avg);
        bar_vocal.push(v_avg);
        bar_full.push(f_avg);
        idx += bar_env_len;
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
            pick_in_secs: first_beat_secs,
            drop_secs: first_beat_secs,
            mix_out_secs: mix_out,
            clean_loop_secs: first_beat_secs,
            bar_vocal_level: vec![0.4; num_bars],
            bar_kick_level: vec![0.5; num_bars],
            bar_is_chorus: vec![false; num_bars],
            cues,
        };
    }

    let max_kick = bar_kick.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let max_vocal = bar_vocal.iter().copied().fold(0.0_f32, f32::max).max(1e-5);
    let max_full = bar_full.iter().copied().fold(0.0_f32, f32::max).max(1e-5);

    // Normalized per-bar vocal intensity and native kick strength
    let mut bar_vocal_level = Vec::with_capacity(num_bars);
    let mut bar_kick_level = Vec::with_capacity(num_bars);
    for b in 0..num_bars {
        let v_rel = (bar_vocal[b] / max_vocal).clamp(0.0, 1.0);
        let v_dom = (bar_vocal[b] / (bar_vocal[b] + bar_kick[b] * 0.9 + 1e-5)).clamp(0.0, 1.0);
        bar_vocal_level.push((v_rel * 0.65 + v_dom * 0.35).clamp(0.0, 1.0));
        bar_kick_level.push((bar_kick[b] / max_kick).clamp(0.0, 1.0));
    }

    // Detect unbroken Chorus blocks in 4-bar phrases:
    // A 4-bar phrase is a Chorus if it combines high full-band club energy + sustained vocal singing.
    let mut bar_is_chorus = vec![false; num_bars];
    let mut p_start = 0usize;
    while p_start < num_bars {
        let p_end = (p_start + 4).min(num_bars);
        let len = (p_end - p_start) as f32;
        let avg_full = bar_full[p_start..p_end].iter().sum::<f32>() / len / max_full;
        let avg_voc = bar_vocal_level[p_start..p_end].iter().sum::<f32>() / len;
        let is_chorus_phrase = avg_full >= 0.64 && avg_voc >= 0.56;
        if is_chorus_phrase {
            for slot in &mut bar_is_chorus[p_start..p_end] {
                *slot = true;
            }
        }
        p_start += 4;
    }

    // Bridge single 4-bar dips inside a long chorus so we never cut a 16-bar chorus early.
    if num_bars >= 12 {
        for b in 4..(num_bars - 4) {
            if !bar_is_chorus[b] && bar_is_chorus[b - 4] && bar_is_chorus[b + 4] {
                bar_is_chorus[b] = true;
            }
        }
    }

    // Search the first 55% of bars for the heaviest DROP impact.
    let search_limit = ((num_bars as f32 * 0.55) as usize).clamp(4, num_bars.saturating_sub(4));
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
        let phrase_bonus = if b.is_multiple_of(4) { 1.12 } else { 1.0 };
        let score = (after_k * 0.55 + after_f * 0.25 + surge * 0.70) * phrase_bonus;
        if score > best_drop_score {
            best_drop_score = score;
            best_drop_bar = b;
        }
    }

    // Find the CLEANEST 2-BAR INSTRUMENTAL TUNE / GROOVE LOOP in the track!
    // Prioritizes strong kick + full melodic groove WITH LOWEST vocal bleed so FL loops sound
    // like a studio instrumental riff instead of repeating someone's chopped lyrics!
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

    // PickIn: 8 bars before the main Drop (skipping slow/silent intros).
    let first_groove_bar = (0..=best_drop_bar)
        .find(|&b| bar_kick[b] > max_kick * 0.28 || bar_full[b] > max_full * 0.30)
        .unwrap_or(0);
    let pre_drop_bar = best_drop_bar.saturating_sub(8);
    let pick_bar = pre_drop_bar.max(first_groove_bar).min(best_drop_bar);

    // MixOut: Find the first clean post-chorus bar after riding the Drop!
    let hold_bars: usize = if vocal_density >= 0.50 {
        16
    } else if vocal_density >= 0.40 {
        22
    } else {
        30
    };
    let mut mix_out_bar = (best_drop_bar + hold_bars)
        .min(num_bars.saturating_sub(12))
        .max(pick_bar + 8)
        .min(num_bars.saturating_sub(1));

    // If MixOut lands in the middle of a chorus, advance it cleanly to the end of that chorus!
    let chorus_search_cap = (mix_out_bar + 16).min(num_bars.saturating_sub(4));
    while mix_out_bar < chorus_search_cap && bar_is_chorus[mix_out_bar] {
        mix_out_bar += 1;
    }

    let bar_to_secs = |b: usize| -> f64 {
        (first_beat_secs + b as f64 * bar_secs).clamp(0.0, (duration_secs - 1.0).max(0.0))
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
    use crate::io::synth_kiki_desi_track;

    #[test]
    fn detects_bpm_chroma_and_cues_of_synthesized_techno_track() {
        let buf = synth_kiki_desi_track(136.0, 440.0, 20.0, 1);
        let analysis = analyze_buffer(&buf);
        assert!(
            (analysis.bpm - 136.0).abs() <= 2.0,
            "expected ~136 BPM, detected {}",
            analysis.bpm
        );
        assert!(analysis.auto_gain > 0.4 && analysis.auto_gain < 3.0);
        assert!((chroma_similarity(&analysis.chroma, &analysis.chroma) - 1.0).abs() < 1e-4);
        assert!(analysis.vocal_density > 0.0 && analysis.vocal_density < 1.0);
        assert!(!analysis.cues.is_empty());
    }
}
