use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dj_audio::analysis::{analyze_buffer, TrackAnalysis};
use dj_audio::deck_player::LoadedTrack;
use dj_audio::io::{load_and_analyze_file, synth_club_demo_track};
use dj_audio::mixer::{AutoDjEngine, TransitionKind};
use dj_audio::stems::{load_track_with_stems, read_cached_analysis_summary};
use dj_audio::ENGINE_SAMPLE_RATE;
use dj_core::planner::EnergyCurve;
use dj_core::rules::DjRules;
use dj_curator::{clean_display_title, MoodProfile};

use crate::web::{
    start_web_server, BoothControl, RadioScheduleBlock, RadioSnapshot, StreamHub, WebServerConfig,
};
use crate::{file_mtime, find_flag, format_rules_summary, has_flag, load_rules_or_default};

const DEFAULT_SCHEDULE_SPEC: &str =
    "deep-melodic:45,groove-techno:45,amsterdam-acid:60,berlin-hypnotic:60,broken-electro:30";

const KNOWN_MOODS: &[&str] = &[
    "amsterdam-acid",
    "berlin-hypnotic",
    "groove-techno",
    "deep-melodic",
    "broken-electro",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowBlock {
    pub mood: String,
    pub duration_mins: u64,
}

#[derive(Debug, Clone)]
pub struct RadioCrateEntry {
    pub path: PathBuf,
    pub title: String,
    pub mood_tag: Option<String>,
    pub analysis: Option<TrackAnalysis>,
}

/// Parses a comma-separated show-block schedule (`mood:minutes,...`).
pub fn parse_schedule(
    spec: Option<&str>,
    explicit_mood: Option<&str>,
    default_block_mins: u64,
) -> Vec<ShowBlock> {
    let mins_default = default_block_mins.max(1);
    if let Some(raw) = spec {
        let mut blocks = Vec::new();
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((mood, mins_str)) = trimmed.split_once(':') {
                let mood = mood.trim().to_string();
                let duration_mins = mins_str
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(mins_default)
                    .max(1);
                if !mood.is_empty() {
                    blocks.push(ShowBlock {
                        mood,
                        duration_mins,
                    });
                }
            } else {
                blocks.push(ShowBlock {
                    mood: trimmed.to_string(),
                    duration_mins: mins_default,
                });
            }
        }
        if !blocks.is_empty() {
            return blocks;
        }
    }

    if let Some(mood) = explicit_mood {
        let cleaned = mood.trim();
        if !cleaned.is_empty() {
            return vec![ShowBlock {
                mood: cleaned.to_string(),
                duration_mins: mins_default,
            }];
        }
    }

    parse_schedule(Some(DEFAULT_SCHEDULE_SPEC), None, mins_default)
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac"
            )
        })
        .unwrap_or(false)
}

fn detect_mood_tag(root: &Path, file_path: &Path) -> Option<String> {
    let rel = file_path.strip_prefix(root).ok()?;
    let mut comps = rel.components();
    let first = comps.next()?.as_os_str().to_str()?.to_ascii_lowercase();
    // Only treat the first component as a mood subfolder if there's a file underneath it.
    comps.next()?;
    if KNOWN_MOODS.contains(&first.as_str()) {
        Some(first)
    } else {
        None
    }
}

fn scan_crate_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let entries = fs::read_dir(root).map_err(|e| format!("read_dir {}: {e}", root.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_audio_file(&path) {
            files.push(path);
        } else if path.is_dir() {
            if let Ok(sub_entries) = fs::read_dir(&path) {
                for sub in sub_entries.flatten() {
                    let sub_path = sub.path();
                    if sub_path.is_file() && is_audio_file(&sub_path) {
                        files.push(sub_path);
                    }
                }
            }
        }
    }
    files.sort();
    Ok(files)
}

pub struct RadioCrateIndex {
    root: PathBuf,
    stems_root: PathBuf,
    entries: Vec<RadioCrateEntry>,
    recent: VecDeque<PathBuf>,
    custom_cooldown: Option<usize>,
    picks: u64,
}

