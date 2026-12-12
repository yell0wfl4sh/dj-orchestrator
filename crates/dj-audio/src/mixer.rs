use std::collections::VecDeque;
use std::fmt;

use dj_core::deck::DeckId;
use dj_core::rules::DjRules;
use dj_core::track::CamelotKey;

use crate::analysis::camelot_root_hz;
use crate::deck_player::{AudioDeck, LoadedTrack};
use crate::dsp::{BandGains, Biquad, MasterLimiter};
use crate::slicer::{HarmonicBridgePad, TechnoDrumBed};
use crate::ENGINE_SAMPLE_RATE;

/// Style preset tuning how the KI/KI + FL mixing engine choreographs transitions.
#[derive(Debug, Clone)]
pub struct MixStyleConfig {
    /// Total overlapping transition length in 4/4 bars (typically 16 or 24 for KI/KI techno).
    pub transition_bars: u32,
    /// Optional target club BPM floor/ceiling (`(min_bpm, max_bpm)`).
    pub bpm_window: (f32, f32),
    /// Whether to blend the 909 techno kick/hat bed during FL loop breaks for relentless drive.
    pub techno_bed_intensity: f32,
    /// Length in beats of the initial FL beat/kick loop during Phase 2 (`4.0` = 1 bar, `8.0` = 2 bars).
    pub fl_loop_beats: f64,
    /// Subtle key-locked harmonic bridge pad level underneath transitions (`0.0..=0.6`).
    pub harmonic_drone_glue: f32,
}

impl Default for MixStyleConfig {
    fn default() -> Self {
        Self::kiki_desi_techno()
    }
}

impl MixStyleConfig {
    /// Hypnotic, high-energy KI/KI-inspired techno + Hindi/Indian blending.
    pub fn kiki_desi_techno() -> Self {
        Self {
            transition_bars: 16,
            bpm_window: (124.0, 142.0),
            techno_bed_intensity: 0.42,
            fl_loop_beats: 4.0,
            harmonic_drone_glue: 0.22,
        }
    }

    /// Deep late-night hypnotic transitions (longer 24-bar overlapping journeys).
    pub fn hypnotic_extended() -> Self {
        Self {
            transition_bars: 24,
            bpm_window: (128.0, 144.0),
            techno_bed_intensity: 0.48,
            fl_loop_beats: 8.0,
            harmonic_drone_glue: 0.26,
        }
    }

    /// Warm sunset melodic groove (gentler percussion bed, 116–128 BPM).
    pub fn chill_groove() -> Self {
        Self {
            transition_bars: 16,
            bpm_window: (116.0, 128.0),
            techno_bed_intensity: 0.15,
            fl_loop_beats: 4.0,
            harmonic_drone_glue: 0.28,
        }
    }

    /// Applies overrides from user-editable `rules.md`.
    pub fn with_rules(mut self, rules: &DjRules) -> Self {
        self.transition_bars = rules.transition_bars;
        self.bpm_window = (rules.min_bpm, rules.max_bpm);
        self.techno_bed_intensity = rules.techno_bed_intensity;
        self.fl_loop_beats = rules.fl_loop_beats;
        self.harmonic_drone_glue = rules.harmonic_drone_glue;
        self
    }
}

/// High-level transition choreography style selected for the incoming track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    /// Seamless continuous flow: FL beat/kick loop + key-locked harmonic thread + drop-aligned bass swap.
    SeamlessThread,
    /// Creative surprise pivot: isolates outgoing vocal/lyric phrase into rhythmic dub echo, then drops into a wildcard/word-linked song!
    WordplaySurprise,
}

impl fmt::Display for TransitionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SeamlessThread => f.write_str("SEAMLESS THREAD"),
            Self::WordplaySurprise => f.write_str("WORDPLAY SURPRISE"),
        }
    }
}

/// Active phase of a pro KI/KI + FL overlapping transition or Wordplay Vocal-Echo Pivot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionPhase {
    /// Single active deck riding the floor; next track queued & waiting for golden exit window.
    Cruising,
    /// Phase 1: Incoming track enters beat-locked in the background (Sub killed, HPF sweeping down).
    TeaseInBackground,
    /// Phase 2 (Seamless): FL beat break — outgoing engages kick/groove loop while incoming melody blooms.
    FlKickLoopBreak,
    /// Phase 2 (Wordplay): Outgoing vocals spotlighted into rhythmic dub echo freeze before surprise drop!
    WordplayVocalEcho,
    /// Phase 3: Build tension (loop roll / echo suspension) -> instant downbeat Bass/Kick Swap!
    BuildAndBassSwap,
    /// Phase 4: Incoming owns full Drop & sub/kick; outgoing rides out through resonant HPF + dub echo tail.
    GhostRideOut,
}

impl fmt::Display for TransitionPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cruising => f.write_str("CRUISING"),
            Self::TeaseInBackground => f.write_str("1/4 TEASE-BG"),
            Self::FlKickLoopBreak => f.write_str("2/4 FL-KICK-LOOP"),
            Self::WordplayVocalEcho => f.write_str("2/4 VOCAL-ECHO-PIVOT"),
            Self::BuildAndBassSwap => f.write_str("3/4 BUILD->DROP-SWAP"),
            Self::GhostRideOut => f.write_str("4/4 ECHO-RIDEOUT"),
        }
    }
}

/// A queued track paired with the curator's transition style & musical rationale.
#[derive(Debug, Clone)]
pub struct PlannedQueueItem {
    pub track: LoadedTrack,
    pub kind: TransitionKind,
    pub reason: String,
}

#[derive(Debug, Clone)]
struct ActiveTransition {
    from_deck: DeckId,
    to_deck: DeckId,
    kind: TransitionKind,
    reason: String,
    start_beat: f64,
    total_beats: f64,
    start_bpm: f32,
    target_bpm: f32,
    from_root_hz: f32,
    to_root_hz: f32,
    fl_loop_engaged: bool,
    roll_halved: bool,
    bass_swapped: bool,
    phase: TransitionPhase,
}

/// Lightweight real-time audio meters for driving hypnotic 60fps visuals.
#[derive(Debug, Clone)]
pub struct AudioMeters {
    pub sub_energy: f32,
    pub mid_energy: f32,
    pub high_energy: f32,
    pub master_rms: f32,
    pub master_peak: f32,
    pub waveform: Vec<f32>,
}

