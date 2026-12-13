use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dj_audio::analysis::chroma_similarity;
use dj_audio::deck_player::LoadedTrack;
use dj_audio::mixer::TransitionKind;
use dj_audio::stems::load_track_with_stems;
use dj_core::planner::{EnergyCurve, HarmonicEnergySelector, TrackSelector};
use dj_core::rules::DjRules;
use dj_core::track::{TrackId, TrackMetadata};
use serde::{Deserialize, Serialize};

use crate::mood::MoodProfile;

/// Current download/analysis status of an upcoming song slot in the rolling lookahead queue.
#[derive(Debug, Clone)]
pub struct DownloadStatus {
    pub query: String,
    pub state: String,
}

/// Structured metadata for a downloaded & analyzed track waiting in the rolling lookahead queue.
#[derive(Debug, Clone, Serialize)]
pub struct UpcomingTrack {
    pub title: String,
    pub bpm: f32,
    pub key: String,
    pub energy: f32,
    pub duration_secs: f64,
    pub source_query: String,
}

/// Shared rolling-prefetch state readable by the live CLI HUD and Web UI.
#[derive(Debug, Default, Clone)]
pub struct PrefetchState {
    pub target_lookahead: usize,
    pub downloaded_total: usize,
    pub currently_downloading: Option<String>,
    pub last_error: Option<String>,
    pub upcoming_titles: Vec<String>,
    pub upcoming_tracks: Vec<UpcomingTrack>,
}

/// Cleans yt-dlp restricted filenames like `Acid_Tunnel_-_Original_Mix [abc123]` into readable titles.
pub fn clean_display_title(raw: &str) -> String {
    let without_id = match raw.rfind(" [") {
        Some(idx) if raw.ends_with(']') => &raw[..idx],
        _ => raw,
    };
    let spaced = without_id.replace('_', " ");
    let collapsed: String = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        raw.to_string()
    } else {
        collapsed
    }
}

/// A decoded & analyzed track produced by the background curator ready to enter the mixer.
#[derive(Debug, Clone)]
pub struct TrackReady {
    pub track: LoadedTrack,
    pub source_query: String,
}

/// Curator's selection decision honoring `rules.md` (directional harmony, tempo continuity,
/// timbral cohesion, and vocal-cooldown discipline).
#[derive(Debug, Clone)]
pub struct TrackSelection {
    pub track: LoadedTrack,
    pub source_query: String,
    pub kind: TransitionKind,
    pub reason: String,
    pub is_surprise: bool,
}

