use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint};
use serde::{Deserialize, Serialize};

use crate::analysis::TrackAnalysis;
use crate::deck_player::LoadedTrack;
use crate::io::{decode_audio_file, load_and_analyze_file};
use crate::{AudioBuffer, AudioError, AudioResult};

/// Four studio-separated Demucs stems for true FL-Studio mixing and live techno remixing.
#[derive(Debug, Clone)]
pub struct StemBuffers {
    pub drums: Arc<AudioBuffer>,
    pub bass: Arc<AudioBuffer>,
    pub vocals: Arc<AudioBuffer>,
    pub other: Arc<AudioBuffer>,
}

/// Real-time mixer gains for the 4 individual stems on a deck.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StemGains {
    pub drums: f32,
    pub bass: f32,
    pub vocals: f32,
    pub other: f32,
    /// When `true`, applies a steep 24 dB/oct 340 Hz HPF to `drums` ONLY — keeping crisp
    /// hi-hat/dhol/tabla spice while 100% eliminating original kick & boxy low snare clash!
    pub drums_kick_cut: bool,
    /// When `true`, applies a steep 24 dB/oct 135 Hz HPF to `bass` ONLY — keeping funky
    /// 140–500 Hz harmonic bassline notes while leaving `<135 Hz` 100% clean for our 909 + rumble!
    pub bass_sub_cut: bool,
}

impl StemGains {
    pub fn unity() -> Self {
        Self {
            drums: 1.0,
            bass: 1.0,
            vocals: 1.0,
            other: 1.0,
            drums_kick_cut: false,
            bass_sub_cut: false,
        }
    }

    pub fn silent() -> Self {
        Self {
            drums: 0.0,
            bass: 0.0,
            vocals: 0.0,
            other: 0.0,
            drums_kick_cut: false,
            bass_sub_cut: false,
        }
    }
}

impl Default for StemGains {
    fn default() -> Self {
        Self::unity()
    }
}

/// A structural arrangement block shown in the FL-Studio Playlist / Arrangement Viewer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArrangementSection {
    pub label: String,
    pub start_bar: usize,
    pub end_bar: usize,
    pub start_secs: f64,
    pub end_secs: f64,
}

/// Downsampled 160-point per-stem waveform envelopes for rendering FL-Studio stem lanes in the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StemWaveforms {
    pub drums: Vec<f32>,
    pub bass: Vec<f32>,
    pub vocals: Vec<f32>,
    pub other: Vec<f32>,
}

/// Piecewise exact beat-grid extracted from the isolated drum stem (`beat_times` in seconds).
#[derive(Debug, Clone, Default)]
pub struct BeatGrid {
    pub beat_times: Vec<f64>,
    pub fallback_bpm: f32,
    pub first_beat_secs: f64,
}

impl BeatGrid {
    pub fn from_constant(bpm: f32, first_beat_secs: f64) -> Self {
        Self {
            beat_times: Vec::new(),
            fallback_bpm: bpm.max(60.0),
            first_beat_secs,
        }
    }

    /// Returns `(beat_phase_0_to_1, beat_in_bar_0_to_3, local_bpm)` at exact track position `pos_secs`.
    pub fn query(&self, pos_secs: f64) -> (f64, u8, f32) {
        if self.beat_times.len() < 4 {
            let bpm = self.fallback_bpm.max(60.0);
            let beat_secs = 60.0 / f64::from(bpm);
            let beats = (pos_secs - self.first_beat_secs) / beat_secs;
            return (
                beats.rem_euclid(1.0),
                beats.floor().rem_euclid(4.0) as u8,
                bpm,
            );
        }

        // Binary search the beat interval containing `pos_secs`.
        let idx = match self.beat_times.binary_search_by(|t| t.total_cmp(&pos_secs)) {
            Ok(i) => i,
            Err(0) => {
                let period = (self.beat_times[1] - self.beat_times[0]).clamp(0.25, 1.2);
                let beats = (pos_secs - self.beat_times[0]) / period;
                return (
                    beats.rem_euclid(1.0),
                    beats.floor().rem_euclid(4.0) as u8,
                    (60.0 / period) as f32,
                );
            }
            Err(i) => i - 1,
        };

        let i0 = idx.min(self.beat_times.len() - 2);
        let t0 = self.beat_times[i0];
        let t1 = self.beat_times[i0 + 1];
        let period = (t1 - t0).clamp(0.25, 1.2);
        let phase = ((pos_secs - t0) / period).rem_euclid(1.0);
        let beat_in_bar = (i0 % 4) as u8;
        let local_bpm = (60.0 / period) as f32;
        (phase, beat_in_bar, local_bpm)
    }

