mod radio;
mod web;

#[cfg(feature = "live-audio")]
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(feature = "live-audio")]
use std::process::Command;
#[cfg(not(feature = "live-audio"))]
use std::sync::Arc;
#[cfg(feature = "live-audio")]
use std::sync::{Arc, Mutex};
#[cfg(feature = "live-audio")]
use std::thread;
#[cfg(not(feature = "live-audio"))]
use std::time::SystemTime;
#[cfg(feature = "live-audio")]
use std::time::{Duration, SystemTime};

use dj_adapters::StdoutAdapter;
use dj_audio::analysis::analyze_buffer;
use dj_audio::deck_player::LoadedTrack;
#[cfg(feature = "live-audio")]
use dj_audio::dsp::BandGains;
use dj_audio::io::{render_engine_to_buffer, synth_club_demo_track, write_wav};
#[cfg(feature = "live-audio")]
use dj_audio::mixer::{AutoDjEngine, DeckSnapshot, MixStyleConfig, MixerSnapshot, TransitionPhase};
#[cfg(not(feature = "live-audio"))]
use dj_audio::mixer::{AutoDjEngine, MixStyleConfig, TransitionPhase};
use dj_audio::stems::load_track_with_stems;
use dj_audio::{AudioBuffer, ENGINE_SAMPLE_RATE};
use dj_core::deck::DeckId;
use dj_core::orchestrator::{DjOrchestrator, OrchestratorConfig};
use dj_core::planner::{EnergyCurve, HarmonicEnergySelector};
use dj_core::rules::DjRules;
use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};
use dj_core::transition::TransitionStyle;
#[cfg(not(feature = "live-audio"))]
use dj_curator::{clean_display_title, load_local_crate_with_curve, MoodProfile};
#[cfg(feature = "live-audio")]
use dj_curator::{
    clean_display_title, load_local_crate_with_curve, MoodProfile, RollingDownloaderHandle,
};

#[cfg(feature = "live-audio")]
use crate::web::{start_web_ui, BoothControl};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => print_help(),
        Some("live") => run_live(&args[1..]),
        Some("radio") => radio::run_radio(&args[1..]),
        Some("render") => run_render(&args[1..]),
        Some("synth-mix") => run_synth_mix(&args[1..]),
        Some("analyze") => run_analyze(&args[1..]),
        Some("moods") => print_moods(),
        Some("demo") => run_demo(),
        Some(other) => {
            eprintln!("Unknown command: {other}\n");
            print_help();
            std::process::exit(1);
        }
    }
}