/// Background thread handle that continuously downloads & analyzes songs so `target_lookahead`
/// (default: 5) songs are always queued ahead according to the active mood.
pub struct RollingDownloaderHandle {
    ready_buffer: Arc<Mutex<VecDeque<TrackReady>>>,
    state: Arc<Mutex<PrefetchState>>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl RollingDownloaderHandle {
    pub fn start(
        mood: MoodProfile,
        download_root: PathBuf,
        lookahead: usize,
        engine_queue_depth: Arc<Mutex<usize>>,
    ) -> Self {
        let ready_buffer: Arc<Mutex<VecDeque<TrackReady>>> = Arc::new(Mutex::new(VecDeque::new()));
        let state = Arc::new(Mutex::new(PrefetchState {
            target_lookahead: lookahead.max(1),
            ..PrefetchState::default()
        }));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let buf_clone = Arc::clone(&ready_buffer);
        let state_clone = Arc::clone(&state);
        let stop_clone = Arc::clone(&stop_flag);

        let worker = thread::spawn(move || {
            run_prefetch_loop(
                mood,
                download_root,
                lookahead.max(1),
                engine_queue_depth,
                buf_clone,
                state_clone,
                stop_clone,
            );
        });

        Self {
            ready_buffer,
            state,
            stop_flag,
            worker: Some(worker),
        }
    }

    /// Selects the highest-compatibility next track honoring `rules.md`:
    /// - Directional Camelot harmony weighted by harmonic rigidity + 12-bin chroma continuity
    /// - Octave-safe BPM continuity + tempo-cluster penalty
    /// - Multi-scale energy arc tracking + sub-to-mid timbral continuity
    /// - Vocal-cooldown guard preventing back-to-back vocal-heavy saturation
    pub fn pop_best_next_with_rules(
        &self,
        current: Option<&LoadedTrack>,
        rules: &DjRules,
        played: &HashSet<TrackId>,
        target_energy: f32,
        tracks_since_surprise: usize,
        mix_step: usize,
    ) -> Option<TrackSelection> {
        let mut guard = self.ready_buffer.lock().ok()?;
        if guard.is_empty() {
            return None;
        }

        let Some(curr) = current else {
            let first = guard.pop_front()?;
            if let Ok(mut st) = self.state.lock() {
                sync_upcoming_state(&mut st, &guard);
            }
            return Some(TrackSelection {
                track: first.track,
                source_query: first.source_query,
                kind: TransitionKind::SeamlessThread,
                reason: "Set opener".to_string(),
                is_surprise: false,
            });
        };

        let unplayed: Vec<usize> = guard
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.track.metadata.id != curr.metadata.id && !played.contains(&r.track.metadata.id)
            })
            .map(|(i, _)| i)
            .collect();
        let pool: Vec<usize> = if unplayed.is_empty() {
            (0..guard.len()).collect()
        } else {
            unplayed
        };

        let ascending = target_energy >= curr.analysis.energy - 0.04;
        let mut scored: Vec<(usize, f32, f32, f32)> = pool
            .iter()
            .map(|&idx| {
                let cand = &guard[idx].track;
                let (total, chroma, harm) =
                    score_candidate_pair(curr, cand, target_energy, ascending, rules);
                (idx, total, chroma, harm)
            })
            .collect();

        scored.sort_by(|a, b| b.1.total_cmp(&a.1));

        let contrast_allowed = tracks_since_surprise >= rules.min_tracks_between_surprises
            && rules.wordplay_surprise_chance > 0.0;

        // If contrast quick-cut is explicitly configured, pick the #2 compatible runner-up
        // (NEVER the worst track in the crate!) with a Beat-1 ContrastCut trigger.
        let pseudo_roll = deterministic_unit_roll(mix_step, curr.metadata.title.len(), guard.len());
        if contrast_allowed && scored.len() >= 2 && pseudo_roll < rules.wordplay_surprise_chance {
            let (idx, _, best_chroma, _) = scored[1];
            let chosen = guard.remove(idx)?;
            if let Ok(mut st) = self.state.lock() {
                sync_upcoming_state(&mut st, &guard);
            }
            return Some(TrackSelection {
                track: chosen.track,
                source_query: chosen.source_query,
                kind: TransitionKind::ContrastCut,
                reason: format!("Beat-1 contrast cut · Chroma {:.0}%", best_chroma * 100.0),
                is_surprise: true,
            });
        }