/// Summary of a track sitting inside the mixer engine's ready queue.
#[derive(Debug, Clone)]
pub struct QueuedTrackInfo {
    pub title: String,
    pub bpm: f32,
    pub key: CamelotKey,
    pub duration_secs: f64,
    pub energy: f32,
    pub vocal_density: f32,
    pub transition_kind: TransitionKind,
    pub reason: String,
}

/// Real-time telemetry snapshot for CLI HUD and Web UI rendering.
#[derive(Debug, Clone)]
pub struct DeckSnapshot {
    pub id: DeckId,
    pub title: Option<String>,
    pub bpm: Option<f32>,
    pub key: Option<CamelotKey>,
    pub vocal_density: f32,
    pub lyrics_heavy: bool,
    pub in_chorus: bool,
    pub vocal_active: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub pick_in_secs: Option<f64>,
    pub drop_secs: Option<f64>,
    pub clean_loop_secs: Option<f64>,
    pub mix_out_secs: Option<f64>,
    pub playing: bool,
    pub looping: bool,
    pub bands: BandGains,
    pub filter_knob: f32,
}

#[derive(Debug, Clone)]
pub struct MixerSnapshot {
    pub master_bpm: f32,
    pub bar: u64,
    pub beat_in_bar: u8,
    pub beat_phase: f32,
    pub paused: bool,
    pub active_deck: DeckId,
    pub phase: TransitionPhase,
    pub transition_kind: TransitionKind,
    pub transition_reason: String,
    pub transition_progress: f32,
    pub cruise_elapsed_secs: f64,
    pub cruise_budget_secs: f64,
    pub techno_bed_level: f32,
    pub techno_bed_intensity: f32,
    pub smart_kick_enabled: bool,
    pub live_kick_drive: f32,
    pub sub_carve_pct: f32,
    pub sidechain_pct: f32,
    pub pre_drop_cut_active: bool,
    pub harmonic_pad_level: f32,
    pub queued_count: usize,
    pub queued_tracks: Vec<QueuedTrackInfo>,
    pub tracks_played: usize,
    pub deck_a: DeckSnapshot,
    pub deck_b: DeckSnapshot,
    pub meters: AudioMeters,
}

struct LiveMeterTracker {
    sub_lp: Biquad,
    high_hp: Biquad,
    sub_env: f32,
    mid_env: f32,
    high_env: f32,
    rms_env: f32,
    peak_env: f32,
    waveform: [f32; 64],
    wave_pos: usize,
    sample_counter: u32,
}

impl LiveMeterTracker {
    fn new(sr: f32) -> Self {
        Self {
            sub_lp: Biquad::lowpass(sr, 150.0, 0.707),
            high_hp: Biquad::highpass(sr, 3_600.0, 0.707),
            sub_env: 0.0,
            mid_env: 0.0,
            high_env: 0.0,
            rms_env: 0.0,
            peak_env: 0.0,
            waveform: [0.0; 64],
            wave_pos: 0,
            sample_counter: 0,
        }
    }

    #[inline]
    fn push(&mut self, frame: [f32; 2]) {
        let mono = (frame[0] + frame[1]) * 0.5;
        let sub = self.sub_lp.process(frame);
        let sub_m = ((sub[0] + sub[1]) * 0.5).abs();
        let high = self.high_hp.process(frame);
        let high_m = ((high[0] + high[1]) * 0.5).abs();
        let mid_m = (mono.abs() - sub_m * 0.6 - high_m * 0.5).max(0.0);
        let peak = frame[0].abs().max(frame[1].abs());

        self.sub_env = smooth_meter(self.sub_env, sub_m * 2.1);
        self.mid_env = smooth_meter(self.mid_env, mid_m * 2.4);
        self.high_env = smooth_meter(self.high_env, high_m * 3.5);
        self.rms_env = smooth_meter(self.rms_env, mono.abs() * 1.9);
        self.peak_env = smooth_meter(self.peak_env, peak);

        self.sample_counter = self.sample_counter.wrapping_add(1);
        if self.sample_counter.is_multiple_of(16) {
            self.waveform[self.wave_pos] = mono.clamp(-1.0, 1.0);
            self.wave_pos = (self.wave_pos + 1) % self.waveform.len();
        }
    }

    fn snapshot(&self) -> AudioMeters {
        let mut ordered = Vec::with_capacity(self.waveform.len());
        for i in 0..self.waveform.len() {
            ordered.push(self.waveform[(self.wave_pos + i) % self.waveform.len()]);
        }
        AudioMeters {
            sub_energy: self.sub_env.clamp(0.0, 1.0),
            mid_energy: self.mid_env.clamp(0.0, 1.0),
            high_energy: self.high_env.clamp(0.0, 1.0),
            master_rms: self.rms_env.clamp(0.0, 1.0),
            master_peak: self.peak_env.clamp(0.0, 1.0),
            waveform: ordered,
        }
    }
}

#[inline]
fn smooth_meter(current: f32, sample: f32) -> f32 {
    if sample > current {
        current + (sample - current) * 0.045
    } else {
        current * 0.99935
    }
}

/// Dual-deck real-time DJ engine honoring `rules.md` for lyrics-aware pacing, drop-aligned pick/drop,
/// continuous harmonic-thread seamless transitions, and occasional wordplay surprise pivots.
pub struct AutoDjEngine {
    config: MixStyleConfig,
    rules: DjRules,
    deck_a: AudioDeck,
    deck_b: AudioDeck,
    active_deck: DeckId,
    queue: VecDeque<PlannedQueueItem>,
    transition: Option<ActiveTransition>,
    last_reason: String,
    last_kind: TransitionKind,
    master_bpm: f32,
    total_beats: f64,
    drum_bed: TechnoDrumBed,
    bridge_pad: HarmonicBridgePad,
    limiter: MasterLimiter,
    meters: LiveMeterTracker,
    live_sub_carve_pct: f32,
    live_sidechain_depth: f32,
    live_pre_drop_cut: bool,
    tracks_played: usize,
    paused: bool,
    force_mix_now: Option<TransitionKind>,
    /// Optional explicit CLI override for demo renders.
    max_track_play_secs_override: Option<f64>,
    current_track_started_beat: f64,
}

impl AutoDjEngine {
    pub fn new(config: MixStyleConfig) -> Self {
        Self::with_rules(config, DjRules::default())
    }

