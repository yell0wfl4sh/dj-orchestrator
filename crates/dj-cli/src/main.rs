mod web;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use dj_adapters::StdoutAdapter;
use dj_audio::analysis::analyze_buffer;
use dj_audio::deck_player::LoadedTrack;
use dj_audio::dsp::BandGains;
use dj_audio::io::{render_engine_to_buffer, synth_kiki_desi_track, write_wav};
use dj_audio::mixer::{AutoDjEngine, DeckSnapshot, MixStyleConfig, MixerSnapshot, TransitionPhase};
use dj_audio::stems::load_track_with_stems;
use dj_audio::{AudioBuffer, ENGINE_SAMPLE_RATE};
use dj_core::deck::DeckId;
use dj_core::orchestrator::{DjOrchestrator, OrchestratorConfig};
use dj_core::planner::{EnergyCurve, HarmonicEnergySelector};
use dj_core::rules::DjRules;
use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};
use dj_core::transition::TransitionStyle;
use dj_curator::{
    clean_display_title, load_local_crate_with_rules, MoodProfile, RollingDownloaderHandle,
};

use crate::web::{start_web_ui, BoothControl};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => print_help(),
        Some("live") => run_live(&args[1..]),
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
    println!("dj-orchestrator — KI/KI-inspired AI DJ & FL-style beat-mixing engine (Rust)");
    println!();
    println!("USAGE:");
    println!("  dj-orchestrator <COMMAND> [OPTIONS]");
    println!();
    println!("COMMANDS:");
    println!("  live       Stream continuous beat-locked DJ mix + hypnotic 60fps Web UI");
    println!("               --mood <name|text>   Mood preset or free-form mood (default: techno-bollywood)");
    println!("               --rules <rules.md>   Hot-reloaded DJ rules file (default: rules.md)");
    println!("               --lookahead <N>      Songs to keep downloaded ahead (default: 5)");
    println!("               --port <PORT>        Local Web UI port (default: 7777)");
    println!("               --open               Automatically open the Web UI in your browser");
    println!("               --paused             Start paused (prefetches next 5 songs silently until you press Play)");
    println!("               --no-ui              Disable the embedded Web UI server");
    println!("               --local-dir <path>   Mix a local folder of Hindi/Indian/techno audio files instead");
    println!("               --record <file.wav>  Optionally record the live set to a WAV file");
    println!(
        "               --max-track-secs <S> Optional explicit override for seconds per track"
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
    println!("               --mood <name>        Mix style preset (default: techno-bollywood)");
    println!("               --duration <secs>    Total mix duration in seconds (default: 180)");
    println!("  synth-mix  Generate 4 Indian-raga + dhol + 909 techno tracks and render a real mixed WAV demo");
    println!(
        "               --out <file.wav>     Output WAV path (default: ./sets/kiki_desi_demo.wav)"
    );
    println!("               --duration <secs>    Duration in seconds (default: 68)");
    println!("  analyze    Inspect BPM, vocal density, PickIn/Drop/MixOut cues & Camelot key of any audio file");
    println!("               <file>               Path to .mp3/.wav/.flac/.ogg/.m4a");
    println!("  moods      List built-in Indian/Hindi + techno mood presets");
    println!("  demo       Run dry-run core orchestrator command simulation (no audio)");
}

fn print_moods() {
    println!(
        "Built-in moods (or pass ANY free-form phrase like --mood \"monsoon midnight mumbai\"):"
    );
    println!();
    for (name, desc) in MoodProfile::list_presets() {
        println!("  {name:<18} {desc}");
    }
}

fn find_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