impl RadioCrateIndex {
    pub fn open(
        root: PathBuf,
        stems_root: PathBuf,
        custom_cooldown: Option<usize>,
    ) -> Result<Self, String> {
        let mut idx = Self {
            root,
            stems_root,
            entries: Vec::new(),
            recent: VecDeque::new(),
            custom_cooldown,
            picks: 0,
        };
        idx.refresh()?;
        if idx.entries.is_empty() {
            return Err(format!(
                "No supported audio files (.mp3/.wav/.flac/.ogg/.m4a/.aac) found in {}",
                idx.root.display()
            ));
        }
        Ok(idx)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn loops_completed(&self) -> u64 {
        let n = self.entries.len().max(1) as u64;
        self.picks / n
    }

    pub fn refresh(&mut self) -> Result<usize, String> {
        let paths = scan_crate_files(&self.root)?;
        let existing: HashMap<PathBuf, Option<TrackAnalysis>> = self
            .entries
            .iter()
            .map(|e| (e.path.clone(), e.analysis.clone()))
            .collect();

        let mut next_entries = Vec::with_capacity(paths.len());
        for path in paths {
            let analysis = existing
                .get(&path)
                .cloned()
                .flatten()
                .or_else(|| read_cached_analysis_summary(&path, &self.stems_root));
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown Track");
            let title = clean_display_title(stem);
            let mood_tag = detect_mood_tag(&self.root, &path);
            next_entries.push(RadioCrateEntry {
                path,
                title,
                mood_tag,
                analysis,
            });
        }
        self.entries = next_entries;
        Ok(self.entries.len())
    }

    pub fn update_analysis(&mut self, path: &Path, analysis: TrackAnalysis) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.path == path) {
            entry.analysis = Some(analysis);
        }
    }

    fn effective_cooldown(&self) -> usize {
        if self.entries.len() <= 1 {
            return 0;
        }
        let max_safe = self.entries.len() - 1;
        let auto = (self.entries.len() / 2).clamp(1, 32);
        self.custom_cooldown.unwrap_or(auto).min(max_safe)
    }

    pub fn pick_next(
        &mut self,
        active: Option<&LoadedTrack>,
        active_mood: &str,
        curve: &EnergyCurve,
        rules: &DjRules,
    ) -> Option<RadioCrateEntry> {
        if self.entries.is_empty() {
            return None;
        }

        let cooldown = self.effective_cooldown();
        while self.recent.len() > cooldown {
            self.recent.pop_front();
        }
        let blocked: HashSet<&PathBuf> = self.recent.iter().collect();

        // Tier 1: Off-cooldown entries matching the current show block's mood subfolder.
        let mut pool: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                !blocked.contains(&e.path) && e.mood_tag.as_deref() == Some(active_mood)
            })
            .map(|(i, _)| i)
            .collect();

        // Tier 2: Any off-cooldown entry in the crate.
        if pool.is_empty() {
            pool = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !blocked.contains(&e.path))
                .map(|(i, _)| i)
                .collect();
        }

        // Tier 3: Full crate fallback (only reachable when crate has 1 track).
        if pool.is_empty() {
            pool = (0..self.entries.len()).collect();
        }

        let cycle_pos = (self.picks % (self.entries.len().max(1) as u64)) as f32
            / self.entries.len().max(1) as f32;
        let target_energy = curve.target_at(cycle_pos);
        let ascending = curve.is_ascending(cycle_pos);

        let chosen_idx = if let Some(curr) = active {
            pool.into_iter()
                .max_by(|&a, &b| {
                    let sa = score_radio_candidate(
                        curr,
                        &self.entries[a],
                        active_mood,
                        target_energy,
                        ascending,
                        rules,
                        self.picks,
                        a,
                    );
                    let sb = score_radio_candidate(
                        curr,
                        &self.entries[b],
                        active_mood,
                        target_energy,
                        ascending,
                        rules,
                        self.picks,
                        b,
                    );
                    sa.total_cmp(&sb)
                })
                .unwrap_or(0)
        } else {
            // Opener: prefer lowest BPM / closest to opening target energy within pool.
            pool.into_iter()
                .max_by(|&a, &b| {
                    let sa =
                        score_radio_opener(&self.entries[a], active_mood, target_energy, rules);
                    let sb =
                        score_radio_opener(&self.entries[b], active_mood, target_energy, rules);
                    sa.total_cmp(&sb)
                })
                .unwrap_or(0)
        };

        let chosen = self.entries[chosen_idx].clone();
        if cooldown > 0 {
            self.recent.push_back(chosen.path.clone());
            while self.recent.len() > cooldown {
                self.recent.pop_front();
            }
        }
        self.picks += 1;
        Some(chosen)
    }
}

fn score_radio_opener(
    entry: &RadioCrateEntry,
    active_mood: &str,
    target_energy: f32,
    rules: &DjRules,
) -> f32 {
    let mut score = if entry.mood_tag.as_deref() == Some(active_mood) {
        0.25
    } else {
        0.0
    };
    if let Some(an) = &entry.analysis {
        let energy_fit = 1.0 - (an.energy - target_energy).abs();
        let bpm_in_window = if an.bpm >= rules.min_bpm - 4.0 && an.bpm <= rules.max_bpm + 4.0 {
            0.25
        } else {
            -0.15
        };
        let bpm_calm = -((an.bpm - rules.min_bpm).max(0.0) / 36.0).min(0.35);
        score += energy_fit * 0.65 + bpm_in_window + bpm_calm;
    }
    score
}