    /// Snaps `pos_secs` to the nearest exact tracked bar downbeat (`beat_times[4*k]`).
    pub fn snap_to_bar(&self, pos_secs: f64) -> f64 {
        if self.beat_times.len() < 8 {
            let bar_secs = (60.0 / f64::from(self.fallback_bpm.max(60.0))) * 4.0;
            let bars = ((pos_secs - self.first_beat_secs) / bar_secs)
                .round()
                .max(0.0);
            return (self.first_beat_secs + bars * bar_secs).max(0.0);
        }
        let mut best_t = self.beat_times[0];
        let mut best_d = (pos_secs - best_t).abs();
        for &t in self.beat_times.iter().step_by(4) {
            let d = (pos_secs - t).abs();
            if d < best_d {
                best_d = d;
                best_t = t;
            }
        }
        best_t
    }

    /// Snaps `pos_secs` to the nearest exact tracked beat timestamp matching `target_beat_in_bar` (`0..=3`).
    pub fn snap_to_beat_in_bar(&self, pos_secs: f64, target_beat_in_bar: u8) -> f64 {
        let off = (target_beat_in_bar as usize) % 4;
        if self.beat_times.len() < 8 {
            let beat_secs = 60.0 / f64::from(self.fallback_bpm.max(60.0));
            let bar_secs = beat_secs * 4.0;
            let bar = ((pos_secs - self.first_beat_secs - off as f64 * beat_secs) / bar_secs)
                .round()
                .max(0.0);
            return (self.first_beat_secs + bar * bar_secs + off as f64 * beat_secs).max(0.0);
        }
        let mut best_t = self.beat_times[off.min(self.beat_times.len() - 1)];
        let mut best_d = (pos_secs - best_t).abs();
        for &t in self.beat_times.iter().skip(off).step_by(4) {
            let d = (pos_secs - t).abs();
            if d < best_d {
                best_d = d;
                best_t = t;
            }
        }
        best_t
    }