fn print_help() {
    println!("dj-orchestrator — Real-time underground club AI DJ & 4-stem mixing engine (Rust)");
    println!();
    println!("USAGE:");
    println!("  dj-orchestrator <COMMAND> [OPTIONS]");
    println!();
    println!("COMMANDS:");
    println!("  live       Stream continuous beat-locked club mix + 60fps Web UI");
    println!("               --mood <name|text>   Mood preset or free-form mood (default: amsterdam-acid)");
    println!("               --rules <rules.md>   Hot-reloaded DJ rules file (default: rules.md)");
    println!("               --lookahead <N>      Tracks to keep prefetched ahead (default: 5)");
    println!("               --port <PORT>        Local Web UI port (default: 7777)");
    println!("               --open               Automatically open the Web UI in your browser");
    println!("               --paused             Start paused (prefetches next 5 tracks silently until Play)");
    println!("               --no-ui              Disable the embedded Web UI server");
    println!("               --local-dir <path>   Mix a local crate folder of electronic/club audio files");
    println!("               --record <file.wav>  Optionally record the live set to a WAV file");
    println!(
        "               --max-track-secs <S> Optional explicit override for seconds per track"
    );
    println!("  radio      Headless 24/7 zero-token club radio (multi-loop schedule + /stream)");
    println!(
        "               --local-dir <path>   Crate folder (flat or mood subfolders; omit for --synth-demo)"
    );
    println!(
        "               --schedule <spec>    Show blocks e.g. \"deep-melodic:45,amsterdam-acid:60\""
    );
    println!("               --mood <name>        Single-mood endless loop override");
    println!("               --block-mins <M>     Default minutes per show block (default: 45)");
    println!(
        "               --cooldown <N>       Anti-repeat track cooldown window (default: auto)"
    );
    println!("               --bind <ADDR>        HTTP bind address (default: 127.0.0.1; 0.0.0.0 for LAN)");
    println!("               --port <PORT>        HTTP radio & /stream port (default: 7777)");
    println!("               --bitrate <KBPS>     Live MP3 stream bitrate (default: 192)");
    println!("               --station <NAME>     Station name shown in web player & ICY headers");
    println!(
        "               --public-readonly    Lock POST booth controls for public radio listeners"
    );
    println!(
        "               --admin-token <TOK>  Bearer token unlocking POST controls in readonly mode"
    );
    println!(
        "               --stereo-only        Skip 4-stem WAV loading for ultra-low-RAM servers"
    );
    println!(
        "               --rtmp-url <URL>     Optional 24/7 YouTube Live / Twitch RTMP push URL"
    );
    println!("               --visual <file>      Optional looping image/video for RTMP broadcast");
    println!(
        "               --synth-demo         Stream infinite synthesized PolyBLEP club tracks"
    );
    println!(
        "  render     Offline high-speed render of a local crate folder to a continuous mixed WAV"
    );
    println!(
        "               --local-dir <path>   Folder containing .mp3/.wav/.flac/.ogg/.m4a files"
    );
    println!("               --rules <rules.md>   DJ rules file (default: rules.md)");
    println!(
        "               --out <file.wav>     Output WAV path (default: ./sets/rendered_mix.wav)"
    );
    println!("               --mood <name>        Mix style preset (default: amsterdam-acid)");
    println!("               --duration <secs>    Total mix duration in seconds (default: 180)");
    println!("  synth-mix  Synthesize 4 band-limited club tracks and render a mixed WAV demo");
    println!("               --out <file.wav>     Output WAV path (default: ./sets/club_demo.wav)");
    println!("               --duration <secs>    Duration in seconds (default: 68)");
    println!("  analyze    Inspect BPM, low-end telemetry, cues & Camelot key of any audio file");
    println!("               <file>               Path to .mp3/.wav/.flac/.ogg/.m4a");
    println!("  moods      List built-in international electronic & club mood presets");
    println!("  demo       Run dry-run core orchestrator command simulation (no audio)");
}

fn print_moods() {
    println!(
        "Built-in club moods (or pass ANY free-form phrase like --mood \"detroit 3am modular\"):"
    );
    println!();
    for (name, desc) in MoodProfile::list_presets() {
        println!("  {name:<18} {desc}");
    }
}

pub(crate) fn find_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

pub(crate) fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

#[cfg(feature = "live-audio")]
fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

pub(crate) fn format_rules_summary(path: &Path, r: &DjRules) -> String {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rules.md");
    format!(
        "{name} · {} · {}b overlap · sub-mono {:.0}Hz · mud {:.1}dB · aux-909 {}",
        r.style_persona,
        r.transition_bars,
        r.sub_mono_cutoff_hz,
        r.transition_mud_dip_db,
        if r.smart_kick_engine { "ON" } else { "OFF" },
    )
}

pub(crate) fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

pub(crate) fn load_rules_or_default(path: &Path) -> (DjRules, Option<SystemTime>) {
    match DjRules::load_from_file(path) {
        Ok(rules) => (rules, file_mtime(path)),
        Err(_) => (DjRules::default(), None),
    }
}

#[cfg(not(feature = "live-audio"))]
fn run_live(_args: &[String]) {
    eprintln!(
        "Built headless without `live-audio` (speaker output). Use `dj-orchestrator radio` or `render`, or rebuild with default features."
    );
    std::process::exit(1);
}