    pub fn with_rules(config: MixStyleConfig, rules: DjRules) -> Self {
        let sr = ENGINE_SAMPLE_RATE as f32;
        Self {
            config: config.with_rules(&rules),
            rules,
            deck_a: AudioDeck::new(DeckId::A),
            deck_b: AudioDeck::new(DeckId::B),
            active_deck: DeckId::A,
            queue: VecDeque::new(),
            transition: None,
            last_reason: "Honoring rules.md — waiting for first drop".to_string(),
            last_kind: TransitionKind::SeamlessThread,
            master_bpm: 132.0,
            total_beats: 0.0,
            drum_bed: TechnoDrumBed::new(sr),
            bridge_pad: HarmonicBridgePad::new(sr),
            limiter: MasterLimiter::new(sr),
            meters: LiveMeterTracker::new(sr),
            live_sub_carve_pct: 0.0,
            live_sidechain_depth: 0.0,
            live_pre_drop_cut: false,
            tracks_played: 0,
            paused: false,
            force_mix_now: None,
            max_track_play_secs_override: None,
            current_track_started_beat: 0.0,
        }
    }

    /// Hot-reloads user-edited rules from `rules.md` cleanly while playback continues.
    pub fn apply_rules(&mut self, rules: DjRules) {
        self.config = self.config.clone().with_rules(&rules);
        self.rules = rules;
    }

    pub fn rules(&self) -> &DjRules {
        &self.rules
    }

    /// Explicit override for cruise duration per track (useful for short synth demos).
    pub fn set_max_track_play_secs(&mut self, secs: Option<f64>) {
        self.max_track_play_secs_override = secs;
    }

    /// Triggers an immediate Seamless KI/KI + FL overlapping transition on the next bar downbeat.
    pub fn trigger_mix_now(&mut self) {
        if self.transition.is_none() && !self.queue.is_empty() {
            self.force_mix_now = Some(TransitionKind::SeamlessThread);
        }
    }