#[allow(clippy::too_many_arguments)]
fn score_radio_candidate(
    curr: &LoadedTrack,
    cand: &RadioCrateEntry,
    active_mood: &str,
    target_energy: f32,
    ascending: bool,
    rules: &DjRules,
    picks: u64,
    salt: usize,
) -> f32 {
    let mut score = if cand.mood_tag.as_deref() == Some(active_mood) {
        0.18
    } else {
        0.0
    };

    if let Some(an) = &cand.analysis {
        let rigidity = curr.analysis.harmonic_rigidity.max(an.harmonic_rigidity);
        let harm = curr
            .analysis
            .key
            .directional_compatibility(an.key, ascending, rigidity);
        let bpm_gap = dj_core::transition::octave_safe_bpm_gap_pct(curr.analysis.bpm, an.bpm);
        let bpm_score = (1.0 - bpm_gap * 8.0).clamp(0.0, 1.0);
        let energy_score = (1.0 - (an.energy - target_energy).abs()).clamp(0.0, 1.0);

        score += harm * 0.42 + bpm_score * 0.34 + energy_score * 0.24;

        let bpm_diff = (an.bpm - curr.analysis.bpm).abs();
        if rules.tempo_cluster_ordering && bpm_diff > rules.max_bpm_jump_preferred {
            score -= ((bpm_diff - rules.max_bpm_jump_preferred) / 10.0).clamp(0.0, 0.45);
        }

        let timbre_delta = (an.sub_to_mid_db - curr.analysis.sub_to_mid_db).abs();
        if timbre_delta > 6.0 {
            score -= ((timbre_delta - 6.0) / 14.0).clamp(0.0, 0.22);
        }

        if curr.analysis.vocal_density >= rules.vocal_density_threshold
            && an.vocal_density >= rules.vocal_density_threshold
        {
            score -= 0.22;
        }
    } else {
        score += 0.35;
    }

    // Tiny deterministic rotation jitter prevents identical tie-breaking across infinite loops.
    let hash = picks
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add((salt as u64).wrapping_mul(1_442_695_040_888_963_407));
    let jitter = ((hash >> 48) as f32 / 65_536.0) * 0.03;
    score + jitter
}

fn resolve_ffmpeg_binary() -> PathBuf {
    if let Ok(custom) = std::env::var("FFMPEG_PATH") {
        let p = PathBuf::from(custom);
        if p.exists() {
            return p;
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let packages = PathBuf::from(local_app)
                .join("Microsoft")
                .join("WinGet")
                .join("Packages");
            if let Ok(entries) = fs::read_dir(&packages) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.contains("ffmpeg") {
                        if let Some(found) = find_exe_recursive(&entry.path(), "ffmpeg.exe", 3) {
                            return found;
                        }
                    }
                }
            }
        }
    }
    PathBuf::from("ffmpeg")
}

#[cfg(windows)]
fn find_exe_recursive(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(target))
                .unwrap_or(false)
        {
            return Some(p);
        } else if p.is_dir() {
            if let Some(found) = find_exe_recursive(&p, target, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

struct ManagedFfmpeg {
    child: Child,
    stdin: ChildStdin,
}

fn spawn_mp3_encoder(
    ffmpeg_bin: &Path,
    bitrate_kbps: u16,
    hub: Arc<StreamHub>,
) -> Result<ManagedFfmpeg, String> {
    let mut child = Command::new(ffmpeg_bin)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "s16le",
            "-ar",
            "44100",
            "-ac",
            "2",
            "-i",
            "pipe:0",
            "-c:a",
            "libmp3lame",
            "-b:a",
            &format!("{bitrate_kbps}k"),
            "-write_xing",
            "0",
            "-id3v2_version",
            "0",
            "-f",
            "mp3",
            "-flush_packets",
            "1",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| {
            format!(
                "failed to spawn ffmpeg MP3 encoder ({}): {e}",
                ffmpeg_bin.display()
            )
        })?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;

    thread::spawn(move || {
        let mut buf = [0u8; 2048];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk: Arc<[u8]> = Arc::from(&buf[..n]);
            hub.publish(chunk);
        }
    });

    Ok(ManagedFfmpeg { child, stdin })
}