#[cfg(feature = "live-audio")]
fn run_live(args: &[String]) {
    let mood_input = find_flag(args, "--mood").unwrap_or_else(|| "amsterdam-acid".to_string());
    let rules_path = find_flag(args, "--rules")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("rules.md"));
    let lookahead: usize = find_flag(args, "--lookahead")
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let port: u16 = find_flag(args, "--port")
        .and_then(|v| v.parse().ok())
        .unwrap_or(7777);
    let no_ui = has_flag(args, "--no-ui");
    let should_open = has_flag(args, "--open");
    let start_paused = has_flag(args, "--paused");
    let local_dir = find_flag(args, "--local-dir").map(PathBuf::from);
    let record_path = find_flag(args, "--record").map(PathBuf::from);
    let max_track_secs: Option<f64> =
        find_flag(args, "--max-track-secs").and_then(|v| v.parse().ok());

    let (mut rules, mut last_rules_mtime) = load_rules_or_default(&rules_path);
    let mut mood = MoodProfile::from_input_with_source(&mood_input, rules.source_mode);
    let is_local_mode = local_dir.is_some();

    println!("=== dj-orchestrator LIVE BOOTH ===");
    println!(
        "Mood:  {} [{}] — {}",
        mood.slug,
        rules.source_mode.as_str(),
        mood.description
    );
    println!("Rules: {}", format_rules_summary(&rules_path, &rules));

    let mut engine_inner = AutoDjEngine::with_rules(mood.mix_style.clone(), rules.clone());
    engine_inner.set_max_track_play_secs(max_track_secs);
    if start_paused {
        engine_inner.set_paused(true);
    }

    let engine = Arc::new(Mutex::new(engine_inner));
    let engine_queue_depth = Arc::new(Mutex::new(0usize));

    let booth = Arc::new(Mutex::new(BoothControl {
        engine: Arc::clone(&engine),
        mood_slug: mood.slug.clone(),
        mood_description: mood.description.clone(),
        source_mode: rules.source_mode.as_str().to_string(),
        rules_summary: format_rules_summary(&rules_path, &rules),
        lookahead,
        local_mode: is_local_mode,
        prefetch: Default::default(),
        radio: Default::default(),
        pending_mood_change: None,
        cached_json: String::new(),
        cached_at: None,
    }));

    if !no_ui {
        match start_web_ui(port, Arc::clone(&booth)) {
            Ok(url) => {
                println!("Live Club Booth UI: {url}");
                if should_open {
                    open_browser(&url);
                }
            }
            Err(err) => {
                eprintln!("Web UI disabled ({err})");
            }
        }
    }

    let queue_dir = PathBuf::from("audio").join("queue");
    let mut downloader: Option<RollingDownloaderHandle> = None;
    let mut played_ids: HashSet<TrackId> = HashSet::new();

    if let Some(dir) = local_dir {
        println!("Loading local crate from {} ...", dir.display());
        match load_local_crate_with_curve(&dir, &mood.energy_curve, &rules) {
            Ok(tracks) => {
                println!("Loaded & club-arc ordered {} local tracks.", tracks.len());
                if let Ok(mut guard) = engine.lock() {
                    for mut track in tracks {
                        track.metadata.title = clean_display_title(&track.metadata.title);
                        println!(
                            "  + {} ({:.1} BPM, {}, sub/mid {:+.1}dB, pick {:.0}s / drop {:.0}s)",
                            track.metadata.title,
                            track.analysis.bpm,
                            track.analysis.key,
                            track.analysis.sub_to_mid_db,
                            track.analysis.pick_in_secs,
                            track.analysis.drop_secs
                        );
                        guard.enqueue_track(track);
                    }
                }
            }
            Err(err) => {
                eprintln!("Failed to load local crate: {err}");
                std::process::exit(1);
            }
        }
    } else {
        println!(
            "Starting rolling mood curator: keeping next {lookahead} tracks buffered in {} ...",
            queue_dir.join(&mood.cache_folder).display()
        );
        let handle = RollingDownloaderHandle::start(
            mood.clone(),
            queue_dir.clone(),
            lookahead,
            Arc::clone(&engine_queue_depth),
        );
        println!("Waiting for first track to download & analyze (background prefetch continues for next {lookahead})...");
        loop {
            let st = handle.snapshot();
            if let Ok(mut ctx) = booth.lock() {
                ctx.prefetch = st.clone();
            }

            if let Some(sel) = handle.pop_best_next_with_rules(
                None,
                &rules,
                &played_ids,
                mood.energy_curve.target_at(0.0),
                0,
                0,
            ) {
                println!(
                    "  [READY] {} ({:.1} BPM, {}, sub/mid {:+.1}dB, drop @{:.0}s)",
                    sel.track.metadata.title,
                    sel.track.analysis.bpm,
                    sel.track.analysis.key,
                    sel.track.analysis.sub_to_mid_db,
                    sel.track.analysis.drop_secs
                );
                played_ids.insert(sel.track.metadata.id.clone());
                if let Ok(mut guard) = engine.lock() {
                    guard.enqueue_planned(sel.track, sel.kind, sel.reason);
                }
                break;
            }
            if let Some(err) = st.last_error {
                eprintln!("  [curator notice] {err}");
            }
            thread::sleep(Duration::from_millis(500));
        }
        downloader = Some(handle);
    }

    let recorder = record_path
        .as_ref()
        .map(|_| Arc::new(Mutex::new(Vec::<[f32; 2]>::new())));

    let _audio_stream =
        match dj_audio::io::LiveAudioOutput::start(Arc::clone(&engine), recorder.clone()) {
            Ok(stream) => {
                println!(
                    "Live speaker output started! Edit rules.md anytime to live-tune mixing.\n"
                );
                stream
            }
            Err(err) => {
                eprintln!("Could not open speaker output: {err}");
                std::process::exit(1);
            }
        };

    let mut tick = 0u64;
    let mut tracks_since_surprise = 0usize;
    let mut mix_step = 0usize;

    loop {
        thread::sleep(Duration::from_millis(500));
        tick += 1;

        if tick.is_multiple_of(4) {
            let current_mtime = file_mtime(&rules_path);
            if current_mtime.is_some() && current_mtime != last_rules_mtime {
                if let Ok(updated) = DjRules::load_from_file(&rules_path) {
                    last_rules_mtime = current_mtime;
                    let source_changed = updated.source_mode != rules.source_mode;
                    rules = updated;
                    let summary = format_rules_summary(&rules_path, &rules);
                    println!("\n>> [RULES HOT-RELOADED] {summary}");
                    if let Ok(mut eng) = engine.lock() {
                        eng.apply_rules(rules.clone());
                    }
                    if source_changed && !is_local_mode {
                        mood = MoodProfile::from_input_with_source(&mood.slug, rules.source_mode);
                        if let Some(mut old_dl) = downloader.take() {
                            old_dl.stop();
                        }
                        downloader = Some(RollingDownloaderHandle::start(
                            mood.clone(),
                            queue_dir.clone(),
                            lookahead,
                            Arc::clone(&engine_queue_depth),
                        ));
                    }
                    if let Ok(mut ctx) = booth.lock() {
                        ctx.source_mode = rules.source_mode.as_str().to_string();
                        ctx.rules_summary = summary;
                    }
                }
            }
        }

        let requested_mood = booth
            .lock()
            .ok()
            .and_then(|mut ctx| ctx.pending_mood_change.take());
        if let Some(new_mood_str) = requested_mood {
            let new_mood = MoodProfile::from_input_with_source(&new_mood_str, rules.source_mode);
            println!(
                "\n>> [MOOD SWITCH] {} — {}",
                new_mood.slug, new_mood.description
            );
            mood = new_mood.clone();

            if let Ok(mut eng) = engine.lock() {
                eng.set_mix_style(mood.mix_style.clone());
                eng.clear_queue();
            }

            if !is_local_mode {
                if let Some(mut old_dl) = downloader.take() {
                    old_dl.stop();
                }
                downloader = Some(RollingDownloaderHandle::start(
                    mood.clone(),
                    queue_dir.clone(),
                    lookahead,
                    Arc::clone(&engine_queue_depth),
                ));
            }

            if let Ok(mut ctx) = booth.lock() {
                ctx.mood_slug = mood.slug.clone();
                ctx.mood_description = mood.description.clone();
                ctx.prefetch = Default::default();
            }
        }

        let (snap, active_track, _retired_off_audio_thread) = match engine.lock() {
            Ok(mut guard) => (
                guard.snapshot(),
                guard.active_track_copy(),
                guard.drain_retired_tracks(),
            ),
            Err(_) => continue,
        };
        drop(_retired_off_audio_thread);

        if let Ok(mut depth) = engine_queue_depth.lock() {
            *depth = snap.queued_count;
        }

        if let Some(dl) = &downloader {
            if let Ok(mut ctx) = booth.lock() {
                ctx.prefetch = dl.snapshot();
            }

            if snap.queued_count < 2 {
                let progress = (snap.tracks_played as f32 / 12.0).min(1.0);
                let target_energy = mood.energy_curve.target_at(progress);
                mix_step += 1;

                if let Some(sel) = dl.pop_best_next_with_rules(
                    active_track.as_ref(),
                    &rules,
                    &played_ids,
                    target_energy,
                    tracks_since_surprise,
                    mix_step,
                ) {
                    if sel.is_surprise {
                        tracks_since_surprise = 0;
                    } else {
                        tracks_since_surprise += 1;
                    }
                    played_ids.insert(sel.track.metadata.id.clone());
                    println!(
                        "\n>> [QUEUED {}] {} ({:.1} BPM, {}, sub/mid {:+.1}dB) — {}",
                        sel.kind,
                        sel.track.metadata.title,
                        sel.track.analysis.bpm,
                        sel.track.analysis.key,
                        sel.track.analysis.sub_to_mid_db,
                        sel.reason
                    );
                    if let Ok(mut guard) = engine.lock() {
                        guard.enqueue_planned(sel.track, sel.kind, sel.reason);
                    }
                    if let Ok(mut ctx) = booth.lock() {
                        ctx.prefetch = dl.snapshot();
                    }
                }
            }
        }

        if tick.is_multiple_of(4) {
            print_hud(&snap, downloader.as_ref());
        }

        if downloader.is_none() {
            let idle = engine.lock().map(|g| g.is_idle()).unwrap_or(true);
            if idle {
                println!("\n=== Local set complete! ===");
                break;
            }
        }
    }

    if let (Some(path), Some(rec)) = (record_path, recorder) {
        if let Ok(frames) = rec.lock() {
            let buf = AudioBuffer::new(ENGINE_SAMPLE_RATE, frames.clone());
            match write_wav(&path, &buf) {
                Ok(()) => println!("Saved live recording to {}", path.display()),
                Err(err) => eprintln!("Failed to save recording: {err}"),
            }
        }
    }
}