        let (best_idx, _, best_chroma, _) = scored[0];
        let chosen = guard.remove(best_idx)?;
        if let Ok(mut st) = self.state.lock() {
            sync_upcoming_state(&mut st, &guard);
        }
        let reason = format!(
            "Club flow · Chroma {:.0}% · {} -> {} · {:.1} -> {:.1} BPM",
            best_chroma * 100.0,
            curr.analysis.key,
            chosen.track.analysis.key,
            curr.analysis.bpm,
            chosen.track.analysis.bpm,
        );
        Some(TrackSelection {
            track: chosen.track,
            source_query: chosen.source_query,
            kind: TransitionKind::SeamlessThread,
            reason,
            is_surprise: false,
        })
    }

    /// Backwards-compatible helper using default balanced selector.
    pub fn pop_best_next(
        &self,
        current: Option<&TrackMetadata>,
        played: &HashSet<TrackId>,
        target_energy: f32,
    ) -> Option<TrackReady> {
        let mut guard = self.ready_buffer.lock().ok()?;
        if guard.is_empty() {
            return None;
        }

        let chosen_idx = if let Some(curr) = current {
            let selector = HarmonicEnergySelector::balanced();
            let refs: Vec<&TrackMetadata> = guard.iter().map(|r| &r.track.metadata).collect();
            selector
                .select_next(curr, &refs, played, target_energy)
                .and_then(|scored| {
                    guard
                        .iter()
                        .position(|r| r.track.metadata.id == scored.track_id)
                })
                .unwrap_or(0)
        } else {
            0
        };

        let item = guard.remove(chosen_idx);
        if let Ok(mut st) = self.state.lock() {
            sync_upcoming_state(&mut st, &guard);
        }
        item
    }

    pub fn ready_count(&self) -> usize {
        self.ready_buffer.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn snapshot(&self) -> PrefetchState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RollingDownloaderHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackCacheEntry {
    query: String,
    title: String,
    bpm: f32,
    key: String,
    energy: f32,
}

fn append_cache_log(mood_dir: &Path, entry: &TrackCacheEntry) {
    let index_path = mood_dir.join("crate_index.json");
    let mut entries: Vec<TrackCacheEntry> = fs::read_to_string(&index_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    entries.push(TrackCacheEntry {
        query: entry.query.clone(),
        title: entry.title.clone(),
        bpm: entry.bpm,
        key: entry.key.clone(),
        energy: entry.energy,
    });
    if let Ok(json) = serde_json::to_string_pretty(&entries) {
        let _ = fs::write(index_path, json);
    }
}

fn run_prefetch_loop(
    mood: MoodProfile,
    download_root: PathBuf,
    lookahead: usize,
    engine_queue_depth: Arc<Mutex<usize>>,
    ready_buffer: Arc<Mutex<VecDeque<TrackReady>>>,
    state: Arc<Mutex<PrefetchState>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mood_dir = download_root.join(&mood.cache_folder);
    let stems_root = download_root
        .parent()
        .unwrap_or(&download_root)
        .join("stems");
    let _ = fs::create_dir_all(&mood_dir);
    let _ = fs::create_dir_all(&stems_root);

    let mut rng_seed = fresh_session_seed();
    let mut queries = mood.queries.clone();
    shuffle_with_seed(&mut queries, &mut rng_seed);

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut query_idx = 0usize;
    let mut round = 1usize;

    if let Ok(mut existing) = scan_audio_files(&mood_dir) {
        shuffle_with_seed(&mut existing, &mut rng_seed);
        for path in existing {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut st) = state.lock() {
                st.currently_downloading = Some(format!(
                    "Analyzing 4 stems: {}",
                    clean_display_title(
                        path.file_stem().and_then(|s| s.to_str()).unwrap_or("track")
                    )
                ));
            }
            if let Ok(track) = load_track_with_stems(&path, &stems_root, None) {
                seen_paths.insert(path);
                push_ready(&ready_buffer, &state, track, "cached".to_string());
            }
        }
    }

    while !stop_flag.load(Ordering::Relaxed) {
        let ready_len = ready_buffer.lock().map(|g| g.len()).unwrap_or(0);
        let engine_len = engine_queue_depth.lock().map(|g| *g).unwrap_or(0);

        if ready_len + engine_len >= lookahead {
            if let Ok(mut st) = state.lock() {
                st.currently_downloading = None;
            }
            thread::sleep(Duration::from_millis(600));
            continue;
        }

        if queries.is_empty() {
            thread::sleep(Duration::from_secs(2));
            continue;
        }

        let base_query = &queries[query_idx % queries.len()];
        let query = if round == 1 {
            base_query.clone()
        } else {
            format!("{base_query} club dub {round}")
        };
        query_idx += 1;
        if query_idx.is_multiple_of(queries.len()) {
            round += 1;
            shuffle_with_seed(&mut queries, &mut rng_seed);
        }

        if let Ok(mut st) = state.lock() {
            st.currently_downloading = Some(query.clone());
        }

        match download_track_via_ytdlp(&query, &mood_dir) {
            Ok(Some(path)) => {
                if seen_paths.contains(&path) {
                    continue;
                }
                if let Ok(mut st) = state.lock() {
                    st.currently_downloading = Some(format!(
                        "Analyzing 4 stems: {}",
                        clean_display_title(
                            path.file_stem().and_then(|s| s.to_str()).unwrap_or("track")
                        )
                    ));
                }
                match load_track_with_stems(&path, &stems_root, None) {
                    Ok(track) => {
                        seen_paths.insert(path);
                        append_cache_log(
                            &mood_dir,
                            &TrackCacheEntry {
                                query: query.clone(),
                                title: track.metadata.title.clone(),
                                bpm: track.analysis.bpm,
                                key: track.analysis.key.to_string(),
                                energy: track.analysis.energy,
                            },
                        );
                        push_ready(&ready_buffer, &state, track, query);
                        if let Ok(mut st) = state.lock() {
                            st.last_error = None;
                        }
                    }
                    Err(err) => {
                        if let Ok(mut st) = state.lock() {
                            st.last_error = Some(format!("Analyze failed: {err}"));
                        }
                    }
                }
            }
            Ok(None) => {
                if let Ok(mut st) = state.lock() {
                    st.last_error = Some(format!("No matching club track found for '{query}'"));
                }
            }
            Err(err) => {
                if let Ok(mut st) = state.lock() {
                    st.last_error = Some(err);
                }
                thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn sync_upcoming_state(st: &mut PrefetchState, buf: &VecDeque<TrackReady>) {
    st.upcoming_titles = buf
        .iter()
        .map(|r| {
            format!(
                "{} ({:.0} BPM, {})",
                clean_display_title(&r.track.metadata.title),
                r.track.analysis.bpm,
                r.track.analysis.key
            )
        })
        .collect();
    st.upcoming_tracks = buf
        .iter()
        .map(|r| UpcomingTrack {
            title: clean_display_title(&r.track.metadata.title),
            bpm: r.track.analysis.bpm,
            key: r.track.analysis.key.to_string(),
            energy: r.track.analysis.energy,
            duration_secs: r.track.buffer.duration_secs(),
            source_query: r.source_query.clone(),
        })
        .collect();
}

fn push_ready(
    ready_buffer: &Arc<Mutex<VecDeque<TrackReady>>>,
    state: &Arc<Mutex<PrefetchState>>,
    mut track: LoadedTrack,
    source_query: String,
) {
    track.metadata.title = clean_display_title(&track.metadata.title);
    if let Ok(mut buf) = ready_buffer.lock() {
        buf.push_back(TrackReady {
            track,
            source_query,
        });
        if let Ok(mut st) = state.lock() {
            st.downloaded_total += 1;
            sync_upcoming_state(&mut st, &buf);
        }
    }
}

/// Downloads a single full-length club track (`150s–660s`) matching `query` via `yt-dlp`,
/// strictly filtering out DJ sets, podcasts, making-of clips, 8D rips, and karaoke/covers.
fn download_track_via_ytdlp(query: &str, out_dir: &Path) -> Result<Option<PathBuf>, String> {
    let ytdlp = resolve_binary("yt-dlp.exe", "yt-dlp");
    let ffmpeg_dir =
        resolve_binary_path("ffmpeg.exe").and_then(|p| p.parent().map(Path::to_path_buf));
    let template = out_dir
        .join("%(title).80B [%(id)s].%(ext)s")
        .to_string_lossy()
        .to_string();

    let search_arg = format!("ytsearch5:{query}");
    let mut cmd = Command::new(&ytdlp);
    cmd.args([
        "--no-playlist",
        "--max-downloads",
        "1",
        "--extract-audio",
        "--audio-format",
        "mp3",
        "--audio-quality",
        "0",
        "--match-filter",
        "duration >= 150 & duration <= 660",
        "--reject-title",
        "(?i)(making of|behind the scenes|interview|reaction|trailer|teaser|podcast|full set|live set|boiler room|hör|hor berlin|mixtape|dj set|radio show|8d audio|slowed|reverb|jukebox|full album|nonstop|mashup|karaoke|instrumental cover|tutorial)",
        "--restrict-filenames",
        "--no-overwrites",
        "--print",
        "after_move:filepath",
        "-o",
        &template,
    ]);

    if Command::new("node").arg("--version").output().is_ok() {
        cmd.args(["--js-runtimes", "node"]);
    }
    if let Some(dir) = &ffmpeg_dir {
        cmd.args(["--ffmpeg-location", &dir.to_string_lossy()]);
    }
    cmd.arg(&search_arg);

    let output = cmd
        .output()
        .map_err(|e| format!("failed to launch '{ytdlp}': {e} (install yt-dlp & ffmpeg)"))?;

    if !output.status.success() {
        let stdout_check = String::from_utf8_lossy(&output.stdout);
        let downloaded_ok = stdout_check
            .lines()
            .rev()
            .any(|l| !l.trim().is_empty() && PathBuf::from(l.trim()).exists());
        if !downloaded_ok {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let brief = stderr
                .lines()
                .last()
                .unwrap_or("yt-dlp exited with non-zero status");
            return Err(format!("yt-dlp error: {brief}"));
        }
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines().rev() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.exists() {
            return Ok(Some(path));
        }
    }

    Ok(None)
}

fn resolve_binary(win_exe: &str, fallback: &str) -> String {
    resolve_binary_path(win_exe)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| fallback.to_string())
}

fn resolve_binary_path(exe_name: &str) -> Option<PathBuf> {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let winget_root = PathBuf::from(local_app).join("Microsoft").join("WinGet");
        let link = winget_root.join("Links").join(exe_name);
        if link.exists() {
            return Some(link);
        }
        let packages = winget_root.join("Packages");
        if let Some(found) = find_file_bounded(&packages, exe_name, 3) {
            return Some(found);
        }
    }
    None
}

fn find_file_bounded(dir: &Path, target_name: &str, max_depth: usize) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case(target_name) {
                    return Some(path);
                }
            }
        } else if path.is_dir() && max_depth > 0 {
            if let Some(found) = find_file_bounded(&path, target_name, max_depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

/// Scans a local folder and orders tracks using default [`DjRules`] and a steady energy target.
pub fn load_local_crate(dir: &Path, target_energy: f32) -> Result<Vec<LoadedTrack>, String> {
    load_local_crate_with_rules(dir, target_energy, &DjRules::default())
}

/// Backwards-compatible wrapper accepting a scalar `target_energy`.
pub fn load_local_crate_with_rules(
    dir: &Path,
    target_energy: f32,
    rules: &DjRules,
) -> Result<Vec<LoadedTrack>, String> {
    load_local_crate_with_curve(
        dir,
        &EnergyCurve::Steady {
            target: target_energy,
        },
        rules,
    )
}

/// Scans a local folder for audio files, analyzes them, and orders them along `energy_curve`
/// honoring tempo clustering, directional Camelot harmony, timbral continuity, and vocal cooldown.
pub fn load_local_crate_with_curve(
    dir: &Path,
    energy_curve: &EnergyCurve,
    rules: &DjRules,
) -> Result<Vec<LoadedTrack>, String> {
    let files = scan_audio_files(dir)?;
    if files.is_empty() {
        return Err(format!(
            "no supported audio files (.mp3/.wav/.flac/.ogg/.m4a) found in {}",
            dir.display()
        ));
    }

    let stems_root = PathBuf::from("audio").join("stems");
    let mut loaded = Vec::new();
    for path in files {
        match load_track_with_stems(&path, &stems_root, None) {
            Ok(track) => loaded.push(track),
            Err(err) => eprintln!("Skipping {}: {err}", path.display()),
        }
    }

    if loaded.len() <= 2 {
        return Ok(loaded);
    }

    if !rules.tempo_cluster_ordering {
        let selector = HarmonicEnergySelector::from_weights(
            rules.weight_harmonic,
            rules.weight_bpm,
            rules.weight_energy,
        );
        let mut ordered = Vec::with_capacity(loaded.len());
        let mut played = HashSet::new();
        let total = loaded.len();
        let first = loaded.swap_remove(0);
        played.insert(first.metadata.id.clone());
        ordered.push(first);
        while !loaded.is_empty() {
            let progress = ordered.len() as f32 / total.max(1) as f32;
            let target_energy = energy_curve.target_at(progress);
            let current = &ordered[ordered.len() - 1].metadata;
            let refs: Vec<&TrackMetadata> = loaded.iter().map(|t| &t.metadata).collect();
            let next_idx = selector
                .select_next(current, &refs, &played, target_energy)
                .and_then(|scored| loaded.iter().position(|t| t.metadata.id == scored.track_id))
                .unwrap_or(0);
            let next = loaded.swap_remove(next_idx);
            played.insert(next.metadata.id.clone());
            ordered.push(next);
        }
        return Ok(ordered);
    }

    let club_indices: Vec<usize> = loaded
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            t.analysis.bpm >= rules.min_bpm - 4.0 && t.analysis.bpm <= rules.max_bpm + 4.0
        })
        .map(|(i, _)| i)
        .collect();
    let start_pool: Vec<usize> = if club_indices.is_empty() {
        (0..loaded.len()).collect()
    } else {
        club_indices
    };

    let opening_energy = energy_curve.target_at(0.0);
    let min_pool_bpm = start_pool
        .iter()
        .map(|&i| loaded[i].analysis.bpm)
        .fold(f32::INFINITY, f32::min);

    let mut best_order: Option<(f32, Vec<usize>)> = None;
    for &start_idx in &start_pool {
        let opener = &loaded[start_idx];
        let bpm_pen = ((opener.analysis.bpm - min_pool_bpm) / 16.0).max(0.0) * 0.22;
        let energy_pen = (opener.analysis.energy - opening_energy).abs() * 0.25;
        let (chain_score, order) = greedy_club_arc_chain(&loaded, start_idx, energy_curve, rules);
        let total = chain_score - bpm_pen - energy_pen;
        if best_order
            .as_ref()
            .is_none_or(|(best_s, _)| total > *best_s)
        {
            best_order = Some((total, order));
        }
    }

    let final_indices = best_order
        .map(|(_, ord)| ord)
        .unwrap_or_else(|| (0..loaded.len()).collect());

    let mut slots: Vec<Option<LoadedTrack>> = loaded.into_iter().map(Some).collect();
    let mut ordered = Vec::with_capacity(slots.len());
    for idx in final_indices {
        if let Some(t) = slots[idx].take() {
            ordered.push(t);
        }
    }
    Ok(ordered)
}

fn score_candidate_pair(
    curr: &LoadedTrack,
    cand: &LoadedTrack,
    target_energy: f32,
    ascending: bool,
    rules: &DjRules,
) -> (f32, f32, f32) {
    let weight_sum = (rules.weight_harmonic
        + rules.weight_chroma_continuity
        + rules.weight_bpm
        + rules.weight_energy)
        .max(f32::EPSILON);

    let rigidity = curr
        .analysis
        .harmonic_rigidity
        .max(cand.analysis.harmonic_rigidity);
    let harm = curr
        .analysis
        .key
        .directional_compatibility(cand.analysis.key, ascending, rigidity);
    let chroma = chroma_similarity(&curr.analysis.chroma, &cand.analysis.chroma);
    let bpm = cand.metadata.bpm_compatibility(curr.analysis.bpm);
    let energy =
        (1.0 - (cand.analysis.energy - target_energy.clamp(0.0, 1.0)).abs()).clamp(0.0, 1.0);

    let mut total = (harm * rules.weight_harmonic
        + chroma * rules.weight_chroma_continuity
        + bpm * rules.weight_bpm
        + energy * rules.weight_energy)
        / weight_sum;

    // Tempo jump discipline
    let bpm_diff = (cand.analysis.bpm - curr.analysis.bpm).abs();
    if rules.tempo_cluster_ordering && bpm_diff > rules.max_bpm_jump_preferred {
        let over = (bpm_diff - rules.max_bpm_jump_preferred) / 8.0;
        total -= 0.42 * over.clamp(0.35, 1.8);
    } else if rules.tempo_cluster_ordering
        && ascending
        && cand.analysis.bpm >= curr.analysis.bpm - 1.5
    {
        total += 0.04;
    }

    // Sub-to-mid timbral continuity (avoid jarring thin <-> sub-heavy jumps)
    let timbre_delta = (cand.analysis.sub_to_mid_db - curr.analysis.sub_to_mid_db).abs();
    if timbre_delta > 6.0 {
        total -= ((timbre_delta - 6.0) / 14.0).clamp(0.0, 0.25);
    }

    // Vocal-cooldown guard: avoid stacking back-to-back vocal-heavy records
    if curr.analysis.vocal_density >= rules.vocal_density_threshold
        && cand.analysis.vocal_density >= rules.vocal_density_threshold
    {
        total -= 0.22;
    }

    (total, chroma, harm)
}

fn greedy_club_arc_chain(
    tracks: &[LoadedTrack],
    start_idx: usize,
    energy_curve: &EnergyCurve,
    rules: &DjRules,
) -> (f32, Vec<usize>) {
    let mut used = vec![false; tracks.len()];
    let mut order = Vec::with_capacity(tracks.len());
    used[start_idx] = true;
    order.push(start_idx);

    let mut chain_score = 0.0_f32;
    let score_cap = tracks.len().min(6);
    while order.len() < tracks.len() {
        let progress = order.len() as f32 / tracks.len().max(1) as f32;
        let target_energy = energy_curve.target_at(progress);
        let ascending = energy_curve.is_ascending(progress);
        let curr = &tracks[*order.last().unwrap()];

        let mut best_next: Option<(usize, f32)> = None;
        for (i, cand) in tracks.iter().enumerate() {
            if used[i] {
                continue;
            }
            let (s, _, _) = score_candidate_pair(curr, cand, target_energy, ascending, rules);
            if best_next.is_none_or(|(_, bs)| s > bs) {
                best_next = Some((i, s));
            }
        }
        let Some((next_i, next_s)) = best_next else {
            break;
        };
        if order.len() < score_cap {
            chain_score += next_s;
        }
        used[next_i] = true;
        order.push(next_i);
    }
    (chain_score, order)
}

fn fresh_session_seed() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5EED_CAFE);
    let pid = u64::from(std::process::id());
    nanos ^ pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

fn next_rand_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn shuffle_with_seed<T>(slice: &mut [T], seed: &mut u64) {
    if slice.len() <= 1 {
        return;
    }
    for i in (1..slice.len()).rev() {
        let j = (next_rand_u64(seed) as usize) % (i + 1);
        slice.swap(i, j);
    }
}

fn deterministic_unit_roll(step: usize, salt_a: usize, salt_b: usize) -> f32 {
    let mut x = (step as u64)
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add((salt_a as u64).wrapping_mul(1_442_695_040_888_963_407))
        .wrapping_add(salt_b as u64 ^ 0x9E37_79B9_7F4A_7C15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    ((x & 0xFFFF) as f32) / 65_536.0
}

fn scan_audio_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_audio = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac"
                )
            })
            .unwrap_or(false);
        if is_audio {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}
