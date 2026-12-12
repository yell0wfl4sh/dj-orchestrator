use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use dj_audio::mixer::{
    AutoDjEngine, DeckSnapshot, MixerSnapshot, QueuedTrackInfo, TransitionPhase,
};
use dj_audio::stems::{ArrangementSection, StemGains, StemWaveforms};
use dj_core::deck::DeckId;
use dj_curator::{MoodProfile, PrefetchState, UpcomingTrack};
use serde::{Deserialize, Serialize};

const INDEX_HTML: &str = include_str!("ui/index.html");

/// Shared bridge between the live DJ booth loop, audio engine, and embedded HTTP/SSE UI server.
pub struct BoothControl {
    pub engine: Arc<Mutex<AutoDjEngine>>,
    pub mood_slug: String,
    pub mood_description: String,
    pub source_mode: String,
    pub rules_summary: String,
    pub lookahead: usize,
    pub local_mode: bool,
    pub prefetch: PrefetchState,
    pub pending_mood_change: Option<String>,
    /// Shared serialized UI JSON cache (refreshed at <= 20 Hz so multiple browser tabs never starve audio!).
    pub cached_json: String,
    pub cached_at: Option<Instant>,
}

#[derive(Debug, Serialize)]
struct UiDeck {
    id: String,
    title: Option<String>,
    bpm: Option<f32>,
    key: Option<String>,
    vocal_density: f32,
    lyrics_heavy: bool,
    in_chorus: bool,
    vocal_active: bool,
    position_secs: f64,
    duration_secs: f64,
    pick_in_secs: Option<f64>,
    drop_secs: Option<f64>,
    clean_loop_secs: Option<f64>,
    mix_out_secs: Option<f64>,
    playing: bool,
    looping: bool,
    has_stems: bool,
    stem_gains: StemGains,
    stem_mutes: [bool; 4],
    sections: Vec<ArrangementSection>,
    stem_waveforms: Option<StemWaveforms>,
    sub: f32,
    low_mid: f32,
    mid: f32,
    high: f32,
    filter_knob: f32,
}

#[derive(Debug, Serialize)]
struct UiQueueItem {
    title: String,
    bpm: f32,
    key: String,
    duration_secs: f64,
    energy: f32,
    status: &'static str,
    note: String,
}

#[derive(Debug, Serialize)]
struct UiMeters {
    sub: f32,
    mid: f32,
    high: f32,
    rms: f32,
    peak: f32,
    waveform: Vec<f32>,
}

#[derive(Debug, Serialize)]
struct UiMoodPreset {
    name: &'static str,
    description: &'static str,
}

#[derive(Debug, Serialize)]
struct UiStatePayload {
    master_bpm: f32,
    bar: u64,
    beat_in_bar: u8,
    beat_phase: f32,
    paused: bool,
    active_deck: String,
    phase: String,
    phase_code: &'static str,
    transition_kind: String,
    transition_strategy: String,
    key_compatibility: f32,
    transition_reason: String,
    transition_progress: f32,
    cruise_elapsed_secs: f64,
    cruise_budget_secs: f64,
    techno_bed_level: f32,
    techno_bed_intensity: f32,
    smart_kick_enabled: bool,
    live_kick_drive: f32,
    sub_carve_pct: f32,
    sidechain_pct: f32,
    pre_drop_cut_active: bool,
    harmonic_pad_level: f32,
    tracks_played: usize,
    mood_slug: String,
    mood_description: String,
    source_mode: String,
    rules_summary: String,
    lookahead: usize,
    local_mode: bool,
    currently_downloading: Option<String>,
    last_error: Option<String>,
    deck_a: UiDeck,
    deck_b: UiDeck,
    queue: Vec<UiQueueItem>,
    meters: UiMeters,
    presets: Vec<UiMoodPreset>,
}

#[derive(Debug, Deserialize)]
struct MoodRequest {
    mood: String,
}

#[derive(Debug, Deserialize)]
struct BedRequest {
    intensity: f32,
}

#[derive(Debug, Deserialize)]
struct StemMuteRequest {
    deck: String,
    stem: usize,
}

/// Starts the loopback-only HTTP + 30fps SSE Web UI server on `127.0.0.1:<port>`.
pub fn start_web_ui(port: u16, booth: Arc<Mutex<BoothControl>>) -> Result<String, String> {
    let addr = format!("127.0.0.1:{port}");
    let listener =
        TcpListener::bind(&addr).map_err(|e| format!("failed to bind web UI on {addr}: {e}"))?;
    let url = format!("http://{addr}");

    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let booth_clone = Arc::clone(&booth);
            thread::spawn(move || {
                handle_client(stream, booth_clone);
            });
        }
    });

    Ok(url)
}