    /// Triggers an immediate Wordplay Vocal-Echo Surprise Pivot on the next bar downbeat!
    pub fn trigger_surprise_mix_now(&mut self) {
        if self.transition.is_none() && !self.queue.is_empty() {
            self.force_mix_now = Some(TransitionKind::WordplaySurprise);
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn toggle_pause(&mut self) -> bool {
        self.paused = !self.paused;
        self.paused
    }

    pub fn set_mix_style(&mut self, style: MixStyleConfig) {
        self.config = style.with_rules(&self.rules);
    }

    pub fn set_techno_bed_intensity(&mut self, intensity: f32) {
        let clamped = intensity.clamp(0.0, 1.0);
        self.config.techno_bed_intensity = clamped;
        self.rules.techno_bed_intensity = clamped;
        self.rules.live_kick_drive = clamped;
    }

    /// Clears waiting queued tracks (e.g. when switching moods live) without interrupting playback.
    pub fn clear_queue(&mut self) {
        self.queue.clear();
    }

    /// Enqueues a track with default SeamlessThread transition planning.
    pub fn enqueue_track(&mut self, track: LoadedTrack) {
        self.enqueue_planned(
            track,
            TransitionKind::SeamlessThread,
            "Harmonic & chroma continuity match".to_string(),
        );
    }

    /// Enqueues a track with an explicit transition style and DJ Brain rationale.
    pub fn enqueue_planned(&mut self, track: LoadedTrack, kind: TransitionKind, reason: String) {
        if self.deck_a.track().is_none() && self.deck_b.track().is_none() {
            // Skip slow intros on the opener if configured in rules.md!
            let start = if self.rules.skip_slow_intros {
                track.intro_secs()
            } else {
                track.analysis.first_beat_secs
            };
            self.master_bpm = clamp_bpm_to_window(track.analysis.bpm, self.config.bpm_window);
            let (_, lyrics_heavy) = self.rules.cruise_budget_secs(track.analysis.vocal_density);
            self.last_reason = if lyrics_heavy {
                format!(
                    "Opener picked @ {:.0}s (Drop {:.0}s) · Lyrics-heavy ({:.0}%) -> tight club exit",
                    start,
                    track.drop_secs(),
                    track.analysis.vocal_density * 100.0
                )
            } else {
                format!(
                    "Opener picked @ {:.0}s (Drop {:.0}s) · Club groove locked",
                    start,
                    track.drop_secs()
                )
            };
            self.deck_a.load(track, start);
            self.deck_a.snap_fader(1.0);
            self.deck_a.set_bands(BandGains::unity());
            self.deck_a.play();
            self.active_deck = DeckId::A;
            self.tracks_played = 1;
            self.current_track_started_beat = self.total_beats;
        } else {
            self.queue.push_back(PlannedQueueItem {
                track,
                kind,
                reason,
            });
        }
    }

    pub fn queued_count(&self) -> usize {
        self.queue.len()
    }

    pub fn tracks_played(&self) -> usize {
        self.tracks_played
    }

    pub fn is_idle(&self) -> bool {
        !self.deck_a.is_playing() && !self.deck_b.is_playing() && self.queue.is_empty()
    }

    /// Returns a clone of the currently active track's analysis + metadata for intelligent next selection.
    pub fn active_track_copy(&self) -> Option<LoadedTrack> {
        self.deck_ref(self.active_deck).track().cloned()
    }

    fn active_cruise_budget_secs(&self) -> (f64, bool) {
        if let Some(override_secs) = self.max_track_play_secs_override {
            return (override_secs, false);
        }
        let Some(track) = self.deck_ref(self.active_deck).track() else {
            return (self.rules.max_play_secs, false);
        };
        self.rules.cruise_budget_secs(track.analysis.vocal_density)
    }

    pub fn snapshot(&self) -> MixerSnapshot {
        let bar = (self.total_beats / 4.0).floor() as u64 + 1;
        let beat_in_bar = ((self.total_beats.floor() as u64) % 4) as u8 + 1;
        let (phase, progress, kind, reason) = match &self.transition {
            Some(tr) => {
                let p = ((self.total_beats - tr.start_beat) / tr.total_beats).clamp(0.0, 1.0);
                (tr.phase, p as f32, tr.kind, tr.reason.clone())
            }
            None => (
                TransitionPhase::Cruising,
                0.0,
                self.last_kind,
                self.last_reason.clone(),
            ),
        };

        let (cruise_budget_secs, _) = self.active_cruise_budget_secs();
        let cruise_elapsed_secs = ((self.total_beats - self.current_track_started_beat).max(0.0))
            * (60.0 / f64::from(self.master_bpm.max(60.0)));

        MixerSnapshot {
            master_bpm: self.master_bpm,
            bar,
            beat_in_bar,
            beat_phase: self.total_beats.fract() as f32,
            paused: self.paused,
            active_deck: self.active_deck,
            phase,
            transition_kind: kind,
            transition_reason: reason,
            transition_progress: progress,
            cruise_elapsed_secs,
            cruise_budget_secs,
            techno_bed_level: self.drum_bed.level(),
            techno_bed_intensity: self.config.techno_bed_intensity,
            smart_kick_enabled: self.rules.smart_kick_engine,
            live_kick_drive: self.rules.live_kick_drive,
            sub_carve_pct: self.live_sub_carve_pct,
            sidechain_pct: self.live_sidechain_depth,
            pre_drop_cut_active: self.live_pre_drop_cut,
            harmonic_pad_level: self.bridge_pad.level(),
            queued_count: self.queue.len(),
            queued_tracks: self
                .queue
                .iter()
                .map(|q| QueuedTrackInfo {
                    title: q.track.metadata.title.clone(),
                    bpm: q.track.analysis.bpm,
                    key: q.track.analysis.key,
                    duration_secs: q.track.buffer.duration_secs(),
                    energy: q.track.analysis.energy,
                    vocal_density: q.track.analysis.vocal_density,
                    transition_kind: q.kind,
                    reason: q.reason.clone(),
                })
                .collect(),
            tracks_played: self.tracks_played,
            deck_a: snapshot_deck(&self.deck_a, &self.rules),
            deck_b: snapshot_deck(&self.deck_b, &self.rules),
            meters: self.meters.snapshot(),
        }
    }

    fn deck_mut(&mut self, id: DeckId) -> &mut AudioDeck {
        match id {
            DeckId::A | DeckId::C => &mut self.deck_a,
            DeckId::B | DeckId::D => &mut self.deck_b,
        }
    }

    fn deck_ref(&self, id: DeckId) -> &AudioDeck {
        match id {
            DeckId::A | DeckId::C => &self.deck_a,
            DeckId::B | DeckId::D => &self.deck_b,
        }
    }

    /// Generates a block of stereo frames (used by both live `cpal` callback and offline WAV render).
    pub fn process_block(&mut self, out: &mut [[f32; 2]]) {
        for frame in out.iter_mut() {
            *frame = self.next_frame();
        }
    }

    /// Generates one stereo master output frame and advances the beat clock & transition choreography.
    #[inline]
    pub fn next_frame(&mut self) -> [f32; 2] {
        if self.paused {
            self.meters.push([0.0, 0.0]);
            return [0.0, 0.0];
        }

        let beats_per_sample = f64::from(self.master_bpm) / (60.0 * f64::from(ENGINE_SAMPLE_RATE));
        let prev_beat_floor = self.total_beats.floor() as u64;
        self.total_beats += beats_per_sample;
        let curr_beat_floor = self.total_beats.floor() as u64;
        let beat_phase = self.total_beats.fract();

        // Trigger new overlapping transition cleanly on a bar downbeat when golden exit window arrives
        // or when the DJ hits MIX NOW / SURPRISE.
        if self.transition.is_none()
            && curr_beat_floor != prev_beat_floor
            && curr_beat_floor.is_multiple_of(4)
        {
            self.maybe_start_transition(beat_phase);
        }

        // Update Seamless Thread / Wordplay choreography OR full-time Smart Live Kick Remix engine.
        self.update_transition();

        // Lock 909 drum rack + FL sidechain pump directly to the active track's analyzed beat grid
        // while cruising (so kicks NEVER drift off original Hindi tracks!), or to master clock during transitions.
        let (drum_phase, drum_beat_in_bar) = if self.transition.is_none() {
            self.deck_ref(self.active_deck)
                .grid_beat_position()
                .unwrap_or((beat_phase, (curr_beat_floor % 4) as u8))
        } else {
            (beat_phase, (curr_beat_floor % 4) as u8)
        };

        // Mix Deck A + Deck B + 909/Rumble Techno Rack + Key-Locked Harmonic Bridge Pad.
        let mut a = self.deck_a.next_frame(self.master_bpm);
        let mut b = self.deck_b.next_frame(self.master_bpm);

        // Apply smooth FL-Studio style rhythmic sidechain ducking on the original song around every 909 kick!
        if self.live_sidechain_depth > 0.005 && !self.live_pre_drop_cut {
            let bp = drum_phase as f32;
            let duck = (1.0 - self.live_sidechain_depth * (-bp * 8.5).exp()).clamp(0.32, 1.0);
            a[0] *= duck;
            a[1] *= duck;
            b[0] *= duck;
            b[1] *= duck;
        }

        let bed = self
            .drum_bed
            .next_frame(drum_phase, drum_beat_in_bar, self.master_bpm);
        let pad = self.bridge_pad.next_frame(drum_phase);

        let sum = [a[0] + b[0] + bed[0] + pad[0], a[1] + b[1] + bed[1] + pad[1]];
        let out = self.limiter.process(sum);
        self.meters.push(out);
        out
    }

    fn maybe_start_transition(&mut self, beat_phase: f64) {
        if self.queue.is_empty() {
            return;
        }

        let (budget_secs, lyrics_heavy) = self.active_cruise_budget_secs();
        let active = self.deck_ref(self.active_deck);
        let Some(current_track) = active.track() else {
            return;
        };

        let transition_secs =
            f64::from(self.config.transition_bars * 4) * (60.0 / f64::from(self.master_bpm));
        let pos = active.position_secs();
        let remaining = active.remaining_secs();
        let is_finished = active.is_finished();
        let mix_out = current_track.mix_out_secs();
        let current_key = current_track.analysis.key;
        let current_vocal = current_track.analysis.vocal_density;
        let in_chorus = current_track.analysis.is_in_chorus(pos);
        let vocal_active = current_track.analysis.is_vocal_active(pos);

        let played_beats = (self.total_beats - self.current_track_started_beat).max(0.0);
        let played_secs = played_beats * (60.0 / f64::from(self.master_bpm.max(60.0)));

        // Honor rules.md: NEVER drag out a full 5-minute song,
        // BUT NEVER switch mid-chorus or mid-word (unless intentionally executing WordplaySurprise)!
        let hit_budget = played_secs >= budget_secs;
        let hit_structural_exit = pos >= mix_out && played_secs >= 20.0;
        let must_exit_now = remaining <= transition_secs + 3.0 || is_finished;
        let manual_kind = self.force_mix_now.take();

        let wants_mix = manual_kind.is_some() || hit_budget || hit_structural_exit || must_exit_now;
        if !wants_mix {
            return;
        }

        let upcoming_kind = manual_kind.unwrap_or_else(|| {
            self.queue
                .front()
                .map(|q| q.kind)
                .unwrap_or(TransitionKind::SeamlessThread)
        });

        // Chorus Completion & No-Word-Cut Guard (applies to automatic Seamless transitions!)
        if manual_kind.is_none()
            && !must_exit_now
            && upcoming_kind != TransitionKind::WordplaySurprise
        {
            if self.rules.let_chorus_complete
                && in_chorus
                && played_secs < budget_secs + self.rules.chorus_hold_max_secs
            {
                self.last_reason =
                    "Chorus on air — holding 100% volume until chorus completes cleanly"
                        .to_string();
                return;
            }

            if self.rules.avoid_switching_on_words
                && vocal_active
                && played_secs < budget_secs + self.rules.vocal_hold_max_secs
            {
                self.last_reason =
                    "Vocals active — waiting for clean instrumental tune gap (no word cuts)"
                        .to_string();
                return;
            }
        }

        let Some(planned) = self.queue.pop_front() else {
            return;
        };

        let kind = manual_kind.unwrap_or(planned.kind);
        let next_track = planned.track;

        let from_deck = self.active_deck;
        let to_deck = if from_deck == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        };

        let bars = match kind {
            TransitionKind::SeamlessThread => self.config.transition_bars.max(8),
            TransitionKind::WordplaySurprise => self.rules.wordplay_pivot_bars.clamp(4, 16),
        };
        let total_beats = f64::from(bars * 4);

        // Compute Pick-In point so incoming track's DROP hits right on the Bass Swap downbeat!
        // In SeamlessThread, Bass Swap lands at 75% progress (e.g. Bar 13 of 16 -> 12 bars tease).
        // In WordplaySurprise, Surprise Drop lands at 75% progress (e.g. Bar 7 of 8 -> 6 bars echo hold).
        let beats_to_swap = total_beats * 0.75;
        let next_entry = if self.rules.align_incoming_drop_to_bass_swap {
            next_track.drop_aligned_entry_secs(beats_to_swap, self.rules.skip_slow_intros)
        } else if self.rules.skip_slow_intros {
            next_track.intro_secs()
        } else {
            next_track.analysis.first_beat_secs
        };

        let target_bpm = clamp_bpm_to_window(next_track.analysis.bpm, self.config.bpm_window);
        let from_root_hz = camelot_root_hz(current_key);
        let to_root_hz = camelot_root_hz(next_track.analysis.key);

        let trigger_note = if manual_kind.is_some() {
            "Manual trigger".to_string()
        } else if hit_budget && lyrics_heavy {
            format!(
                "Lyrics-heavy ({:.0}%) -> early exit @ {:.0}s",
                current_vocal * 100.0,
                played_secs
            )
        } else if hit_budget {
            format!("Club pacing limit ({:.0}s)", budget_secs)
        } else {
            "Phrase MixOut cue".to_string()
        };
        let reason = format!(
            "{trigger_note} · {} · Drop-synced @ {:.0}s",
            planned.reason, next_entry
        );

        let incoming = self.deck_mut(to_deck);
        incoming.load(next_track, next_entry);
        incoming.align_to_beat_phase(beat_phase);
        incoming.snap_fader(0.0);
        incoming.set_bands(BandGains {
            sub: 0.0,
            low_mid: 0.25,
            mid: 0.18,
            high: 0.35,
        });
        incoming.set_filter(0.58);
        incoming.play();

        self.tracks_played += 1;
        self.last_kind = kind;
        self.last_reason = reason.clone();

        self.transition = Some(ActiveTransition {
            from_deck,
            to_deck,
            kind,
            reason,
            start_beat: self.total_beats,
            total_beats,
            start_bpm: self.master_bpm,
            target_bpm,
            from_root_hz,
            to_root_hz,
            fl_loop_engaged: false,
            roll_halved: false,
            bass_swapped: false,
            phase: TransitionPhase::TeaseInBackground,
        });
    }

    fn update_smart_cruise_kick(&mut self) {
        self.bridge_pad.set_target(110.0, 0.0);

        if !self.rules.smart_kick_engine || self.rules.live_kick_drive <= 0.01 {
            self.drum_bed.set_level(0.0);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            self.deck_mut(self.active_deck)
                .set_bands(BandGains::unity());
            return;
        }

        let active_id = self.active_deck;
        let info = {
            let deck = self.deck_ref(active_id);
            let pos = deck.position_secs();
            deck.track().map(|t| {
                (
                    t.analysis.native_kick_at(pos),
                    t.analysis.kick_dominance,
                    camelot_root_hz(t.analysis.key),
                    self.rules.pre_drop_kick_cut && t.analysis.is_pre_drop_tension_bar(pos),
                )
            })
        };

        let Some((native_kick, kick_dom, root_hz, pre_drop_cut)) = info else {
            self.drum_bed.set_level(0.0);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            return;
        };

        // Intelligently adapt kick injection to the song's own percussion on this bar:
        // - Soft/acoustic/vocal Hindi sections get full driving KI/KI 909 + Berlin rumble!
        // - Bars that already have massive native club kicks get tasteful reinforcement without mud.
        let adaptive_scale = if native_kick < 0.55 {
            1.0
        } else if native_kick < 0.78 {
            0.82
        } else {
            (1.0 - 0.42 * kick_dom).clamp(0.45, 0.80)
        };

        let effective_kick = (self.rules.live_kick_drive * adaptive_scale).clamp(0.0, 1.0);
        self.drum_bed
            .configure_groove(root_hz, self.rules.techno_rumble_amount, pre_drop_cut);
        self.drum_bed.set_level(effective_kick);

        // Automatically carve a clean <140Hz sub pocket in the original track so our 909 + rumble hits clean!
        let carve = if pre_drop_cut {
            0.15
        } else {
            (effective_kick * self.rules.auto_sub_carve).clamp(0.0, 0.85)
        };
        let orig_sub = (1.0 - carve).clamp(0.16, 1.0);
        self.deck_mut(active_id).set_bands(BandGains {
            sub: orig_sub,
            low_mid: 1.0,
            mid: 1.0,
            high: 1.0,
        });

        self.live_sub_carve_pct = carve;
        self.live_sidechain_depth = if pre_drop_cut {
            0.0
        } else {
            (effective_kick * self.rules.sidechain_ducking).clamp(0.0, 0.65)
        };
        self.live_pre_drop_cut = pre_drop_cut;
    }

    fn update_transition(&mut self) {
        let Some(mut tr) = self.transition.take() else {
            self.update_smart_cruise_kick();
            return;
        };

        let elapsed = (self.total_beats - tr.start_beat).max(0.0);
        let p = (elapsed / tr.total_beats).clamp(0.0, 1.0) as f32;

        // Smooth DJ pitch-fader tempo glide from outgoing BPM toward incoming BPM.
        self.master_bpm = tr.start_bpm + (tr.target_bpm - tr.start_bpm) * smoothstep(p);
        let pad_hz = tr.from_root_hz + (tr.to_root_hz - tr.from_root_hz) * smoothstep(p);
        let pad_max = self.config.harmonic_drone_glue;
        self.live_pre_drop_cut = false;
        self.drum_bed
            .configure_groove(pad_hz, self.rules.techno_rumble_amount, false);
        self.live_sidechain_depth = if self.rules.smart_kick_engine {
            (self.drum_bed.level() * self.rules.sidechain_ducking * 0.75).clamp(0.0, 0.5)
        } else {
            0.0
        };
        self.live_sub_carve_pct = if self.rules.smart_kick_engine {
            (self.drum_bed.level() * self.rules.auto_sub_carve * 0.65).clamp(0.0, 0.75)
        } else {
            0.0
        };

        match tr.kind {
            TransitionKind::SeamlessThread => {
                self.update_seamless_transition(&mut tr, p, pad_hz, pad_max)
            }
            TransitionKind::WordplaySurprise => {
                self.update_wordplay_transition(&mut tr, p, pad_hz, pad_max);
            }
        }

        if p >= 1.0 {
            let master_bpm = self.master_bpm;
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_delay(0.0, 0.35, master_bpm);
            out_deck.stop();

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_filter(0.0);

            self.active_deck = tr.to_deck;
            if !self.rules.smart_kick_engine {
                self.drum_bed.set_level(0.0);
            }
            self.bridge_pad.set_target(pad_hz, 0.0);
            return;
        }

        self.transition = Some(tr);
    }

    /// Seamless KI/KI + FL 4-phase overlapping transition with continuous harmonic bridge pad.
    fn update_seamless_transition(
        &mut self,
        tr: &mut ActiveTransition,
        p: f32,
        pad_hz: f32,
        pad_max: f32,
    ) {
        let fl_beats = self.config.fl_loop_beats;
        let bed_max = self
            .config
            .techno_bed_intensity
            .max(if self.rules.smart_kick_engine {
                self.rules.live_kick_drive
            } else {
                0.0
            });
        let bed_floor = if self.rules.smart_kick_engine {
            self.rules.live_kick_drive * 0.65
        } else {
            0.0
        };
        let master_bpm = self.master_bpm;

        if p < 0.375 {
            // PHASE 1: TEASE IN BACKGROUND + HARMONIC THREAD SWELL
            tr.phase = TransitionPhase::TeaseInBackground;
            let t = p / 0.375;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains::unity());
            out_deck.set_filter(0.0);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.35 + 0.45 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.25 + 0.35 * t,
                mid: 0.18 + 0.44 * t,
                high: 0.35 + 0.45 * t,
            });
            in_deck.set_filter(0.58 - 0.38 * t);