#[cfg(feature = "live-audio")]
fn print_hud(snap: &MixerSnapshot, downloader: Option<&RollingDownloaderHandle>) {
    println!(
        "\n[BAR {:03}.{} | {:.1} BPM | {} {} {:>3.0}% | CRUISE {:.0}/{:.0}s | MUD {:+.1}dB | AUX-909 {:.0}%]",
        snap.bar,
        snap.beat_in_bar,
        snap.master_bpm,
        snap.transition_strategy,
        snap.phase,
        snap.transition_progress * 100.0,
        snap.cruise_elapsed_secs,
        snap.cruise_budget_secs,
        snap.mud_dip_db,
        snap.techno_bed_level * 100.0,
    );
    println!("  BRAIN: {}", snap.transition_reason);
    print_deck_line(&snap.deck_a, snap.active_deck == DeckId::A);
    print_deck_line(&snap.deck_b, snap.active_deck == DeckId::B);

    if let Some(dl) = downloader {
        let st = dl.snapshot();
        println!(
            "  QUEUE (lookahead {}/{}): {} cued, {} ready",
            snap.queued_count + st.upcoming_titles.len(),
            st.target_lookahead,
            snap.queued_count,
            st.upcoming_titles.len()
        );
        if let Some(curr) = st.currently_downloading {
            println!("    [fetching] {curr}");
        }
    }
}