fn handle_client(mut stream: TcpStream, booth: Arc<Mutex<BoothControl>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));

    let (method, path, body) = match parse_http_request(&stream) {
        Some(req) => req,
        None => return,
    };

    match (method.as_str(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
            );
        }
        ("GET", "/api/state") => {
            let json = serialize_state(&booth);
            write_response(&mut stream, "200 OK", "application/json", json.as_bytes());
        }
        ("GET", "/api/events") => {
            stream_sse(&mut stream, &booth);
        }
        ("POST", "/api/mix-now") => {
            if let Ok(ctx) = booth.lock() {
                if let Ok(mut eng) = ctx.engine.lock() {
                    eng.trigger_mix_now();
                }
            }
            write_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
        }
        ("POST", "/api/surprise") => {
            if let Ok(ctx) = booth.lock() {
                if let Ok(mut eng) = ctx.engine.lock() {
                    eng.trigger_surprise_mix_now();
                }
            }
            write_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
        }
        ("POST", "/api/pause") => {
            let mut paused = false;
            if let Ok(ctx) = booth.lock() {
                if let Ok(mut eng) = ctx.engine.lock() {
                    paused = eng.toggle_pause();
                }
            }
            let resp = format!(r#"{{"ok":true,"paused":{paused}}}"#);
            write_response(&mut stream, "200 OK", "application/json", resp.as_bytes());
        }
        ("POST", "/api/bed") => {
            if let Ok(req) = serde_json::from_str::<BedRequest>(&body) {
                if let Ok(ctx) = booth.lock() {
                    if let Ok(mut eng) = ctx.engine.lock() {
                        eng.set_techno_bed_intensity(req.intensity);
                    }
                }
                write_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
            } else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"error":"invalid intensity"}"#,
                );
            }
        }
        ("POST", "/api/stem-mute") => {
            if let Ok(req) = serde_json::from_str::<StemMuteRequest>(&body) {
                let deck_id = if req.deck.eq_ignore_ascii_case("B") {
                    DeckId::B
                } else {
                    DeckId::A
                };
                let mut muted = false;
                if let Ok(ctx) = booth.lock() {
                    if let Ok(mut eng) = ctx.engine.lock() {
                        muted = eng.toggle_deck_stem_mute(deck_id, req.stem);
                    }
                }
                let resp = format!(r#"{{"ok":true,"muted":{muted}}}"#);
                write_response(&mut stream, "200 OK", "application/json", resp.as_bytes());
            } else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"error":"invalid stem mute payload"}"#,
                );
            }
        }
        ("POST", "/api/mood") => {
            if let Ok(req) = serde_json::from_str::<MoodRequest>(&body) {
                let cleaned = req.mood.trim().to_string();
                if !cleaned.is_empty() {
                    if let Ok(mut ctx) = booth.lock() {
                        ctx.pending_mood_change = Some(cleaned);
                    }
                    write_response(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#);
                } else {
                    write_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json",
                        br#"{"error":"empty mood"}"#,
                    );
                }
            } else {
                write_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json",
                    br#"{"error":"invalid mood payload"}"#,
                );
            }
        }
        _ => {
            write_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"Not Found",
            );
        }
    }
}

fn parse_http_request(stream: &TcpStream) -> Option<(String, String, String)> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).ok()? == 0 {
        return None;
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let raw_path = parts.next()?.to_string();
    let path = raw_path.split('?').next().unwrap_or(&raw_path).to_string();

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0).min(8192);
            }
        }
    }

    let mut body = String::new();
    if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).is_ok() {
            body = String::from_utf8_lossy(&buf).to_string();
        }
    }

    Some((method, path, body))
}

