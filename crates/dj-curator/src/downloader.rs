use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dj_audio::deck_player::LoadedTrack;
use dj_audio::io::load_and_analyze_file;
use dj_core::planner::{HarmonicEnergySelector, TrackSelector};
use dj_core::track::{TrackId, TrackMetadata};
use serde::{Deserialize, Serialize};

use crate::mood::MoodProfile;

/// Current download/analysis status of an upcoming song slot in the 5-track lookahead queue.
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

/// Cleans yt-dlp restricted filenames like `Chhaiyya_Chhaiyya_-_Remix [abc123]` into readable titles.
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

/// Background thread handle that continuously downloads & analyzes songs so `target_lookahead`
/// (default: 5) songs are always queued ahead according to the active mood.
pub struct RollingDownloaderHandle {
    ready_buffer: Arc<Mutex<VecDeque<TrackReady>>>,
    state: Arc<Mutex<PrefetchState>>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl RollingDownloaderHandle {
    /// Spawns a background prefetch worker that keeps `lookahead` (e.g. 5) songs downloaded
    /// and analyzed ahead for `mood` inside `download_root`.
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

    /// Pops the best harmonically compatible track from the buffered downloads, if any are ready.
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
    let mood_dir = download_root.join(&mood.slug);
    let _ = fs::create_dir_all(&mood_dir);

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut query_idx = 0usize;
    let mut round = 1usize;

    // First, ingest any already-cached audio files in the mood folder for instant startup!
    if let Ok(existing) = scan_audio_files(&mood_dir) {
        for path in existing {
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(track) = load_and_analyze_file(&path, None) {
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

        if mood.queries.is_empty() {
            thread::sleep(Duration::from_secs(2));
            continue;
        }

        let base_query = &mood.queries[query_idx % mood.queries.len()];
        let query = if round == 1 {
            base_query.clone()
        } else {
            format!("{base_query} mix version {round}")
        };
        query_idx += 1;
        if query_idx.is_multiple_of(mood.queries.len()) {
            round += 1;
        }

        if let Ok(mut st) = state.lock() {
            st.currently_downloading = Some(query.clone());
        }

        match download_track_via_ytdlp(&query, &mood_dir) {
            Ok(Some(path)) => {
                if seen_paths.contains(&path) {
                    continue;
                }
                match load_and_analyze_file(&path, None) {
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
                    st.last_error = Some(format!("No matching track found for '{query}'"));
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

/// Downloads a single track (90s–9min) matching `query` via `yt-dlp` into `out_dir`.
fn download_track_via_ytdlp(query: &str, out_dir: &Path) -> Result<Option<PathBuf>, String> {
    let ytdlp = resolve_binary("yt-dlp.exe", "yt-dlp");
    let ffmpeg_dir =
        resolve_binary_path("ffmpeg.exe").and_then(|p| p.parent().map(Path::to_path_buf));
    let template = out_dir
        .join("%(title).80B [%(id)s].%(ext)s")
        .to_string_lossy()
        .to_string();

    let search_arg = format!("ytsearch1:{query}");
    let mut cmd = Command::new(&ytdlp);
    cmd.args([
        "--no-playlist",
        "--extract-audio",
        "--audio-format",
        "mp3",
        "--audio-quality",
        "0",
        "--match-filter",
        "duration >= 90 & duration <= 540",
        "--restrict-filenames",
        "--no-overwrites",
        "--print",
        "after_move:filepath",
        "-o",
        &template,
    ]);

    if let Some(dir) = &ffmpeg_dir {
        cmd.args(["--ffmpeg-location", &dir.to_string_lossy()]);
    }
    cmd.arg(&search_arg);

    let output = cmd
        .output()
        .map_err(|e| format!("failed to launch '{ytdlp}': {e} (install yt-dlp & ffmpeg)"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let brief = stderr
            .lines()
            .last()
            .unwrap_or("yt-dlp exited with non-zero status");
        return Err(format!("yt-dlp error: {brief}"));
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

/// Scans a local folder for audio files, decodes & analyzes them, and sorts them into a
/// harmonically smooth DJ set order using [`HarmonicEnergySelector`].
pub fn load_local_crate(dir: &Path, target_energy: f32) -> Result<Vec<LoadedTrack>, String> {
    let files = scan_audio_files(dir)?;
    if files.is_empty() {
        return Err(format!(
            "no supported audio files (.mp3/.wav/.flac/.ogg/.m4a) found in {}",
            dir.display()
        ));
    }

    let mut loaded = Vec::new();
    for path in files {
        match load_and_analyze_file(&path, None) {
            Ok(track) => loaded.push(track),
            Err(err) => eprintln!("Skipping {}: {err}", path.display()),
        }
    }

    if loaded.len() <= 2 {
        return Ok(loaded);
    }

    // Order the crate greedily by Camelot harmonic + BPM + energy compatibility!
    let selector = HarmonicEnergySelector::balanced();
    let mut ordered = Vec::with_capacity(loaded.len());
    let mut played = HashSet::new();

    // Start with the track closest to warm-up energy.
    let first_idx = loaded
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a.metadata.energy - 0.50)
                .abs()
                .total_cmp(&(b.metadata.energy - 0.50).abs())
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    let first = loaded.swap_remove(first_idx);
    played.insert(first.metadata.id.clone());
    ordered.push(first);

    while !loaded.is_empty() {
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

    Ok(ordered)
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