#[cfg(feature = "live-audio")]
fn print_deck_line(deck: &DeckSnapshot, is_master: bool) {
    let marker = if is_master { "*" } else { " " };
    let title = deck.title.as_deref().unwrap_or("<empty>");
    let bpm = deck
        .bpm
        .map(|b| format!("{b:.1}"))
        .unwrap_or_else(|| "---".to_string());
    let key = deck
        .key
        .map(|k| k.to_string())
        .unwrap_or_else(|| "--".to_string());
    let loop_tag = if deck.looping { " [LOOP]" } else { "" };
    let lyr_tag = if deck.lyrics_heavy { " [VOCAL]" } else { "" };
    println!(
        "  {marker} {} | {:<30} | {} BPM {:>3} | {:5.1}/{:5.1}s | EQ {} | FLT {:+.2}{loop_tag}{lyr_tag}",
        deck.id,
        truncate(title, 30),
        bpm,
        key,
        deck.position_secs,
        deck.duration_secs,
        format_bands(deck.bands),
        deck.filter_knob
    );
}

#[cfg(feature = "live-audio")]
fn format_bands(b: BandGains) -> String {
    format!(
        "S:{:.1} L:{:.1} M:{:.1} H:{:.1}",
        b.sub, b.low_mid, b.mid, b.high
    )
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let clipped: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{clipped}~")
    }
}