fn format_rules_summary(path: &Path, r: &DjRules) -> String {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("rules.md");
    format!(
        "{name} · {} · pitch<={:.1}% · voc-SC {:.0}% · voc-flt-bypass {} · live-kick {:.0}% · chorus-hold {}",
        r.source_mode.as_str(),
        r.max_vocal_pitch_shift_pct,
        r.vocal_sidechain_amount * 100.0,
        if r.vocal_filter_bypass { "ON" } else { "OFF" },
        if r.smart_kick_engine {
            r.live_kick_drive * 100.0
        } else {
            0.0
        },
        if r.let_chorus_complete { "ON" } else { "OFF" },
    )
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn load_rules_or_default(path: &Path) -> (DjRules, Option<SystemTime>) {
    match DjRules::load_from_file(path) {
        Ok(rules) => (rules, file_mtime(path)),
        Err(_) => (DjRules::default(), None),
    }
}

fn run_live(args: &[String]) {
    let mood_input = find_flag(args, "--mood").unwrap_or_else(|| "techno-bollywood".to_string());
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
        pending_mood_change: None,
        cached_json: String::new(),
        cached_at: None,
    }));

    if !no_ui {
        match start_web_ui(port, Arc::clone(&booth)) {
            Ok(url) => {
                println!("Hypnotic DJ Booth UI: {url}");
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
        match load_local_crate_with_rules(&dir, 0.72, &rules) {
            Ok(tracks) => {
                println!("Loaded & tempo-clustered {} local tracks.", tracks.len());
                if let Ok(mut guard) = engine.lock() {
                    for mut track in tracks {
                        track.metadata.title = clean_display_title(&track.metadata.title);
                        println!(
                            "  + {} ({:.1} BPM, {}, vocal {:.0}%, pick {:.0}s / drop {:.0}s)",
                            track.metadata.title,
                            track.analysis.bpm,
                            track.analysis.key,
                            track.analysis.vocal_density * 100.0,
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
            "Starting rolling mood downloader: keeping next {lookahead} tracks buffered in {} ...",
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
                    "  [READY] {} ({:.1} BPM, {}, vocal {:.0}%, drop @{:.0}s)",
                    sel.track.metadata.title,
                    sel.track.analysis.bpm,
                    sel.track.analysis.key,
                    sel.track.analysis.vocal_density * 100.0,
                    sel.track.analysis.drop_secs
                );
                played_ids.insert(sel.track.metadata.id.clone());
                if let Ok(mut guard) = engine.lock() {
                    guard.enqueue_planned(sel.track, sel.kind, sel.reason);
                }
                break;
            }
            if let Some(err) = st.last_error {
                eprintln!("  [downloader notice] {err}");
            }
            thread::sleep(Duration::from_millis(500));
        }
        downloader = Some(handle);
    }

    let recorder = record_path
        .as_ref()
        .map(|_| Arc::new(Mutex::new(Vec::<[f32; 2]>::new())));

    #[cfg(feature = "live-audio")]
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

    #[cfg(not(feature = "live-audio"))]
    {
        eprintln!(
            "Built without `live-audio` feature. Recompile with default features or use `render`."
        );
        std::process::exit(1);
    }

    let mut tick = 0u64;
    let mut tracks_since_surprise = 0usize;
    let mut mix_step = 0usize;

    loop {
        thread::sleep(Duration::from_millis(500));
        tick += 1;

        // Hot-reload rules.md every 2 seconds whenever edited!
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

        // Handle live mood changes requested from the Web UI!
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

        // Feed the mixer from the 5-song rolling downloader honoring rules.md continuity & wordplay!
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
                        "\n>> [QUEUED {}] {} ({:.1} BPM, {}, vocal {:.0}%) — {}",
                        sel.kind,
                        sel.track.metadata.title,
                        sel.track.analysis.bpm,
                        sel.track.analysis.key,
                        sel.track.analysis.vocal_density * 100.0,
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

fn print_hud(snap: &MixerSnapshot, downloader: Option<&RollingDownloaderHandle>) {
    println!(
        "\n[BAR {:03}.{} | {:.1} BPM | {} {} {:>3.0}% | CRUISE {:.0}/{:.0}s | 909-KICK {:.0}% | CARVE -{:.0}% | SC {:.0}%{}]",
        snap.bar,
        snap.beat_in_bar,
        snap.master_bpm,
        snap.transition_kind,
        snap.phase,
        snap.transition_progress * 100.0,
        snap.cruise_elapsed_secs,
        snap.cruise_budget_secs,
        snap.techno_bed_level * 100.0,
        snap.sub_carve_pct * 100.0,
        snap.sidechain_pct * 100.0,
        if snap.pre_drop_cut_active {
            " | PRE-DROP CUT!"
        } else {
            ""
        }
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
    let loop_tag = if deck.looping { " [FL-LOOP]" } else { "" };
    let lyr_tag = if deck.lyrics_heavy { " [LYRICS]" } else { "" };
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
    let mood_input = find_flag(args, "--mood").unwrap_or_else(|| "techno-bollywood".to_string());
    let duration_secs: f64 = find_flag(args, "--duration")
        .and_then(|v| v.parse().ok())
        .unwrap_or(180.0);
    let max_track_secs: Option<f64> =
        find_flag(args, "--max-track-secs").and_then(|v| v.parse().ok());
    let max_tracks: Option<usize> = find_flag(args, "--max-tracks").and_then(|v| v.parse().ok());

    let mood = MoodProfile::from_input_with_source(&mood_input, rules.source_mode);
    let mut tracks = match load_local_crate_with_rules(&local_dir, 0.72, &rules) {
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
        "Rendering {:.0}s '{}' mix from {} tracks using {}...",
        duration_secs,
        mood.slug,
        tracks.len(),
        format_rules_summary(&rules_path, &rules)
    );
    let mut engine = AutoDjEngine::with_rules(mood.mix_style, rules);
    engine.set_max_track_play_secs(max_track_secs);
    for t in tracks {
        println!(
            "  + {} ({:.2} BPM, {}, stems={}, gain {:.2}x, vocal {:.0}%, pick {:.0}s / drop {:.0}s)",
            clean_display_title(&t.metadata.title),
            t.analysis.bpm,
            t.analysis.key,
            if t.has_stems() { "4-STEM" } else { "stereo" },
            t.analysis.auto_gain,
            t.analysis.vocal_density * 100.0,
            t.analysis.pick_in_secs,
            t.analysis.drop_secs
        );
        engine.enqueue_track(t);
    }

    // Render offline while printing timestamped mix telemetry (tracks, BPMs, rates, strategies!)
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
    // Apply a smooth 2.2s musical cosine fade-out at the end of the rendered clip (no hard mid-word cut!)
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
        .unwrap_or_else(|| PathBuf::from("sets").join("kiki_desi_demo.wav"));
    let duration_secs: f64 = find_flag(args, "--duration")
        .and_then(|v| v.parse().ok())
        .unwrap_or(68.0);

    println!("=== Synthesizing 4-track KI/KI x Desi Techno Mix ===");
    let specs = [
        ("01 Mumbai Acid Warmup", 128.0_f32, 220.0_f32, 1u32),
        ("02 Bhairav Dhol Groove", 132.0, 246.94, 2),
        ("03 Trance Mandir Lift", 136.0, 261.63, 3),
        ("04 Warehouse Raga Peak", 140.0, 293.66, 4),
    ];

    let mut engine = AutoDjEngine::new(MixStyleConfig::kiki_desi_techno());
    engine.set_max_track_play_secs(Some(8.0));

    for (title, bpm, root_hz, seed) in specs {
        let buf = synth_kiki_desi_track(bpm, root_hz, 36.0, seed);
        let analysis = analyze_buffer(&buf);
        println!(
            "  + {:<24} | detected {:5.1} BPM | key {:>3} | vocal {:.0}% | gain {:.2}x",
            title,
            analysis.bpm,
            analysis.key,
            analysis.vocal_density * 100.0,
            analysis.auto_gain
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
                    "4 STUDIO STEMS (drums/bass/vocals/other via GPU Demucs)"
                } else {
                    "stereo fallback"
                }
            );
            println!("Duration:      {:.1}s", loaded.buffer.duration_secs());
            println!("BPM:           {:.1}", loaded.analysis.bpm);
            println!("First Beat:    {:.3}s", loaded.analysis.first_beat_secs);
            println!("Camelot Key:   {}", loaded.analysis.key);
            println!(
                "Vocal Density: {:.0}% ({})",
                loaded.analysis.vocal_density * 100.0,
                if loaded.analysis.vocal_density >= 0.44 {
                    "lyrics-heavy -> early club switch"
                } else {
                    "groove/instrumental"
                }
            );
            println!("Energy:        {:.2}", loaded.analysis.energy);
            println!(
                "Loudness:      {:.1} dBFS RMS (auto-gain {:.2}x)",
                loaded.analysis.rms_db, loaded.analysis.auto_gain
            );
            println!(
                "Structure:     PickIn @{:.1}s -> Drop @{:.1}s -> CleanTuneLoop @{:.1}s -> MixOut @{:.1}s",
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
    println!("Selector: HarmonicEnergySelector (Camelot + BPM + EnergyCurve)\n");

    let config = OrchestratorConfig {
        default_transition_style: TransitionStyle::EqSwap,
        default_transition_bars: 16,
        planned_set_tracks: 4,
        energy_curve: EnergyCurve::WarmUp {
            start: 0.45,
            peak: 0.90,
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
            bpm: 122.0,
            key: CamelotKey::new(8, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.45,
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
            bpm: 124.0,
            key: CamelotKey::new(9, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.62,
            duration_secs: 310.0,
            uri: "file:///crate/02_velvet_pulse.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 16.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-03"),
            title: "Solaris Lift".to_string(),
            artist: "Crate Gamma".to_string(),
            bpm: 126.0,
            key: CamelotKey::new(9, CamelotMode::B).expect("valid Camelot key"),
            energy: 0.78,
            duration_secs: 295.0,
            uri: "file:///crate/03_solaris_lift.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 8.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-04"),
            title: "Warehouse Peak".to_string(),
            artist: "Crate Delta".to_string(),
            bpm: 128.0,
            key: CamelotKey::new(10, CamelotMode::B).expect("valid Camelot key"),
            energy: 0.90,
            duration_secs: 340.0,
            uri: "file:///crate/04_warehouse_peak.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 4.0)],
        },
    ]
}