fn spawn_rtmp_pusher(
    ffmpeg_bin: &Path,
    rtmp_url: &str,
    visual_path: Option<&Path>,
    bitrate_kbps: u16,
) -> Result<ManagedFfmpeg, String> {
    let mut cmd = Command::new(ffmpeg_bin);
    cmd.args(["-hide_banner", "-loglevel", "warning", "-re"]);
    if let Some(vis) = visual_path {
        let is_img = vis
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "webp"
                )
            })
            .unwrap_or(false);
        if is_img {
            cmd.args(["-loop", "1", "-framerate", "24", "-i"]);
        } else {
            cmd.args(["-stream_loop", "-1", "-i"]);
        }
        cmd.arg(vis);
    } else {
        cmd.args(["-f", "lavfi", "-i", "color=c=#07080b:s=1280x720:r=24"]);
    }

    cmd.args([
        "-f",
        "s16le",
        "-ar",
        "44100",
        "-ac",
        "2",
        "-i",
        "pipe:0",
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-tune",
        "zerolatency",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "48",
        "-b:v",
        "1800k",
        "-c:a",
        "aac",
        "-b:a",
        &format!("{bitrate_kbps}k"),
        "-ar",
        "44100",
        "-f",
        "flv",
        rtmp_url,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::inherit());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn ffmpeg RTMP broadcast: {e}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "RTMP ffmpeg stdin unavailable".to_string())?;
    Ok(ManagedFfmpeg { child, stdin })
}