fn run_render(args: &[String]) {
    let Some(local_dir) = find_flag(args, "--local-dir").map(PathBuf::from) else {
        eprintln!("Missing required flag: --local-dir <folder>");
        std::process::exit(1);
    };
    let rules_path = find_flag(args, "--rules")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("rules.md"));
    let (rules, _) = load_rules_or_default(&rules_path);
    let out_path = find_flag(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("sets").join("rendered_mix.wav"));
    let mood_input = find_flag(args, "--mood").unwrap_or_else(|| "amsterdam-acid".to_string());
    let duration_secs: f64 = find_flag(args, "--duration")
        .and_then(|v| v.parse().ok())
        .unwrap_or(180.0);
    let max_track_secs: Option<f64> =
        find_flag(args, "--max-track-secs").and_then(|v| v.parse().ok());
    let max_tracks: Option<usize> = find_flag(args, "--max-tracks").and_then(|v| v.parse().ok());

    let mood = MoodProfile::from_input_with_source(&mood_input, rules.source_mode);
    let mut tracks = match load_local_crate_with_curve(&local_dir, &mood.energy_curve, &rules) {
        Ok(t) => t,
        Err(err) => {
            eprintln!("Failed to load crate: {err}");
            std::process::exit(1);
        }
    };
    if let Some(limit) = max_tracks {
        tracks.truncate(limit.max(1));
    }

    println!(
        "Rendering {:.0}s '{}' club mix from {} tracks using {}...",
        duration_secs,
        mood.slug,
        tracks.len(),
        format_rules_summary(&rules_path, &rules)
    );
    let mut engine = AutoDjEngine::with_rules(mood.mix_style, rules);
    engine.set_max_track_play_secs(max_track_secs);
    for t in tracks {
        println!(
            "  + {} ({:.2} BPM, {}, stems={}, gain {:.2}x, sub/mid {:+.1}dB, mono {:.2}, pick {:.0}s / drop {:.0}s)",
            clean_display_title(&t.metadata.title),
            t.analysis.bpm,
            t.analysis.key,
            if t.has_stems() { "4-STEM" } else { "stereo" },
            t.analysis.auto_gain,
            t.analysis.sub_to_mid_db,
            t.analysis.low_mono_corr,
            t.analysis.pick_in_secs,
            t.analysis.drop_secs
        );
        engine.enqueue_track(t);
    }

    let total_frames = (duration_secs * f64::from(ENGINE_SAMPLE_RATE)).round() as usize;
    let mut frames = vec![[0.0_f32; 2]; total_frames];
    let chunk_size = 2048usize;
    let mut prev_phase = TransitionPhase::Cruising;
    let mut prev_tracks_played = 0usize;
    let mut rendered_frames = 0usize;

    for chunk in frames.chunks_mut(chunk_size) {
        engine.process_block(chunk);
        rendered_frames += chunk.len();
        let snap = engine.snapshot();
        if snap.phase != prev_phase || snap.tracks_played != prev_tracks_played {
            let t_secs = rendered_frames as f64 / f64::from(ENGINE_SAMPLE_RATE);
            let mins = (t_secs / 60.0).floor() as u64;
            let secs = t_secs - (mins as f64) * 60.0;
            let active_snap = if snap.active_deck == DeckId::A {
                &snap.deck_a
            } else {
                &snap.deck_b
            };
            let title = active_snap
                .title
                .as_deref()
                .map(clean_display_title)
                .unwrap_or_else(|| "<empty>".to_string());
            println!(
                "  [{mins:02}:{secs:04.1}] {:<18} | master={:5.2} BPM | A:{:.4}x B:{:.4}x | {} | {}",
                snap.phase.to_string(),
                snap.master_bpm,
                snap.deck_a.playback_rate,
                snap.deck_b.playback_rate,
                truncate(&title, 28),
                snap.transition_reason
            );
            prev_phase = snap.phase;
            prev_tracks_played = snap.tracks_played;
        }
    }
    let mut rendered = AudioBuffer::new(ENGINE_SAMPLE_RATE, frames);
    let fade_frames = ((rendered.sample_rate as f64) * 2.2) as usize;
    let total_frames = rendered.frames.len();
    if total_frames > fade_frames && fade_frames > 0 {
        let start = total_frames - fade_frames;
        for i in 0..fade_frames {
            let t = i as f32 / fade_frames as f32;
            let gain = 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
            rendered.frames[start + i][0] *= gain;
            rendered.frames[start + i][1] *= gain;
        }
    }
    let final_snap = engine.snapshot();
    match write_wav(&out_path, &rendered) {
        Ok(()) => println!(
            "Rendered {:.1}s mix ({} tracks played · strategy={} · last={}) -> {}",
            rendered.duration_secs(),
            engine.tracks_played(),
            final_snap.transition_strategy,
            final_snap.transition_reason,
            out_path.display()
        ),
        Err(err) => {
            eprintln!("Failed to write WAV: {err}");
            std::process::exit(1);
        }
    }
}