            self.drum_bed.set_level(bed_floor.max(bed_max * 0.35 * t));
            self.bridge_pad
                .set_target(pad_hz, pad_max * (0.35 + 0.65 * t));
        } else if p < 0.625 {
            // PHASE 2: FL BEAT BREAK & KICK LOOP HOLD (carve outgoing lyrics, keep groove + pad alive!)
            tr.phase = TransitionPhase::FlKickLoopBreak;
            let t = (p - 0.375) / 0.25;

            if !tr.fl_loop_engaged {
                // Read the music and loop the clean instrumental tune/beat bar — NEVER chop vocals!
                let clean_anchor = if self.rules.loop_clean_instrumental_tune {
                    let deck = self.deck_ref(tr.from_deck);
                    let pos = deck.position_secs();
                    deck.track().and_then(|t| {
                        if t.analysis.is_clean_instrumental_bar(pos) {
                            None // current bar is already a clean instrumental groove!
                        } else {
                            Some(t.analysis.clean_loop_secs)
                        }
                    })
                } else {
                    None
                };
                self.deck_mut(tr.from_deck)
                    .engage_fl_tune_loop(clean_anchor, fl_beats, 0.25);
                tr.fl_loop_engaged = true;
            }

            let out_deck = self.deck_mut(tr.from_deck);
            // Keep outgoing volume steady at 100% through the tune loop — never awkwardly duck!
            out_deck.set_fader(1.0);
            out_deck.set_loop_kick_isolation(0.25 + 0.40 * t);
            out_deck.set_bands(BandGains {
                sub: 1.0,
                low_mid: 0.90 - 0.20 * t,
                mid: 0.78 - 0.38 * t, // clean instrumental tune stays musical underneath!
                high: 0.85 - 0.20 * t,
            });
            out_deck.set_delay(0.15 + 0.20 * t, 0.48, master_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.80 + 0.20 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.60 + 0.30 * t,
                mid: 0.62 + 0.33 * t,
                high: 0.80 + 0.20 * t,
            });
            in_deck.set_filter(0.20 * (1.0 - t));

            self.drum_bed.set_level(bed_max * (0.25 + 0.75 * t));
            self.bridge_pad.set_target(pad_hz, pad_max);
        } else if p < 0.75 {
            // PHASE 3: TENSION BUILD -> HALVED FL LOOP ROLL -> DROP-ALIGNED BASS SWAP
            tr.phase = TransitionPhase::BuildAndBassSwap;
            let t = (p - 0.625) / 0.125;

            if !tr.roll_halved && t >= 0.5 {
                self.deck_mut(tr.from_deck).halve_active_loop();
                tr.roll_halved = true;
            }

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_bands(BandGains {
                sub: 1.0 - 0.25 * t,
                low_mid: 0.60 - 0.25 * t,
                mid: 0.14,
                high: 0.55,
            });
            out_deck.set_filter(0.10 + 0.30 * t);
            out_deck.set_delay(0.35 + 0.25 * t, 0.58, master_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.90 + 0.10 * t,
                mid: 0.95 + 0.05 * t,
                high: 1.0,
            });
            in_deck.set_filter(0.0);

            self.drum_bed.set_level(bed_max);
            self.bridge_pad
                .set_target(pad_hz, pad_max * (1.0 - 0.25 * t));
        } else {
            // PHASE 4: DOWNBEAT BASS SWAP (INCOMING DROP LANDS HERE!) & GHOST ECHO RIDE-OUT
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.35, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.20 * (1.0 - t),
                mid: 0.22 * (1.0 - t),
                high: 0.55 * (1.0 - t),
            });
            out_deck.set_filter(0.45 + 0.45 * t);
            out_deck.set_delay(0.55 * (1.0 - t), 0.62 * (1.0 - t * 0.5), master_bpm);
            out_deck.set_fader((1.0 - t).powf(1.4));

            self.drum_bed
                .set_level(bed_floor + (bed_max - bed_floor) * (1.0 - t));
            self.bridge_pad
                .set_target(pad_hz, pad_max * 0.75 * (1.0 - t));
        }
    }

    /// Creative Wordplay / Vocal-Hook Surprise Pivot:
    /// Spotlights outgoing Hindi vocals into a rhythmic dub echo freeze, suspends the bass,
    /// then SLAMS directly into the surprise track's Drop on the downbeat!
    fn update_wordplay_transition(
        &mut self,
        tr: &mut ActiveTransition,
        p: f32,
        pad_hz: f32,
        pad_max: f32,
    ) {
        let bed_max = self.config.techno_bed_intensity;
        let master_bpm = self.master_bpm;

        if p < 0.50 {
            // PHASE 1-2: SPOTLIGHT OUTGOING LYRIC PHRASE INTO DUB ECHO + HPF ROLL-OFF
            tr.phase = TransitionPhase::WordplayVocalEcho;
            let t = p / 0.50;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains {
                sub: (1.0 - t * 1.4).max(0.0), // strip kick so the lyric word stands out!
                low_mid: 0.80 - 0.35 * t,
                mid: 1.0 + 0.22 * t, // spotlight the vocal hook!
                high: 0.90,
            });
            out_deck.set_filter(0.18 + 0.28 * t);
            out_deck.set_delay(0.35 + 0.45 * t, 0.68, master_bpm);

            // Surprise track whispers subtly in the shadows until the drop
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.18 + 0.35 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.20,
                mid: 0.25 + 0.25 * t,
                high: 0.45 + 0.35 * t,
            });
            in_deck.set_filter(0.68 - 0.25 * t);

            self.drum_bed.set_level(bed_max * 0.35 * (1.0 - 0.5 * t));
            self.bridge_pad.set_target(pad_hz, pad_max * 0.85);
        } else if p < 0.75 {
            // PHASE 3: VOCAL ECHO FREEZE SUSPENSION -> TENSION BEFORE SURPRISE DROP!
            tr.phase = TransitionPhase::BuildAndBassSwap;
            let t = (p - 0.50) / 0.25;

            let out_deck = self.deck_mut(tr.from_deck);
            // Pull outgoing dry fader down so ONLY the rhythmic echoed Hindi word rings out!
            out_deck.set_fader((1.0 - t * 1.6).max(0.0));
            out_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.25,
                mid: 1.15,
                high: 0.75,
            });
            out_deck.set_filter(0.50 + 0.25 * t);
            out_deck.set_delay(0.75 * (1.0 - t), 0.72, master_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.55 + 0.45 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.55 + 0.40 * t,
                mid: 0.65 + 0.35 * t,
                high: 0.85 + 0.15 * t,
            });
            in_deck.set_filter(0.42 * (1.0 - t));

            self.drum_bed.set_level(bed_max * (0.20 + 0.55 * t));
            self.bridge_pad.set_target(pad_hz, pad_max * 1.1);
        } else {
            // PHASE 4: HARD SURPRISE DROP IMPACT!
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_delay(0.0, 0.48 * (1.0 - t), master_bpm);

            self.drum_bed.set_level(bed_max * 0.4 * (1.0 - t));
            self.bridge_pad
                .set_target(pad_hz, pad_max * 0.5 * (1.0 - t));
        }
    }
}