fn write_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn stream_sse(stream: &mut TcpStream, booth: &Arc<Mutex<BoothControl>>) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let header = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream\r\n",
        "Cache-Control: no-cache\r\n",
        "Connection: keep-alive\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }

    loop {
        let json = serialize_state(booth);
        let msg = format!("data: {json}\n\n");
        if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn serialize_state(booth: &Arc<Mutex<BoothControl>>) -> String {
    // Return cached JSON if refreshed within the last 45 ms (~22 Hz max lock rate across ALL clients!)
    if let Ok(ctx) = booth.lock() {
        if let Some(ts) = ctx.cached_at {
            if ts.elapsed() < Duration::from_millis(45) && !ctx.cached_json.is_empty() {
                return ctx.cached_json.clone();
            }
        }
    }
    let payload = build_payload(booth);
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    if let Ok(mut ctx) = booth.lock() {
        ctx.cached_json = json.clone();
        ctx.cached_at = Some(Instant::now());
    }
    json
}

fn build_payload(booth: &Arc<Mutex<BoothControl>>) -> UiStatePayload {
    let (
        engine_arc,
        mood_slug,
        mood_description,
        source_mode,
        rules_summary,
        lookahead,
        local_mode,
        prefetch,
    ) = match booth.lock() {
        Ok(ctx) => (
            Arc::clone(&ctx.engine),
            ctx.mood_slug.clone(),
            ctx.mood_description.clone(),
            ctx.source_mode.clone(),
            ctx.rules_summary.clone(),
            ctx.lookahead,
            ctx.local_mode,
            ctx.prefetch.clone(),
        ),
        Err(poisoned) => {
            let ctx = poisoned.into_inner();
            (
                Arc::clone(&ctx.engine),
                ctx.mood_slug.clone(),
                ctx.mood_description.clone(),
                ctx.source_mode.clone(),
                ctx.rules_summary.clone(),
                ctx.lookahead,
                ctx.local_mode,
                ctx.prefetch.clone(),
            )
        }
    };

    let snap: MixerSnapshot = match engine_arc.lock() {
        Ok(eng) => eng.snapshot(),
        Err(poisoned) => poisoned.into_inner().snapshot(),
    };

    let mut queue: Vec<UiQueueItem> = snap.queued_tracks.iter().map(map_engine_queue).collect();
    for item in &prefetch.upcoming_tracks {
        queue.push(map_prefetch_queue(item));
    }

    let phase_code = match snap.phase {
        TransitionPhase::Cruising => "CRUISING",
        TransitionPhase::TeaseInBackground => "TEASE",
        TransitionPhase::FlKickLoopBreak => "FL_LOOP",
        TransitionPhase::WordplayVocalEcho => "WORDPLAY",
        TransitionPhase::BuildAndBassSwap => "BASS_SWAP",
        TransitionPhase::GhostRideOut => "ECHO_RIDE",
    };

    let presets = MoodProfile::list_presets()
        .iter()
        .map(|&(name, description)| UiMoodPreset { name, description })
        .collect();

    UiStatePayload {
        master_bpm: snap.master_bpm,
        bar: snap.bar,
        beat_in_bar: snap.beat_in_bar,
        beat_phase: snap.beat_phase,
        paused: snap.paused,
        active_deck: snap.active_deck.to_string(),
        phase: snap.phase.to_string(),
        phase_code,
        transition_kind: snap.transition_kind.to_string(),
        transition_strategy: snap.transition_strategy.to_string(),
        key_compatibility: snap.key_compatibility,
        transition_reason: snap.transition_reason,
        transition_progress: snap.transition_progress,
        cruise_elapsed_secs: snap.cruise_elapsed_secs,
        cruise_budget_secs: snap.cruise_budget_secs,
        techno_bed_level: snap.techno_bed_level,
        techno_bed_intensity: snap.techno_bed_intensity,
        smart_kick_enabled: snap.smart_kick_enabled,
        live_kick_drive: snap.live_kick_drive,
        sub_carve_pct: snap.sub_carve_pct,
        sidechain_pct: snap.sidechain_pct,
        pre_drop_cut_active: snap.pre_drop_cut_active,
        harmonic_pad_level: snap.harmonic_pad_level,
        tracks_played: snap.tracks_played,
        mood_slug,
        mood_description,
        source_mode,
        rules_summary,
        lookahead,
        local_mode,
        currently_downloading: prefetch.currently_downloading,
        last_error: prefetch.last_error,
        deck_a: map_deck(&snap.deck_a),
        deck_b: map_deck(&snap.deck_b),
        queue,
        meters: UiMeters {
            sub: snap.meters.sub_energy,
            mid: snap.meters.mid_energy,
            high: snap.meters.high_energy,
            rms: snap.meters.master_rms,
            peak: snap.meters.master_peak,
            waveform: snap.meters.waveform,
        },
        presets,
    }
}

fn map_deck(d: &DeckSnapshot) -> UiDeck {
    UiDeck {
        id: d.id.to_string(),
        title: d.title.clone(),
        bpm: d.bpm,
        key: d.key.map(|k| k.to_string()),
        vocal_density: d.vocal_density,
        lyrics_heavy: d.lyrics_heavy,
        in_chorus: d.in_chorus,
        vocal_active: d.vocal_active,
        position_secs: d.position_secs,
        duration_secs: d.duration_secs,
        pick_in_secs: d.pick_in_secs,
        drop_secs: d.drop_secs,
        clean_loop_secs: d.clean_loop_secs,
        mix_out_secs: d.mix_out_secs,
        playing: d.playing,
        looping: d.looping,
        has_stems: d.has_stems,
        stem_gains: d.stem_gains,
        stem_mutes: d.stem_mutes,
        sections: d.sections.clone(),
        stem_waveforms: d.stem_waveforms.clone(),
        sub: d.bands.sub,
        low_mid: d.bands.low_mid,
        mid: d.bands.mid,
        high: d.bands.high,
        filter_knob: d.filter_knob,
    }
}

fn map_engine_queue(q: &QueuedTrackInfo) -> UiQueueItem {
    let status = match q.transition_kind {
        dj_audio::mixer::TransitionKind::WordplaySurprise => "SURPRISE NEXT",
        dj_audio::mixer::TransitionKind::SeamlessThread => "CUED NEXT",
    };
    UiQueueItem {
        title: q.title.clone(),
        bpm: q.bpm,
        key: q.key.to_string(),
        duration_secs: q.duration_secs,
        energy: q.energy,
        status,
        note: q.reason.clone(),
    }
}

fn map_prefetch_queue(u: &UpcomingTrack) -> UiQueueItem {
    UiQueueItem {
        title: u.title.clone(),
        bpm: u.bpm,
        key: u.key.clone(),
        duration_secs: u.duration_secs,
        energy: u.energy,
        status: "READY",
        note: String::new(),
    }
}