fn run_synth_mix(args: &[String]) {
    let out_path = find_flag(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("sets").join("club_demo.wav"));
    let duration_secs: f64 = find_flag(args, "--duration")
        .and_then(|v| v.parse().ok())
        .unwrap_or(68.0);

    println!("=== Synthesizing 4-track Underground Club Acid-Techno Mix ===");
    let specs = [
        ("01 Amsterdam Acid Warmup", 136.0_f32, 220.0_f32, 1u32),
        ("02 Canal Sub Pulse", 138.0, 246.94, 2),
        ("03 Warehouse Tunnel", 140.0, 261.63, 3),
        ("04 Peak 303 Drive", 142.0, 293.66, 4),
    ];

    let mut engine = AutoDjEngine::new(MixStyleConfig::amsterdam_acid());
    engine.set_max_track_play_secs(Some(8.0));

    for (title, bpm, root_hz, seed) in specs {
        let buf = synth_club_demo_track(bpm, root_hz, 48.0, seed);
        let analysis = analyze_buffer(&buf);
        println!(
            "  + {:<24} | detected {:5.1} BPM | key {:>3} | sub/mid {:+.1}dB | gain {:.2}x",
            title, analysis.bpm, analysis.key, analysis.sub_to_mid_db, analysis.auto_gain
        );
        let metadata = analysis.into_metadata(
            format!("synth-{seed}"),
            title,
            "Synth Engine",
            format!("synth://{seed}"),
            buf.duration_secs(),
        );
        engine.enqueue_track(LoadedTrack::from_stereo(metadata, analysis, Arc::new(buf)));
    }

    let rendered = render_engine_to_buffer(&mut engine, duration_secs);
    let peak = rendered
        .frames
        .iter()
        .fold(0.0_f32, |acc, &[l, r]| acc.max(l.abs().max(r.abs())));

    match write_wav(&out_path, &rendered) {
        Ok(()) => println!(
            "\nRendered {:.1}s continuous mix ({} tracks mixed, peak={:.3}) -> {}",
            rendered.duration_secs(),
            engine.tracks_played(),
            peak,
            out_path.display()
        ),
        Err(err) => {
            eprintln!("Failed to write WAV: {err}");
            std::process::exit(1);
        }
    }
}

fn run_analyze(args: &[String]) {
    let Some(file_arg) = args.first() else {
        eprintln!("Usage: dj-orchestrator analyze <audio-file>");
        std::process::exit(1);
    };
    let path = PathBuf::from(file_arg);
    let stems_root = PathBuf::from("audio").join("stems");
    match load_track_with_stems(&path, &stems_root, None) {
        Ok(loaded) => {
            println!(
                "Track:         {}",
                clean_display_title(&loaded.metadata.title)
            );
            println!(
                "Stems:         {}",
                if loaded.has_stems() {
                    "4 STUDIO STEMS (drums/bass/vocals/other via Demucs)"
                } else {
                    "stereo fallback"
                }
            );
            println!("Duration:      {:.1}s", loaded.buffer.duration_secs());
            println!("BPM:           {:.2}", loaded.analysis.bpm);
            println!("First Beat:    {:.3}s", loaded.analysis.first_beat_secs);
            println!("Camelot Key:   {}", loaded.analysis.key);
            println!(
                "Low-End:       sub/mid {:+.1} dB | <120Hz mono {:.3} | 4x4 {:.2} | rumble {:.2}",
                loaded.analysis.sub_to_mid_db,
                loaded.analysis.low_mono_corr,
                loaded.analysis.four_on_floor_score,
                loaded.analysis.sub_rumble_ratio
            );
            println!(
                "Vocal Density: {:.0}% | Harmonic Rigidity: {:.2}",
                loaded.analysis.vocal_density * 100.0,
                loaded.analysis.harmonic_rigidity
            );
            println!("Energy:        {:.2}", loaded.analysis.energy);
            println!(
                "Loudness:      {:.1} dBFS K-weighted (auto-gain {:.2}x)",
                loaded.analysis.rms_db, loaded.analysis.auto_gain
            );
            println!(
                "Structure:     PickIn @{:.1}s -> Drop @{:.1}s -> CleanLoop @{:.1}s -> MixOut @{:.1}s",
                loaded.analysis.pick_in_secs,
                loaded.analysis.drop_secs,
                loaded.analysis.clean_loop_secs,
                loaded.analysis.mix_out_secs
            );
        }
        Err(err) => {
            eprintln!("Analysis failed: {err}");
            std::process::exit(1);
        }
    }
}