    /// Snaps `pos_secs` to the nearest exact tracked beat timestamp in `beat_times`.
    pub fn snap_to_beat(&self, pos_secs: f64) -> f64 {
        if self.beat_times.len() < 4 {
            let beat_secs = 60.0 / f64::from(self.fallback_bpm.max(60.0));
            let beats = ((pos_secs - self.first_beat_secs) / beat_secs)
                .round()
                .max(0.0);
            return (self.first_beat_secs + beats * beat_secs).max(0.0);
        }
        match self.beat_times.binary_search_by(|t| t.total_cmp(&pos_secs)) {
            Ok(i) => self.beat_times[i],
            Err(0) => self.beat_times[0],
            Err(i) if i >= self.beat_times.len() => *self.beat_times.last().unwrap_or(&pos_secs),
            Err(i) => {
                let prev = self.beat_times[i - 1];
                let next = self.beat_times[i];
                if (pos_secs - prev).abs() <= (next - pos_secs).abs() {
                    prev
                } else {
                    next
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct StemAnalysisJson {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    source_file: String,
    bpm: f32,
    first_beat_secs: f64,
    beat_times: Vec<f64>,
    key_camelot: String,
    chroma: Vec<f32>,
    energy: f32,
    rms_db: f32,
    auto_gain: f32,
    vocal_density: f32,
    kick_dominance: f32,
    pick_in_secs: f64,
    drop_secs: f64,
    clean_loop_secs: f64,
    mix_out_secs: f64,
    bar_drums: Vec<f32>,
    bar_vocals: Vec<f32>,
    bar_is_chorus: Vec<bool>,
    sections: Vec<ArrangementSection>,
    stem_waveforms: StemWaveforms,
}

fn parse_camelot(s: &str) -> CamelotKey {
    let trimmed = s.trim();
    if trimmed.len() >= 2 {
        let mode = match trimmed.chars().last() {
            Some('B' | 'b') => CamelotMode::B,
            _ => CamelotMode::A,
        };
        if let Ok(num) = trimmed[..trimmed.len() - 1].parse::<u8>() {
            if let Some(k) = CamelotKey::new(num, mode) {
                return k;
            }
        }
    }
    CamelotKey::new(8, CamelotMode::A).expect("valid key")
}

/// Finds the project's `.venv` Python interpreter and `tools/stem_analyzer.py` script.
pub fn find_stem_analyzer() -> Option<(PathBuf, PathBuf)> {
    let script_candidates = [
        PathBuf::from("tools").join("stem_analyzer.py"),
        PathBuf::from("..").join("tools").join("stem_analyzer.py"),
    ];
    let script = script_candidates.into_iter().find(|p| p.exists())?;

    let py_candidates = [
        PathBuf::from(".venv").join("Scripts").join("python.exe"),
        PathBuf::from(".venv").join("bin").join("python"),
    ];
    let python = py_candidates.into_iter().find(|p| p.exists())?;
    Some((python, script))
}

/// Fast pure-Rust lookup for already-cached v3 4-stem directories (avoids spawning Python/PyTorch
/// at all when a song's stems are already on disk -> zero CPU/GPU spike during live playback!).
fn find_cached_stem_dir(audio_path: &Path, stems_root: &Path) -> Option<PathBuf> {
    let target_name = audio_path.file_name()?.to_str()?;
    let entries = fs::read_dir(stems_root).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let meta = dir.join("analysis.json");
        if !meta.exists() {
            continue;
        }
        let all_wavs = ["drums.wav", "bass.wav", "vocals.wav", "other.wav"]
            .iter()
            .all(|w| dir.join(w).exists());
        if !all_wavs {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&meta) {
            if let Ok(parsed) = serde_json::from_str::<StemAnalysisJson>(&text) {
                if parsed.version >= 4 && parsed.source_file == target_name {
                    return Some(dir);
                }
            }
        }
    }
    None
}

/// Separates (or loads from cache) real Demucs 4 stems + high-precision drum-stem beatgrid
/// for `audio_path`, falling back cleanly to pure-Rust stereo analysis if Demucs isn't available.
pub fn load_track_with_stems(
    audio_path: &Path,
    stems_root: &Path,
    title_override: Option<String>,
) -> AudioResult<LoadedTrack> {
    // 1) Instant pure-Rust cache hit — zero Python / GPU startup!
    if let Some(cached_dir) = find_cached_stem_dir(audio_path, stems_root) {
        if let Ok(track) = load_from_stem_dir(&cached_dir, audio_path, title_override.clone()) {
            return Ok(track);
        }
    }

    // 2) Otherwise invoke GPU Demucs stem separator at below-normal OS priority.
    if let Some((python, script)) = find_stem_analyzer() {
        match run_stem_analyzer(&python, &script, audio_path, stems_root) {
            Ok(stem_dir) => {
                if let Ok(track) = load_from_stem_dir(&stem_dir, audio_path, title_override.clone())
                {
                    return Ok(track);
                }
            }
            Err(err) => {
                eprintln!("[stem_analyzer fallback] {err}");
            }
        }
    }
    load_and_analyze_file(audio_path, title_override)
}

fn run_stem_analyzer(
    python: &Path,
    script: &Path,
    audio_path: &Path,
    stems_root: &Path,
) -> AudioResult<PathBuf> {
    let mut cmd = Command::new(python);
    cmd.arg(script)
        .arg(audio_path)
        .arg("--out-dir")
        .arg(stems_root)
        // Limit background CPU threads so live audio & UI NEVER experience CPU starvation!
        .env("OMP_NUM_THREADS", "2")
        .env("MKL_NUM_THREADS", "2")
        .env("OPENBLAS_NUM_THREADS", "2");

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // BELOW_NORMAL_PRIORITY_CLASS (0x00004000) keeps background Demucs silky-non-intrusive!
        cmd.creation_flags(0x0000_4000);
    }

    // Ensure WinGet ffmpeg is visible to librosa/audioread when decoding MP3s on Windows.
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let packages = PathBuf::from(&local_app)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Some(ff_dir) = find_ffmpeg_dir(&packages) {
            let cur = std::env::var("PATH").unwrap_or_default();
            cmd.env("PATH", format!("{};{}", ff_dir.display(), cur));
        }
    }

    let out = cmd
        .output()
        .map_err(|e| AudioError::Io(format!("failed to invoke stem_analyzer.py: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let brief = stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(AudioError::Decode(format!("stem_analyzer failed: {brief}")));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let dir_str = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| AudioError::Decode("stem_analyzer returned empty output".into()))?;
    Ok(PathBuf::from(dir_str.trim()))
}

fn find_ffmpeg_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("ffmpeg.exe"))
        {
            return p.parent().map(Path::to_path_buf);
        }
        if p.is_dir() {
            if let Some(found) = find_ffmpeg_dir(&p) {
                return Some(found);
            }
        }
    }
    None
}

/// Loads 4 pre-separated WAV stems + `analysis.json` directly into a [`LoadedTrack`].
pub fn load_from_stem_dir(
    stem_dir: &Path,
    source_path: &Path,
    title_override: Option<String>,
) -> AudioResult<LoadedTrack> {
    let json_text = fs::read_to_string(stem_dir.join("analysis.json"))
        .map_err(|e| AudioError::Io(format!("read analysis.json: {e}")))?;
    let parsed: StemAnalysisJson = serde_json::from_str(&json_text)
        .map_err(|e| AudioError::Decode(format!("parse analysis.json: {e}")))?;

    let drums = Arc::new(decode_audio_file(&stem_dir.join("drums.wav"))?);
    let bass = Arc::new(decode_audio_file(&stem_dir.join("bass.wav"))?);
    let vocals = Arc::new(decode_audio_file(&stem_dir.join("vocals.wav"))?);
    let other = Arc::new(decode_audio_file(&stem_dir.join("other.wav"))?);

    // Build summed stereo reference buffer (matching min length across all 4 stems).
    let n = drums
        .frames
        .len()
        .min(bass.frames.len())
        .min(vocals.frames.len())
        .min(other.frames.len());
    let mut mixed = Vec::with_capacity(n);
    for i in 0..n {
        let d = drums.frames[i];
        let b = bass.frames[i];
        let v = vocals.frames[i];
        let o = other.frames[i];
        mixed.push([
            (d[0] + b[0] + v[0] + o[0]).clamp(-1.0, 1.0),
            (d[1] + b[1] + v[1] + o[1]).clamp(-1.0, 1.0),
        ]);
    }
    let full_buf = AudioBuffer::new(drums.sample_rate, mixed);
    let duration_secs = full_buf.duration_secs();

    let mut chroma = [0.0_f32; 12];
    for (i, &val) in parsed.chroma.iter().take(12).enumerate() {
        chroma[i] = val;
    }

    let key = parse_camelot(&parsed.key_camelot);
    let cues = vec![
        CuePoint::new("PickIn", CueKind::Intro, parsed.pick_in_secs),
        CuePoint::new("Drop", CueKind::Drop, parsed.drop_secs),
        CuePoint::new("CleanLoop", CueKind::HotCue(1), parsed.clean_loop_secs),
        CuePoint::new("MixOut", CueKind::MixOut, parsed.mix_out_secs),
    ];

    let analysis = TrackAnalysis {
        bpm: parsed.bpm,
        first_beat_secs: parsed.first_beat_secs,
        key,
        chroma,
        vocal_density: parsed.vocal_density,
        kick_dominance: parsed.kick_dominance,
        energy: parsed.energy,
        rms_db: parsed.rms_db,
        auto_gain: parsed.auto_gain,
        pick_in_secs: parsed.pick_in_secs,
        drop_secs: parsed.drop_secs,
        mix_out_secs: parsed.mix_out_secs,
        clean_loop_secs: parsed.clean_loop_secs,
        bar_vocal_level: parsed.bar_vocals,
        bar_kick_level: parsed.bar_drums,
        bar_is_chorus: parsed.bar_is_chorus,
        cues,
    };

    let stem_name = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track");
    let title = title_override.unwrap_or_else(|| stem_name.to_string());
    let id = stem_name.to_lowercase().replace(' ', "-");
    let metadata = analysis.into_metadata(
        id,
        title,
        "Studio Stems",
        source_path.to_string_lossy().to_string(),
        duration_secs,
    );

    let beat_grid = BeatGrid {
        beat_times: parsed.beat_times,
        fallback_bpm: parsed.bpm,
        first_beat_secs: parsed.first_beat_secs,
    };

    Ok(LoadedTrack {
        metadata,
        analysis,
        buffer: Arc::new(full_buf),
        stems: Some(StemBuffers {
            drums,
            bass,
            vocals,
            other,
        }),
        beat_grid,
        sections: parsed.sections,
        stem_waveforms: Some(parsed.stem_waveforms),
    })
}