fn clamp_bpm_to_window(bpm: f32, window: (f32, f32)) -> f32 {
    let mut b = bpm.clamp(60.0, 200.0);
    while b < window.0 * 0.72 {
        b *= 2.0;
    }
    while b > window.1 * 1.45 {
        b *= 0.5;
    }
    let target = b.clamp(window.0, window.1);
    target.clamp(b * 0.90, b * 1.10)
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn snapshot_deck(deck: &AudioDeck, rules: &DjRules) -> DeckSnapshot {
    match deck.track() {
        Some(t) => {
            let pos = deck.position_secs();
            DeckSnapshot {
                id: deck.id,
                title: Some(t.metadata.title.clone()),
                bpm: Some(t.analysis.bpm),
                key: Some(t.analysis.key),
                vocal_density: t.analysis.vocal_density,
                lyrics_heavy: t.analysis.vocal_density >= rules.vocal_density_threshold,
                in_chorus: t.analysis.is_in_chorus(pos),
                vocal_active: t.analysis.is_vocal_active(pos),
                position_secs: pos,
                duration_secs: t.buffer.duration_secs(),
                pick_in_secs: Some(t.analysis.pick_in_secs),
                drop_secs: Some(t.analysis.drop_secs),
                clean_loop_secs: Some(t.analysis.clean_loop_secs),
                mix_out_secs: Some(t.analysis.mix_out_secs),
                playing: deck.is_playing(),
                looping: deck.is_looping(),
                bands: deck.bands(),
                filter_knob: deck.filter_knob(),
            }
        }
        None => DeckSnapshot {
            id: deck.id,
            title: None,
            bpm: None,
            key: None,
            vocal_density: 0.0,
            lyrics_heavy: false,
            in_chorus: false,
            vocal_active: false,
            position_secs: 0.0,
            duration_secs: 0.0,
            pick_in_secs: None,
            drop_secs: None,
            clean_loop_secs: None,
            mix_out_secs: None,
            playing: false,
            looping: false,
            bands: BandGains::silent(),
            filter_knob: 0.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::analysis::analyze_buffer;
    use crate::io::synth_kiki_desi_track;

    #[test]
    fn executes_full_overlapping_transition_without_clipping() {
        let mut engine = AutoDjEngine::new(MixStyleConfig::kiki_desi_techno());
        engine.set_max_track_play_secs(Some(4.0));

        for (idx, (bpm, freq)) in [(132.0, 261.63), (138.0, 293.66)].into_iter().enumerate() {
            let buf = synth_kiki_desi_track(bpm, freq, 26.0, idx as u32 + 1);
            let analysis = analyze_buffer(&buf);
            let meta = analysis.into_metadata(
                format!("trk-{idx}"),
                format!("Desi Acid #{idx}"),
                "Synth",
                format!("synth://{idx}"),
                buf.duration_secs(),
            );
            engine.enqueue_track(LoadedTrack {
                metadata: meta,
                analysis,
                buffer: Arc::new(buf),
            });
        }

        let mut saw_fl_loop = false;
        let mut saw_rideout = false;
        let mut max_peak = 0.0_f32;
        let mut block = vec![[0.0_f32; 2]; 2048];

        for _ in 0..820 {
            engine.process_block(&mut block);
            for &[l, r] in &block {
                max_peak = max_peak.max(l.abs().max(r.abs()));
            }
            let snap = engine.snapshot();
            if snap.phase == TransitionPhase::FlKickLoopBreak {
                saw_fl_loop = true;
            }
            if snap.phase == TransitionPhase::GhostRideOut {
                saw_rideout = true;
            }
        }

        assert!(saw_fl_loop, "should enter FL kick loop break phase");
        assert!(saw_rideout, "should complete bass swap into ghost ride-out");
        assert!(
            max_peak <= 0.96,
            "master limiter must prevent clipping, peak={max_peak}"
        );
        assert_eq!(engine.tracks_played(), 2);
    }

    #[test]
    fn executes_wordplay_surprise_vocal_echo_pivot() {
        let mut engine = AutoDjEngine::new(MixStyleConfig::kiki_desi_techno());
        engine.set_max_track_play_secs(Some(2.0));

        let buf1 = synth_kiki_desi_track(132.0, 220.0, 22.0, 1);
        let a1 = analyze_buffer(&buf1);
        let m1 = a1.into_metadata("t1", "Aaj Ki Raat", "DJ", "synth://1", buf1.duration_secs());
        engine.enqueue_track(LoadedTrack {
            metadata: m1,
            analysis: a1,
            buffer: Arc::new(buf1),
        });

        let buf2 = synth_kiki_desi_track(136.0, 293.66, 22.0, 2);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata(
            "t2",
            "Raat Baaki Acid",
            "DJ",
            "synth://2",
            buf2.duration_secs(),
        );
        engine.enqueue_planned(
            LoadedTrack {
                metadata: m2,
                analysis: a2,
                buffer: Arc::new(buf2),
            },
            TransitionKind::WordplaySurprise,
            "Wordplay hook 'raat'".to_string(),
        );

        let mut saw_vocal_echo = false;
        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..450 {
            engine.process_block(&mut block);
            if engine.snapshot().phase == TransitionPhase::WordplayVocalEcho {
                saw_vocal_echo = true;
            }
        }
        assert!(saw_vocal_echo, "should enter WordplayVocalEcho phase");
        assert_eq!(engine.tracks_played(), 2);
    }

    #[test]
    fn holds_full_volume_until_active_chorus_finishes() {
        let rules = DjRules {
            let_chorus_complete: true,
            chorus_hold_max_secs: 24.0,
            skip_slow_intros: false,
            ..Default::default()
        };

        let mut engine = AutoDjEngine::with_rules(MixStyleConfig::kiki_desi_techno(), rules);
        engine.set_max_track_play_secs(Some(2.0));

        // Track 1: 45s long; bars 0..4 are actively inside a Chorus, bars 4.. are instrumental!
        let buf1 = synth_kiki_desi_track(128.0, 220.0, 45.0, 1);
        let mut a1 = analyze_buffer(&buf1);
        a1.first_beat_secs = 0.0;
        a1.pick_in_secs = 0.0;
        a1.bar_is_chorus = vec![false; 30];
        a1.bar_vocal_level = vec![0.2; 30];
        for b in 0..4 {
            a1.bar_is_chorus[b] = true;
            a1.bar_vocal_level[b] = 0.85;
        }
        let m1 = a1.into_metadata(
            "t1",
            "Chorus Hold Test",
            "DJ",
            "synth://1",
            buf1.duration_secs(),
        );
        engine.enqueue_track(LoadedTrack {
            metadata: m1,
            analysis: a1,
            buffer: Arc::new(buf1),
        });

        let buf2 = synth_kiki_desi_track(128.0, 261.63, 45.0, 2);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata("t2", "Next Groove", "DJ", "synth://2", buf2.duration_secs());
        engine.enqueue_track(LoadedTrack {
            metadata: m2,
            analysis: a2,
            buffer: Arc::new(buf2),
        });

        // Render 4 seconds (~2.1 bars at 128 BPM — still inside chorus bars 0..4!)
        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..86 {
            engine.process_block(&mut block);
        }
        let mid_chorus = engine.snapshot();
        assert_eq!(
            mid_chorus.phase,
            TransitionPhase::Cruising,
            "must NOT start switching while chorus is active!"
        );
        assert!(mid_chorus.deck_a.in_chorus);
        assert!(mid_chorus.transition_reason.contains("Chorus"));

        // Render another 7 seconds (past bar 4 -> chorus finished -> seamless switch begins cleanly!)
        for _ in 0..160 {
            engine.process_block(&mut block);
        }
        let post_chorus = engine.snapshot();
        assert_ne!(
            post_chorus.phase,
            TransitionPhase::Cruising,
            "should smoothly start mixing right after the chorus completes!"
        );
    }

    #[test]
    fn smart_kick_engine_injects_kicks_and_carves_sub_while_cruising() {
        let rules = DjRules {
            smart_kick_engine: true,
            live_kick_drive: 0.75,
            auto_sub_carve: 0.70,
            sidechain_ducking: 0.35,
            skip_slow_intros: false,
            ..Default::default()
        };
        let mut engine = AutoDjEngine::with_rules(MixStyleConfig::kiki_desi_techno(), rules);
        let buf = synth_kiki_desi_track(128.0, 220.0, 20.0, 1);
        let mut analysis = analyze_buffer(&buf);
        analysis.bar_kick_level = vec![0.25; 20];
        analysis.kick_dominance = 0.25;
        let meta = analysis.into_metadata(
            "orig-1",
            "Original Hindi Acoustic",
            "Artist",
            "synth://orig",
            buf.duration_secs(),
        );
        engine.enqueue_track(LoadedTrack {
            metadata: meta,
            analysis,
            buffer: Arc::new(buf),
        });

        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..20 {
            engine.process_block(&mut block);
        }

        let snap = engine.snapshot();
        assert!(snap.smart_kick_enabled);
        assert!(
            snap.techno_bed_level > 0.55,
            "smart kick should be actively pumping during cruise, got {}",
            snap.techno_bed_level
        );
        assert!(
            snap.sub_carve_pct > 0.35,
            "should carve sub pocket on original track, got {}",
            snap.sub_carve_pct
        );
        assert!(snap.sidechain_pct > 0.15);
    }
}