fn run_demo() {
    println!("=== dj-orchestrator dry-run demo set ===");
    println!("Backend: StdoutAdapter (dry-run)");
    println!("Selector: HarmonicEnergySelector (Directional Camelot + BPM + ClubArc)\n");

    let config = OrchestratorConfig {
        default_transition_style: TransitionStyle::EqSwap,
        default_transition_bars: 16,
        planned_set_tracks: 4,
        energy_curve: EnergyCurve::ClubArc {
            start: 0.45,
            peak: 0.90,
            end: 0.58,
            wave_amp: 0.08,
            cycles: 2.0,
        },
    };

    let backend = StdoutAdapter::new();
    let selector = HarmonicEnergySelector::balanced();
    let mut orch = DjOrchestrator::two_deck(backend, selector, config);

    orch.add_tracks(build_sample_crate());

    let opener = TrackId::new("trk-01");
    println!(">> Starting set on Deck A with '{opener}'");
    if let Err(err) = orch.start_set(DeckId::A, &opener) {
        eprintln!("Failed to start set: {err}");
        std::process::exit(1);
    }

    for step in 1..=3 {
        println!("\n>> Planning transition #{step}");
        match orch.plan_next_transition() {
            Ok(Some((candidate, plan))) => {
                println!(
                    "   Selected '{}' (score={:.2}, harmonic={:.2}, bpm={:.2}, energy={:.2})",
                    candidate.track_id,
                    candidate.total_score,
                    candidate.harmonic_score,
                    candidate.bpm_score,
                    candidate.energy_score
                );
                println!(
                    "   Plan: {} -> {} via {} ({} bars / {:.1}s @ {:.1} BPM)",
                    plan.from_deck,
                    plan.to_deck,
                    plan.style,
                    plan.duration_bars,
                    plan.duration_secs(),
                    plan.target_bpm
                );
                if let Err(err) = orch.execute_transition(plan) {
                    eprintln!("Transition failed: {err}");
                    std::process::exit(1);
                }
            }
            Ok(None) => break,
            Err(err) => {
                eprintln!("Planning failed: {err}");
                std::process::exit(1);
            }
        }
    }

    println!(
        "\n=== Set complete: {} tracks played, {} control commands emitted ===",
        orch.played_count(),
        orch.backend().command_count()
    );
}

fn build_sample_crate() -> Vec<TrackMetadata> {
    vec![
        TrackMetadata {
            id: TrackId::new("trk-01"),
            title: "Midnight Warmup".to_string(),
            artist: "Crate Alpha".to_string(),
            bpm: 132.0,
            key: CamelotKey::new(8, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.48,
            duration_secs: 320.0,
            uri: "file:///crate/01_midnight_warmup.flac".to_string(),
            cues: vec![
                CuePoint::new("Intro", CueKind::Intro, 8.0),
                CuePoint::new("Mix Out", CueKind::MixOut, 260.0),
            ],
        },
        TrackMetadata {
            id: TrackId::new("trk-02"),
            title: "Velvet Pulse".to_string(),
            artist: "Crate Beta".to_string(),
            bpm: 134.0,
            key: CamelotKey::new(9, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.65,
            duration_secs: 310.0,
            uri: "file:///crate/02_velvet_pulse.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 16.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-03"),
            title: "Solaris Acid".to_string(),
            artist: "Crate Gamma".to_string(),
            bpm: 136.0,
            key: CamelotKey::new(10, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.80,
            duration_secs: 295.0,
            uri: "file:///crate/03_solaris_acid.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 8.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-04"),
            title: "Warehouse Peak".to_string(),
            artist: "Crate Delta".to_string(),
            bpm: 138.0,
            key: CamelotKey::new(11, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.92,
            duration_secs: 340.0,
            uri: "file:///crate/04_warehouse_peak.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 4.0)],
        },
    ]
}