fn spawn_realtime_pump(
    engine: Arc<Mutex<AutoDjEngine>>,
    hub: Arc<StreamHub>,
    bitrate_kbps: u16,
    rtmp_url: Option<String>,
    visual_path: Option<PathBuf>,
    running: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let ffmpeg_bin = resolve_ffmpeg_binary();
        let mut mp3_proc: Option<ManagedFfmpeg> = None;
        let mut rtmp_proc: Option<ManagedFfmpeg> = None;
        let mut last_mp3_retry: Option<Instant> = None;
        let mut last_rtmp_retry: Option<Instant> = None;

        const BLOCK_FRAMES: usize = 1024;
        let block_dur =
            Duration::from_secs_f64(BLOCK_FRAMES as f64 / f64::from(ENGINE_SAMPLE_RATE));
        let mut audio_block = vec![[0.0_f32; 2]; BLOCK_FRAMES];
        let mut pcm_bytes = vec![0u8; BLOCK_FRAMES * 4];
        let mut next_tick = Instant::now();

        while running.load(Ordering::Relaxed) {
            // Pace strictly to 44.1 kHz wall-clock time without drifting.
            let now = Instant::now();
            if next_tick > now {
                thread::sleep(next_tick - now);
            } else if now.duration_since(next_tick) > Duration::from_millis(250) {
                next_tick = now;
            }
            next_tick += block_dur;

            if let Ok(mut eng) = engine.lock() {
                eng.process_block(&mut audio_block);
            } else {
                audio_block.fill([0.0, 0.0]);
            }

            for (i, &[l, r]) in audio_block.iter().enumerate() {
                let li = (l.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                let ri = (r.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                let lb = li.to_le_bytes();
                let rb = ri.to_le_bytes();
                let o = i * 4;
                pcm_bytes[o] = lb[0];
                pcm_bytes[o + 1] = lb[1];
                pcm_bytes[o + 2] = rb[0];
                pcm_bytes[o + 3] = rb[1];
            }

            if mp3_proc.is_none()
                && last_mp3_retry.is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
            {
                last_mp3_retry = Some(Instant::now());
                match spawn_mp3_encoder(&ffmpeg_bin, bitrate_kbps, Arc::clone(&hub)) {
                    Ok(proc) => mp3_proc = Some(proc),
                    Err(err) => eprintln!("[radio mp3 encoder] {err}"),
                }
            }
            if let Some(proc) = &mut mp3_proc {
                if proc.stdin.write_all(&pcm_bytes).is_err() {
                    let _ = proc.child.kill();
                    let _ = proc.child.wait();
                    mp3_proc = None;
                }
            }

            if let Some(url) = &rtmp_url {
                if rtmp_proc.is_none()
                    && last_rtmp_retry.is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                {
                    last_rtmp_retry = Some(Instant::now());
                    match spawn_rtmp_pusher(&ffmpeg_bin, url, visual_path.as_deref(), bitrate_kbps)
                    {
                        Ok(proc) => rtmp_proc = Some(proc),
                        Err(err) => eprintln!("[radio rtmp pusher] {err}"),
                    }
                }
                if let Some(proc) = &mut rtmp_proc {
                    if proc.stdin.write_all(&pcm_bytes).is_err() {
                        let _ = proc.child.kill();
                        let _ = proc.child.wait();
                        rtmp_proc = None;
                    }
                }
            }
        }

        if let Some(mut proc) = mp3_proc {
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
        if let Some(mut proc) = rtmp_proc {
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
    });
}

fn synth_radio_track(step: u64, mood_slug: &str) -> LoadedTrack {
    let (bpm_base, root_hz, label) = match mood_slug {
        "deep-melodic" => (126.0_f32, 220.0_f32, "Deep Horizon"),
        "groove-techno" => (134.0, 246.94, "Warehouse Tool"),
        "berlin-hypnotic" => (132.0, 196.0, "Tresor Pulse"),
        "broken-electro" => (130.0, 261.63, "Electro Circuit"),
        _ => (138.0, 220.0, "Canal Acid"),
    };
    let bpm = bpm_base + ((step % 5) as f32) * 1.5;
    let freq = root_hz * 2.0_f32.powf(((step % 4) as f32) * 2.0 / 12.0);
    let buf = synth_club_demo_track(bpm, freq, 44.0, (step.wrapping_add(1)) as u32);
    let analysis = analyze_buffer(&buf);
    let id = format!("radio-synth-{step}");
    let title = format!("{label} #{:03}", step + 1);
    let meta = analysis.into_metadata(
        id,
        title,
        "dj-orchestrator",
        format!("synth://radio/{step}"),
        buf.duration_secs(),
    );
    LoadedTrack::from_stereo(meta, analysis, Arc::new(buf))
}

fn build_schedule_view(blocks: &[ShowBlock], active_idx: usize) -> Vec<RadioScheduleBlock> {
    blocks
        .iter()
        .enumerate()
        .map(|(i, b)| RadioScheduleBlock {
            mood: b.mood.clone(),
            duration_mins: b.duration_mins,
            active: i == active_idx,
        })
        .collect()
}

pub fn run_radio(args: &[String]) {
    let local_dir = find_flag(args, "--local-dir").map(PathBuf::from);
    let synth_demo = has_flag(args, "--synth-demo") || local_dir.is_none();
    let rules_path = find_flag(args, "--rules")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("rules.md"));
    let bind_addr = find_flag(args, "--bind").unwrap_or_else(|| "127.0.0.1".to_string());
    let port: u16 = find_flag(args, "--port")
        .and_then(|v| v.parse().ok())
        .unwrap_or(7777);
    let bitrate_kbps: u16 = find_flag(args, "--bitrate")
        .and_then(|v| v.parse().ok())
        .unwrap_or(192)
        .clamp(96, 320);
    let station_name = find_flag(args, "--station")
        .unwrap_or_else(|| "DJ-ORCHESTRATOR // 24/7 CLUB RADIO".to_string());
    let schedule_spec = find_flag(args, "--schedule");
    let explicit_mood = find_flag(args, "--mood");
    let block_mins: u64 = find_flag(args, "--block-mins")
        .and_then(|v| v.parse().ok())
        .unwrap_or(45);
    let custom_cooldown: Option<usize> = find_flag(args, "--cooldown").and_then(|v| v.parse().ok());
    let max_track_secs: Option<f64> =
        find_flag(args, "--max-track-secs").and_then(|v| v.parse().ok());
    let public_readonly = has_flag(args, "--public-readonly");
    let stereo_only = has_flag(args, "--stereo-only");
    let admin_token =
        find_flag(args, "--admin-token").or_else(|| std::env::var("DJ_RADIO_ADMIN_TOKEN").ok());
    let rtmp_url =
        find_flag(args, "--rtmp-url").or_else(|| std::env::var("DJ_RADIO_RTMP_URL").ok());
    let visual_path = find_flag(args, "--visual").map(PathBuf::from);

    let (mut rules, mut last_rules_mtime) = load_rules_or_default(&rules_path);
    let schedule = parse_schedule(
        schedule_spec.as_deref(),
        explicit_mood.as_deref(),
        block_mins,
    );
    let mut block_idx = 0usize;
    let mut block_started = Instant::now();
    let mut mood = MoodProfile::from_input_with_source(&schedule[0].mood, rules.source_mode);

    let stems_root = PathBuf::from("audio").join("stems");
    let mut crate_index = if let Some(dir) = local_dir.filter(|_| !synth_demo) {
        match RadioCrateIndex::open(dir, stems_root.clone(), custom_cooldown) {
            Ok(idx) => Some(idx),
            Err(err) => {
                eprintln!("Failed to open radio crate: {err}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };

    let crate_size = crate_index.as_ref().map(|c| c.len()).unwrap_or(0);

    println!("=== dj-orchestrator 24/7 ZERO-TOKEN RADIO ===");
    println!("Station:  {station_name}");
    println!(
        "Source:   {}",
        if synth_demo {
            "Continuous PolyBLEP Club Synth Demo (0 local files)".to_string()
        } else {
            format!("Local crate ({crate_size} tracks, lazy stem loader)")
        }
    );
    println!(
        "Schedule: {}",
        schedule
            .iter()
            .map(|b| format!("{}:{}m", b.mood, b.duration_mins))
            .collect::<Vec<_>>()
            .join(" -> ")
    );
    println!("Rules:    {}", format_rules_summary(&rules_path, &rules));

    let mut engine_inner = AutoDjEngine::with_rules(mood.mix_style.clone(), rules.clone());
    engine_inner.set_max_track_play_secs(max_track_secs);
    let engine = Arc::new(Mutex::new(engine_inner));
    let stream_hub = Arc::new(StreamHub::new());

    let initial_radio = RadioSnapshot {
        enabled: true,
        station_name: station_name.clone(),
        stream_path: "/stream".to_string(),
        bitrate_kbps,
        listeners: 0,
        crate_size,
        loops_completed: 0,
        block_index: 0,
        block_remaining_secs: schedule[0].duration_mins * 60,
        public_readonly,
        schedule: build_schedule_view(&schedule, 0),
    };

    let booth = Arc::new(Mutex::new(BoothControl {
        engine: Arc::clone(&engine),
        mood_slug: mood.slug.clone(),
        mood_description: mood.description.clone(),
        source_mode: if synth_demo {
            "radio-synth".to_string()
        } else {
            "radio-crate".to_string()
        },
        rules_summary: format_rules_summary(&rules_path, &rules),
        lookahead: 2,
        local_mode: true,
        prefetch: Default::default(),
        radio: initial_radio,
        pending_mood_change: None,
        cached_json: String::new(),
        cached_at: None,
    }));

    let server_cfg = WebServerConfig {
        bind_addr: bind_addr.clone(),
        port,
        public_readonly,
        admin_token,
        stream_hub: Some(Arc::clone(&stream_hub)),
        radio_homepage: true,
    };

    match start_web_server(server_cfg, Arc::clone(&booth)) {
        Ok(url) => {
            println!("Radio Web Player: {url}/  (or {url}/radio)");
            println!("Live MP3 Stream:  {url}/stream ({bitrate_kbps} kbps)");
            println!("Booth Controls:   {url}/booth");
            if let Some(ref rtmp) = rtmp_url {
                let redacted = rtmp
                    .rsplit_once('/')
                    .map(|(prefix, _)| format!("{prefix}/***"))
                    .unwrap_or_else(|| "rtmp://***".to_string());
                println!("RTMP Broadcast:   {redacted}");
            }
            println!();
        }
        Err(err) => {
            eprintln!("Failed to start radio HTTP server: {err}");
            std::process::exit(1);
        }
    }

    let mut synth_step = 0u64;
    // Pre-seed opener + 1 lookahead track so playback starts instantaneously on beat 1.
    for _ in 0..2 {
        let active_copy = engine.lock().ok().and_then(|g| g.active_track_copy());
        if let Some(track) = load_next_radio_track(
            crate_index.as_mut(),
            &stems_root,
            stereo_only,
            active_copy.as_ref(),
            &mood,
            &rules,
            &mut synth_step,
        ) {
            println!(
                "  [ON DECK] {} ({:.1} BPM, {}, sub/mid {:+.1}dB)",
                track.metadata.title,
                track.analysis.bpm,
                track.analysis.key,
                track.analysis.sub_to_mid_db
            );
            if let Ok(mut eng) = engine.lock() {
                eng.enqueue_planned(
                    track,
                    TransitionKind::SeamlessThread,
                    format!("Radio block · {}", mood.slug),
                );
            }
        }
    }

    let running = Arc::new(AtomicBool::new(true));
    spawn_realtime_pump(
        Arc::clone(&engine),
        Arc::clone(&stream_hub),
        bitrate_kbps,
        rtmp_url,
        visual_path,
        Arc::clone(&running),
    );

    let mut tick = 0u64;
    loop {
        thread::sleep(Duration::from_millis(500));
        tick += 1;

        // 1. Hot-reload rules.md every 2s.
        if tick.is_multiple_of(4) {
            let current_mtime = file_mtime(&rules_path);
            if current_mtime.is_some() && current_mtime != last_rules_mtime {
                if let Ok(updated) = DjRules::load_from_file(&rules_path) {
                    last_rules_mtime = current_mtime;
                    rules = updated;
                    let summary = format_rules_summary(&rules_path, &rules);
                    println!("\n>> [RADIO RULES HOT-RELOADED] {summary}");
                    if let Ok(mut eng) = engine.lock() {
                        eng.apply_rules(rules.clone());
                    }
                    if let Ok(mut ctx) = booth.lock() {
                        ctx.rules_summary = summary;
                    }
                }
            }
        }

        // 2. Periodically rescan local crate folder every 60s so newly added tracks join live.
        if tick.is_multiple_of(120) {
            if let Some(idx) = crate_index.as_mut() {
                let _ = idx.refresh();
            }
        }

        // 3. Middle Loop: advance show block schedule automatically when block timer expires.
        let block_dur_secs = schedule[block_idx].duration_mins * 60;
        let elapsed_secs = block_started.elapsed().as_secs();
        if schedule.len() > 1 && elapsed_secs >= block_dur_secs {
            block_idx = (block_idx + 1) % schedule.len();
            block_started = Instant::now();
            mood =
                MoodProfile::from_input_with_source(&schedule[block_idx].mood, rules.source_mode);
            println!(
                "\n>> [SHOW BLOCK ROTATION] Block {}/{} -> {} ({}m) — {}",
                block_idx + 1,
                schedule.len(),
                mood.slug,
                schedule[block_idx].duration_mins,
                mood.description
            );
            if let Ok(mut eng) = engine.lock() {
                eng.set_mix_style(mood.mix_style.clone());
            }
            if let Ok(mut ctx) = booth.lock() {
                ctx.mood_slug = mood.slug.clone();
                ctx.mood_description = mood.description.clone();
            }
        }

        // 4. Optional manual mood override from authorized Booth UI.
        let requested_mood = booth
            .lock()
            .ok()
            .and_then(|mut ctx| ctx.pending_mood_change.take());
        if let Some(new_mood_str) = requested_mood {
            mood = MoodProfile::from_input_with_source(&new_mood_str, rules.source_mode);
            block_started = Instant::now();
            println!(
                "\n>> [RADIO MOOD OVERRIDE] {} — {}",
                mood.slug, mood.description
            );
            if let Ok(mut eng) = engine.lock() {
                eng.set_mix_style(mood.mix_style.clone());
                eng.clear_queue();
            }
            if let Ok(mut ctx) = booth.lock() {
                ctx.mood_slug = mood.slug.clone();
                ctx.mood_description = mood.description.clone();
            }
        }

        // 5. Inner Loop: drain retired tracks off the audio thread & keep 2 tracks buffered ahead.
        let (snap, active_copy, retired) = match engine.lock() {
            Ok(mut guard) => (
                guard.snapshot(),
                guard.active_track_copy(),
                guard.drain_retired_tracks(),
            ),
            Err(_) => continue,
        };
        drop(retired);

        if snap.queued_count < 2 {
            if let Some(track) = load_next_radio_track(
                crate_index.as_mut(),
                &stems_root,
                stereo_only,
                active_copy.as_ref(),
                &mood,
                &rules,
                &mut synth_step,
            ) {
                println!(
                    ">> [RADIO QUEUED] {} ({:.1} BPM, {}, sub/mid {:+.1}dB) · block={}",
                    track.metadata.title,
                    track.analysis.bpm,
                    track.analysis.key,
                    track.analysis.sub_to_mid_db,
                    mood.slug
                );
                if let Ok(mut eng) = engine.lock() {
                    eng.enqueue_planned(
                        track,
                        TransitionKind::SeamlessThread,
                        format!("Radio block · {}", mood.slug),
                    );
                }
            }
        }

        // 6. Publish fresh RadioSnapshot to Web UI & SSE clients.
        let cur_dur = schedule[block_idx].duration_mins * 60;
        let rem_secs = cur_dur.saturating_sub(block_started.elapsed().as_secs());
        let listeners = stream_hub.listener_count();
        let (cur_crate_size, loops_completed) = match crate_index.as_ref() {
            Some(idx) => (idx.len(), idx.loops_completed()),
            None => (0, synth_step / 4),
        };
        if let Ok(mut ctx) = booth.lock() {
            ctx.radio.listeners = listeners;
            ctx.radio.crate_size = cur_crate_size;
            ctx.radio.loops_completed = loops_completed;
            ctx.radio.block_index = block_idx;
            ctx.radio.block_remaining_secs = rem_secs;
            ctx.radio.schedule = build_schedule_view(&schedule, block_idx);
        }

        if tick.is_multiple_of(20) {
            println!(
                "[RADIO | {} | BAR {:03}.{} | {:.1} BPM | {} | LISTENERS {} | LOOPS {} | NEXT BLOCK IN {}m{}s]",
                mood.slug,
                snap.bar,
                snap.beat_in_bar,
                snap.master_bpm,
                snap.phase,
                listeners,
                loops_completed,
                rem_secs / 60,
                rem_secs % 60
            );
        }
    }
}

fn load_next_radio_track(
    crate_index: Option<&mut RadioCrateIndex>,
    stems_root: &Path,
    stereo_only: bool,
    active: Option<&LoadedTrack>,
    mood: &MoodProfile,
    rules: &DjRules,
    synth_step: &mut u64,
) -> Option<LoadedTrack> {
    let Some(idx) = crate_index else {
        let track = synth_radio_track(*synth_step, &mood.slug);
        *synth_step += 1;
        return Some(track);
    };

    let entry = idx.pick_next(active, &mood.slug, &mood.energy_curve, rules)?;
    let loaded = if stereo_only {
        load_and_analyze_file(&entry.path, Some(entry.title.clone()))
    } else {
        load_track_with_stems(&entry.path, stems_root, Some(entry.title.clone()))
    };

    match loaded {
        Ok(mut track) => {
            track.metadata.title = clean_display_title(&track.metadata.title);
            idx.update_analysis(&entry.path, track.analysis.clone());
            Some(track)
        }
        Err(err) => {
            eprintln!("[radio crate skip] {}: {err}", entry.path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_entry(name: &str, mood_tag: Option<&str>, bpm: f32) -> RadioCrateEntry {
        let mut analysis = TrackAnalysis {
            bpm,
            first_beat_secs: 0.0,
            bar_times: vec![0.0, 2.0, 4.0],
            key: dj_core::track::CamelotKey::new(8, dj_core::track::CamelotMode::A).unwrap(),
            chroma: [1.0 / 12.0; 12],
            vocal_density: 0.1,
            kick_dominance: 0.8,
            sub_to_mid_db: 10.0,
            low_mono_corr: 0.99,
            four_on_floor_score: 0.85,
            harmonic_rigidity: 0.5,
            sub_rumble_ratio: 0.45,
            energy: 0.72,
            rms_db: -11.5,
            auto_gain: 1.0,
            pick_in_secs: 0.0,
            drop_secs: 16.0,
            mix_out_secs: 120.0,
            clean_loop_secs: 16.0,
            bar_vocal_level: vec![0.1; 4],
            bar_kick_level: vec![0.8; 4],
            bar_is_chorus: vec![false; 4],
            cues: Vec::new(),
        };
        analysis.energy = (0.55 + (bpm - 126.0) / 40.0).clamp(0.4, 0.95);
        RadioCrateEntry {
            path: PathBuf::from(format!("crate/{name}.mp3")),
            title: name.to_string(),
            mood_tag: mood_tag.map(str::to_string),
            analysis: Some(analysis),
        }
    }

    #[test]
    fn parses_default_and_custom_radio_schedules() {
        let def = parse_schedule(None, None, 45);
        assert_eq!(def.len(), 5);
        assert_eq!(def[0].mood, "deep-melodic");
        assert_eq!(def[2].mood, "amsterdam-acid");

        let custom = parse_schedule(Some("amsterdam-acid:20, berlin-hypnotic:35"), None, 45);
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[0].duration_mins, 20);
        assert_eq!(custom[1].mood, "berlin-hypnotic");
        assert_eq!(custom[1].duration_mins, 35);
    }

    #[test]
    fn anti_repeat_cooldown_cycles_all_tracks_without_back_to_back_repeats() {
        let mut idx = RadioCrateIndex {
            root: PathBuf::from("crate"),
            stems_root: PathBuf::from("audio/stems"),
            entries: vec![
                dummy_entry("t1", None, 130.0),
                dummy_entry("t2", None, 132.0),
                dummy_entry("t3", None, 134.0),
                dummy_entry("t4", None, 136.0),
            ],
            recent: VecDeque::new(),
            custom_cooldown: Some(2),
            picks: 0,
        };
        let curve = EnergyCurve::ClubArc {
            start: 0.58,
            peak: 0.90,
            end: 0.68,
            wave_amp: 0.08,
            cycles: 2.0,
        };
        let rules = DjRules::default();

        let mut last = None;
        for _ in 0..12 {
            let picked = idx
                .pick_next(None, "amsterdam-acid", &curve, &rules)
                .expect("should always pick");
            assert_ne!(
                last.as_ref(),
                Some(&picked.path),
                "never repeat back-to-back"
            );
            last = Some(picked.path);
        }
        assert_eq!(idx.loops_completed(), 3);
    }

    #[test]
    fn mood_tagged_crate_prioritizes_active_show_block() {
        let mut idx = RadioCrateIndex {
            root: PathBuf::from("crate"),
            stems_root: PathBuf::from("audio/stems"),
            entries: vec![
                dummy_entry("acid-1", Some("amsterdam-acid"), 138.0),
                dummy_entry("berlin-1", Some("berlin-hypnotic"), 132.0),
                dummy_entry("deep-1", Some("deep-melodic"), 126.0),
            ],
            recent: VecDeque::new(),
            custom_cooldown: Some(1),
            picks: 0,
        };
        let curve = EnergyCurve::ClubArc {
            start: 0.58,
            peak: 0.90,
            end: 0.68,
            wave_amp: 0.08,
            cycles: 2.0,
        };
        let rules = DjRules::default();

        let picked = idx
            .pick_next(None, "berlin-hypnotic", &curve, &rules)
            .expect("should pick berlin track");
        assert_eq!(picked.title, "berlin-1");
    }
}
