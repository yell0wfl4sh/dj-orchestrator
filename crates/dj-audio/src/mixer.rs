use std::collections::VecDeque;
use std::fmt;

use dj_core::deck::DeckId;
use dj_core::rules::DjRules;
use dj_core::track::CamelotKey;

use crate::analysis::camelot_root_hz;
use crate::deck_player::{AudioDeck, DeckPlaybackParams, LoadedTrack};
use crate::dsp::{BandGains, Biquad, MasterGlueBus, MasterLimiter};
use crate::slicer::{HarmonicBridgePad, TechnoDrumBed};
use crate::stems::{ArrangementSection, StemGains, StemWaveforms};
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
    /// Seamless continuous flow: chooses Harmonic Blend OR Clean Drum-Bridge Drop based on Camelot key compatibility.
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

/// Intelligent stem-aware mixing strategy auto-selected from Camelot key & BPM analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionStrategy {
    /// Keys are harmonically compatible (>= 0.65): overlap melodies & pad smoothly into Drop Swap.
    HarmonicBlend,
    /// Keys clash (< 0.65): strip outgoing melody FIRST -> pure vocal-free Drum Bridge + tempo glide -> riser -> massive Bar 13 Drop Slam!
    DrumBridgeDrop,
    /// Studio acapella vocal spotlight into rhythmic dub echo suspension -> Surprise Drop!
    AcapellaWordplay,
}

impl fmt::Display for TransitionStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HarmonicBlend => f.write_str("HARMONIC MELODY BLEND"),
            Self::DrumBridgeDrop => f.write_str("DRUM-BRIDGE DROP"),
            Self::AcapellaWordplay => f.write_str("ACAPELLA WORDPLAY"),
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
    strategy: TransitionStrategy,
    key_compatibility: f32,
    reason: String,
    start_beat: f64,
    total_beats: f64,
    bridge_beats: f64,
    start_bpm: f32,
    target_bpm: f32,
    incoming_start_p: f32,
    /// When `true`, outgoing vocals exited cleanly on an instrumental breath at transition start,
    /// so Phase 1 latches `out_deck.vocals = 0.0` (NEVER letting a fresh verse start & get sliced!).
    out_vocals_muted_cleanly: bool,
    from_root_hz: f32,
    to_root_hz: f32,
    incoming_started: bool,
    fl_loop_engaged: bool,
    roll_halved: bool,
    bass_swapped: bool,
    drop_impact_fired: bool,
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
    pub has_stems: bool,
    pub playback_rate: f64,
    pub stem_gains: StemGains,
    pub stem_mutes: [bool; 4],
    pub sections: Vec<ArrangementSection>,
    pub stem_waveforms: Option<StemWaveforms>,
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
    pub transition_strategy: TransitionStrategy,
    pub key_compatibility: f32,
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
    last_strategy: TransitionStrategy,
    last_key_compat: f32,
    master_bpm: f32,
    total_beats: f64,
    prev_grid_beat: u8,
    cruising_drop_fired: bool,
    drum_bed: TechnoDrumBed,
    bridge_pad: HarmonicBridgePad,
    glue_bus: MasterGlueBus,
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
    /// Replaced tracks parked here so the main thread frees their ~200 MB stem PCM OFF the audio thread!
    retired_tracks: Vec<LoadedTrack>,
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
            last_strategy: TransitionStrategy::HarmonicBlend,
            last_key_compat: 1.0,
            master_bpm: 132.0,
            total_beats: 0.0,
            prev_grid_beat: 3,
            cruising_drop_fired: false,
            drum_bed: TechnoDrumBed::new(sr),
            bridge_pad: HarmonicBridgePad::new(sr),
            glue_bus: MasterGlueBus::new(sr),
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
            retired_tracks: Vec::new(),
        }
    }

    /// Returns any replaced tracks so the caller can drop their stem buffers off the audio thread.
    pub fn drain_retired_tracks(&mut self) -> Vec<LoadedTrack> {
        std::mem::take(&mut self.retired_tracks)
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

    /// Toggles interactive FL-Studio stem mute (`0=drums, 1=bass, 2=vocals, 3=other`) on a deck.
    pub fn toggle_deck_stem_mute(&mut self, deck: DeckId, stem_idx: usize) -> bool {
        self.deck_mut(deck).toggle_stem_mute(stem_idx)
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
            // Skip slow intros on the opener if configured, snapped cleanly to a bar downbeat!
            let raw_start = if self.rules.skip_slow_intros {
                track.intro_secs()
            } else {
                track.analysis.first_beat_secs
            };
            let start = track.beat_grid.snap_to_bar(raw_start);
            self.master_bpm = clamp_bpm_to_window(
                track.analysis.bpm,
                self.config.bpm_window,
                self.rules.max_vocal_pitch_shift_pct,
            );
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
            if let Some(prev) = self.deck_a.load(track, start) {
                self.retired_tracks.push(prev);
            }
            self.deck_a.snap_fader(1.0);
            self.deck_a.set_bands(BandGains::unity());
            self.deck_a.play();
            self.active_deck = DeckId::A;
            self.tracks_played = 1;
            self.cruising_drop_fired = false;
            self.prev_grid_beat = 3;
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
        let (phase, progress, kind, strategy, key_compat, reason) = match &self.transition {
            Some(tr) => {
                let p = ((self.total_beats - tr.start_beat) / tr.total_beats).clamp(0.0, 1.0);
                (
                    tr.phase,
                    p as f32,
                    tr.kind,
                    tr.strategy,
                    tr.key_compatibility,
                    tr.reason.clone(),
                )
            }
            None => (
                TransitionPhase::Cruising,
                0.0,
                self.last_kind,
                self.last_strategy,
                self.last_key_compat,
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
            transition_strategy: strategy,
            key_compatibility: key_compat,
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
        self.total_beats += beats_per_sample;
        let fallback_phase = self.total_beats.fract();
        let fallback_beat = ((self.total_beats.floor() as u64) % 4) as u8;

        // Advance seamless bridge clock during transitions.
        if let Some(tr) = &mut self.transition {
            tr.bridge_beats += beats_per_sample;
        }

        // Authoritative sample-locked groove clock (ZERO phase jumps AND ZERO wide-BPM desync!):
        // - Cruising: active track's transient-snapped BeatGrid.
        // - Transition after incoming starts (at rate ≈ 1.00): incoming track's BeatGrid.
        // - DrumBridge Phase 1 (before loop): outgoing track's BeatGrid (keeping bridge_beats phase-synced!).
        // - DrumBridge Phase 2 (Bars 5-6 BPM glide): continuous phase-matched bridge_beats clock!
        let (drum_phase, drum_beat_in_bar) = match &mut self.transition {
            None => self
                .deck_ref(self.active_deck)
                .grid_beat_position()
                .unwrap_or((fallback_phase, fallback_beat)),
            Some(tr) => {
                if tr.incoming_started {
                    let to_id = tr.to_deck;
                    match to_id {
                        DeckId::A | DeckId::C => self.deck_a.grid_beat_position(),
                        DeckId::B | DeckId::D => self.deck_b.grid_beat_position(),
                    }
                    .unwrap_or((fallback_phase, fallback_beat))
                } else if !tr.fl_loop_engaged {
                    let from_pos = match tr.from_deck {
                        DeckId::A | DeckId::C => self.deck_a.grid_beat_position(),
                        DeckId::B | DeckId::D => self.deck_b.grid_beat_position(),
                    };
                    if let Some((ph, bib)) = from_pos {
                        // Keep bridge_beats continuously phase-locked to outgoing so Bar 5 handoff is 0.000 ms seamless!
                        tr.bridge_beats = f64::from(bib) + ph;
                        (ph, bib)
                    } else {
                        (
                            tr.bridge_beats.fract(),
                            ((tr.bridge_beats.floor() as u64) % 4) as u8,
                        )
                    }
                } else {
                    (
                        tr.bridge_beats.fract(),
                        ((tr.bridge_beats.floor() as u64) % 4) as u8,
                    )
                }
            }
        };

        // Trigger new overlapping transition cleanly ON THE ACTIVE TRACK'S REAL BAR DOWNBEAT (Beat 1)!
        let hit_real_downbeat = drum_beat_in_bar == 0 && self.prev_grid_beat != 0;
        self.prev_grid_beat = drum_beat_in_bar;
        if self.transition.is_none() && hit_real_downbeat {
            self.maybe_start_transition(drum_phase, drum_beat_in_bar);
        }

        // Update Seamless / DrumBridge / Wordplay choreography OR full-time Smart Live Kick Remix engine.
        self.update_transition(drum_phase, drum_beat_in_bar);

        // Mix Deck A + Deck B with independent locked deck BPMs (ZERO vocal pitch-glide!)
        // + Pure Studio Vocal Bus (zero vocal sidechain, vocal filter bypass)
        // + Punchy 909/Rumble Techno Rack + Subtle Warm Sine Pad -> Transparent Glue -> Limiter.
        let sc = if self.live_pre_drop_cut {
            0.0
        } else {
            self.live_sidechain_depth
        };

        // Lock each deck's BPM independently during DrumBridgeDrop & Wordplay so neither outgoing
        // nor incoming vocals EVER experience a pitch-bend while master_bpm glides on the bridge!
        let (deck_a_bpm, deck_b_bpm) = match &self.transition {
            Some(tr)
                if matches!(
                    tr.strategy,
                    TransitionStrategy::DrumBridgeDrop | TransitionStrategy::AcapellaWordplay
                ) =>
            {
                match tr.from_deck {
                    DeckId::A | DeckId::C => (tr.start_bpm, tr.target_bpm),
                    DeckId::B | DeckId::D => (tr.target_bpm, tr.start_bpm),
                }
            }
            _ => (self.master_bpm, self.master_bpm),
        };

        let base_params = DeckPlaybackParams {
            deck_bpm: self.master_bpm,
            sidechain_depth: sc,
            drum_phase,
            max_vocal_pitch_shift_pct: self.rules.max_vocal_pitch_shift_pct,
            vocal_sidechain_amount: self.rules.vocal_sidechain_amount,
            vocal_filter_bypass: self.rules.vocal_filter_bypass,
            vocal_glide_lock: self.rules.vocal_glide_lock,
            vocal_air_hz: self.rules.vocal_air_hz,
        };
        let a = self.deck_a.next_frame_with_params(DeckPlaybackParams {
            deck_bpm: deck_a_bpm,
            ..base_params
        });
        let b = self.deck_b.next_frame_with_params(DeckPlaybackParams {
            deck_bpm: deck_b_bpm,
            ..base_params
        });

        let bed = self
            .drum_bed
            .next_frame(drum_phase, drum_beat_in_bar, self.master_bpm);
        let pad = self.bridge_pad.next_frame(drum_phase);

        let sum = [a[0] + b[0] + bed[0] + pad[0], a[1] + b[1] + bed[1] + pad[1]];
        let glued = self.glue_bus.process(sum);
        let out = self.limiter.process(glued);
        self.meters.push(out);
        out
    }

    fn maybe_start_transition(&mut self, beat_phase: f64, beat_in_bar: u8) {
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
        let current_vocal_bar = current_track.analysis.vocal_level_at(pos);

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

        let out_vocals_muted_cleanly =
            current_vocal_bar < 0.25 && kind != TransitionKind::WordplaySurprise;

        let target_bpm = clamp_bpm_to_window(
            next_track.analysis.bpm,
            self.config.bpm_window,
            self.rules.max_vocal_pitch_shift_pct,
        );
        let from_root_hz = camelot_root_hz(current_key);
        let to_root_hz = camelot_root_hz(next_track.analysis.key);
        let key_compat = current_key.compatibility_with(next_track.analysis.key);
        let bpm_gap_pct = (target_bpm - self.master_bpm).abs() / self.master_bpm.max(60.0);
        let max_blend_pct = (self.rules.max_vocal_pitch_shift_pct / 100.0).clamp(0.0, 0.03);
        let needs_bpm_glide = bpm_gap_pct > 0.015;

        // Intelligent Vocal-Safe Strategy Decision:
        // - Compatible keys (>= 0.65) & tempo within vocal-safe cap (<= max_vocal_pitch_shift_pct) -> HARMONIC MELODY BLEND
        // - Clashing keys (< 0.65) or wider BPM shift -> DRUM-BRIDGE DROP (glides BPM ONLY on vocal-free bridge!)
        let strategy = match kind {
            TransitionKind::WordplaySurprise => TransitionStrategy::AcapellaWordplay,
            TransitionKind::SeamlessThread => {
                if key_compat >= 0.65 && bpm_gap_pct <= max_blend_pct {
                    TransitionStrategy::HarmonicBlend
                } else {
                    TransitionStrategy::DrumBridgeDrop
                }
            }
        };

        // Tight, musical club transition sizing:
        // - Tempo-glide DrumBridgeDrop: 12 bars total (3 bars out + 2 bars tight BPM climb + 4 bars incoming pre-drop groove + 3 bars post-drop!).
        //   4-bar pre-drop groove skips sparse 20s intros cleanly and slams the Chorus straight on Drop!
        // - Key-clash close-tempo DrumBridgeDrop: 16 bars total (4 bars out + 2 bars palate-cleanser + 6 bars incoming groove + 4 bars post-drop!).
        // - HarmonicBlend: configured `transition_bars` (default 16).
        let bars = match strategy {
            TransitionStrategy::DrumBridgeDrop if needs_bpm_glide => {
                self.config.transition_bars.clamp(12, 12)
            }
            TransitionStrategy::AcapellaWordplay => self.rules.wordplay_pivot_bars.clamp(4, 16),
            _ => self.config.transition_bars.max(8),
        };
        let total_beats = f64::from(bars * 4);

        let incoming_start_p = match strategy {
            TransitionStrategy::DrumBridgeDrop => {
                if needs_bpm_glide {
                    // 12-bar transition: Bar 6 (p = 5/12 = 0.4167) -> exactly 4 bars (16 beats) to Bar 10 Drop Slam!
                    5.0 / 12.0
                } else {
                    // 16-bar key-clash close-tempo: Bar 7 (p = 0.375) -> 2 bars clean key palate-cleanser, 6 bars incoming groove!
                    0.375
                }
            }
            TransitionStrategy::HarmonicBlend | TransitionStrategy::AcapellaWordplay => 0.0,
        };
        let beats_to_swap = total_beats * f64::from(0.75 - incoming_start_p);
        let next_entry = if self.rules.align_incoming_drop_to_bass_swap {
            next_track.drop_aligned_entry_secs(beats_to_swap, self.rules.skip_slow_intros)
        } else if self.rules.skip_slow_intros {
            next_track.intro_secs()
        } else {
            next_track.analysis.first_beat_secs
        };

        let trigger_note = if manual_kind.is_some() {
            "Manual trigger".to_string()
        } else if hit_budget && lyrics_heavy {
            format!(
                "Lyrics-heavy ({:.0}%) -> clean post-chorus exit @ {:.0}s",
                current_vocal * 100.0,
                played_secs
            )
        } else if hit_budget {
            format!("Club pacing ({:.0}s)", budget_secs)
        } else {
            "Phrase MixOut cue".to_string()
        };
        let key_note = format!(
            "{} -> {} ({:.0}% match, {:.1}->{:.1} BPM -> {})",
            current_key,
            next_track.analysis.key,
            key_compat * 100.0,
            self.master_bpm,
            target_bpm,
            strategy
        );
        let reason = format!(
            "{trigger_note} · {key_note} · Phrase-synced @ {:.0}s",
            next_entry
        );

        // Lock outgoing dub delay tap time to start_bpm so BPM glides NEVER cause Doppler/zipper noise!
        let lock_bpm = self.master_bpm;
        self.deck_mut(from_deck).lock_delay_bpm(lock_bpm);

        let start_immediately = incoming_start_p <= 0.001;
        let prev_track = {
            let incoming = self.deck_mut(to_deck);
            let prev = incoming.load(next_track, next_entry);
            incoming.align_to_beat_and_bar(beat_phase, beat_in_bar);
            incoming.snap_fader(0.0);
            incoming.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.35,
                mid: 0.30,
                high: 0.45,
            });
            incoming.set_stem_gains(StemGains::silent());
            incoming.set_filter(0.32);
            if start_immediately {
                incoming.play();
            }
            prev
        };
        if let Some(prev) = prev_track {
            self.retired_tracks.push(prev);
        }

        self.tracks_played += 1;
        self.last_kind = kind;
        self.last_strategy = strategy;
        self.last_key_compat = key_compat;
        self.last_reason = reason.clone();

        self.transition = Some(ActiveTransition {
            from_deck,
            to_deck,
            kind,
            strategy,
            key_compatibility: key_compat,
            reason,
            start_beat: self.total_beats,
            total_beats,
            bridge_beats: f64::from(beat_in_bar) + beat_phase,
            start_bpm: self.master_bpm,
            target_bpm,
            incoming_start_p,
            out_vocals_muted_cleanly,
            from_root_hz,
            to_root_hz,
            incoming_started: start_immediately,
            fl_loop_engaged: false,
            roll_halved: false,
            bass_swapped: false,
            drop_impact_fired: false,
            phase: TransitionPhase::TeaseInBackground,
        });
    }

    fn update_smart_cruise_kick(&mut self) {
        self.bridge_pad.set_target(110.0, 0.0);
        self.drum_bed.set_transition_fx(0.0, 0.0, false);

        if !self.rules.smart_kick_engine || self.rules.live_kick_drive <= 0.01 {
            self.drum_bed.set_level(0.0);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            let deck = self.deck_mut(self.active_deck);
            deck.set_bands(BandGains::unity());
            deck.set_stem_gains(StemGains::unity());
            return;
        }

        let active_id = self.active_deck;
        let info = {
            let deck = self.deck_ref(active_id);
            let pos = deck.position_secs();
            deck.track().map(|t| {
                let native_kick = t.analysis.native_kick_at(pos);
                let in_beatless_intro = pos + 0.12 < t.analysis.drop_secs && native_kick < 0.32;
                let near_drop_entry =
                    pos >= t.analysis.drop_secs - 0.05 && pos <= t.analysis.drop_secs + 0.35;
                (
                    native_kick,
                    t.analysis.kick_dominance,
                    t.analysis.bpm,
                    t.beat_grid.tempo_jitter_ms(),
                    camelot_root_hz(t.analysis.key),
                    self.rules.pre_drop_kick_cut && t.analysis.is_pre_drop_tension_bar(pos),
                    in_beatless_intro,
                    near_drop_entry,
                )
            })
        };

        let Some((
            native_kick,
            kick_dom,
            track_bpm,
            tempo_jitter_ms,
            root_hz,
            pre_drop_cut,
            in_beatless_intro,
            near_drop_entry,
        )) = info
        else {
            self.drum_bed.set_level(0.0);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            return;
        };

        // Respect rubato / beatless acoustic intros (e.g. Dum Maro Dum's iconic sitar/guitar intro!):
        // Keep the 909 OUT until the actual groove / Drop locks in, then SLAM it cleanly on Beat 1!
        if in_beatless_intro {
            self.drum_bed.set_level(0.0);
            self.drum_bed.configure_groove(root_hz, 0.0, true);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            let deck = self.deck_mut(active_id);
            deck.set_bands(BandGains::unity());
            deck.set_stem_gains(StemGains::unity());
            return;
        }

        if near_drop_entry && !self.cruising_drop_fired {
            self.cruising_drop_fired = true;
            self.drum_bed.set_transition_fx(0.0, 0.0, true);
        }

        let played_bars =
            ((self.total_beats - self.current_track_started_beat) / 4.0).max(0.0) as f32;
        let in_chorus_now = {
            let deck = self.deck_ref(active_id);
            let pos = deck.position_secs();
            deck.track().is_some_and(|t| t.analysis.is_in_chorus(pos))
        };
        let base_lift = ((played_bars - 10.0) / 8.0).clamp(0.0, 0.65);
        let energy_lift = if in_chorus_now {
            base_lift.max(0.45)
        } else {
            base_lift
        };

        // Live-human-drummer & vintage acoustic groove awareness:
        // On high-swing live acoustic recordings (e.g. 1971 Dum Maro Dum: jitter=26.9ms, kick_dom=0.25),
        // let our 0 ms transient-locked 909 provide warm sub-kick + subtle rumble ONLY, muting
        // synthetic offbeat hats/claps/shakers (`perc_blend = 0.0`) so the real 1970s drumkit
        // swings completely naturally on top!
        let live_human_groove = tempo_jitter_ms > 22.0;
        let slow_groove = track_bpm < 105.0;
        let groove_fit = if live_human_groove {
            0.72
        } else if slow_groove {
            0.80
        } else {
            1.0
        };
        let adaptive_scale = if native_kick < 0.55 {
            1.0
        } else if native_kick < 0.78 {
            0.94
        } else {
            (1.0 - 0.14 * kick_dom).clamp(0.84, 0.94)
        } * groove_fit;

        let perc_blend = if live_human_groove {
            0.0
        } else if slow_groove {
            0.22 + 0.12 * energy_lift
        } else if kick_dom >= 0.50 || native_kick >= 0.62 {
            0.40 + 0.16 * energy_lift
        } else {
            0.52 + 0.14 * energy_lift
        };

        let effective_kick = (self.rules.live_kick_drive * adaptive_scale).clamp(0.0, 1.0);
        let effective_rumble = (self.rules.techno_rumble_amount
            * if live_human_groove {
                0.62
            } else if slow_groove {
                0.76
            } else {
                1.0
            }
            + if live_human_groove {
                0.0
            } else {
                0.06 * energy_lift
            })
        .clamp(0.0, 0.80);
        self.drum_bed.set_perc_blend(perc_blend);
        self.drum_bed
            .set_ride_lift(if pre_drop_cut || live_human_groove || slow_groove {
                0.0
            } else {
                energy_lift * 0.70
            });
        self.drum_bed
            .configure_groove(root_hz, effective_rumble, pre_drop_cut);
        self.drum_bed.set_level(effective_kick);

        let carve = if pre_drop_cut {
            0.15
        } else {
            (effective_kick * self.rules.auto_sub_carve).clamp(0.0, 0.90)
        };
        let deck = self.deck_mut(active_id);
        if deck.has_stems() {
            // TRUE FL-STUDIO 4-STEM LIVE REMIX:
            // - 24 dB/oct 185 Hz HPF on `drums` preserves snappy 200-350 Hz snare/dhol/tabla body!
            // - On vintage live-band grooves (`live_human_groove`), keep original drums prominent (`0.92`)
            //   so R.D. Burman's real snare/hats/congas shine over our tight 0 ms 909 sub-kick!
            let drums_top_gain = if pre_drop_cut {
                if live_human_groove {
                    0.85
                } else {
                    0.45
                }
            } else if live_human_groove {
                0.92
            } else if slow_groove {
                0.80
            } else if kick_dom >= 0.50 {
                0.66
            } else {
                0.72
            };
            deck.set_bands(BandGains::unity());
            deck.set_stem_gains(StemGains {
                drums: drums_top_gain,
                bass: if pre_drop_cut { 0.35 } else { 0.90 },
                vocals: 0.96,
                other: 1.00,
                drums_kick_cut: !pre_drop_cut && effective_kick > 0.18,
                bass_sub_cut: !pre_drop_cut && effective_kick > 0.18,
            });
        } else {
            let orig_sub = (1.0 - carve).clamp(0.14, 1.0);
            deck.set_bands(BandGains {
                sub: orig_sub,
                low_mid: 1.0,
                mid: 1.0,
                high: 1.0,
            });
        }

        self.live_sub_carve_pct = carve;
        self.live_sidechain_depth = if pre_drop_cut {
            0.0
        } else {
            (effective_kick * self.rules.sidechain_ducking).clamp(0.0, 0.55)
        };
        self.live_pre_drop_cut = pre_drop_cut;
    }

    fn update_transition(&mut self, drum_phase: f64, drum_beat_in_bar: u8) {
        let Some(mut tr) = self.transition.take() else {
            self.update_smart_cruise_kick();
            return;
        };

        let elapsed = (self.total_beats - tr.start_beat).max(0.0);
        let p = (elapsed / tr.total_beats).clamp(0.0, 1.0) as f32;

        // VOCAL-SAFE TEMPO GLIDE:
        // - DrumBridgeDrop: glide master_bpm STRICTLY during vocal-free window p=0.25..0.375
        //   (Bars 5-6) AFTER outgoing vocals are 0.0 and BEFORE incoming starts!
        //   (Close-tempo DrumBridgeDrop glides smoothly p=0.25..0.30 on percussion only, <=1.5%.)
        // - HarmonicBlend: glide master_bpm STRICTLY during vocal-free Phase 2 (p=0.25..0.48),
        //   NEVER while outgoing (p<0.25) or incoming (p>=0.50) vocals are audible!
        // - AcapellaWordplay: hold start_bpm until Bar 13 Drop Slam (p>=0.75) so spotlighted
        //   acapella vocals NEVER pitch-slide!
        let bpm_t = match tr.strategy {
            TransitionStrategy::DrumBridgeDrop => {
                let glide_span = (tr.incoming_start_p - 0.25).max(0.06);
                smoothstep(((p - 0.25) / glide_span).clamp(0.0, 1.0))
            }
            TransitionStrategy::HarmonicBlend => smoothstep(((p - 0.25) / 0.23).clamp(0.0, 1.0)),
            TransitionStrategy::AcapellaWordplay => {
                if p >= 0.75 {
                    1.0
                } else {
                    0.0
                }
            }
        };
        self.master_bpm = tr.start_bpm + (tr.target_bpm - tr.start_bpm) * bpm_t;

        // Launch Track 2 cleanly at `tr.incoming_start_p` (Bar 5 on close tempo, Bar 7 after BPM glide!)
        if !tr.incoming_started && p >= tr.incoming_start_p {
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.align_to_beat_and_bar(drum_phase, drum_beat_in_bar);
            in_deck.play();
            tr.incoming_started = true;
        }

        let pad_hz = tr.from_root_hz + (tr.to_root_hz - tr.from_root_hz) * smoothstep(p);
        let pad_max = self.config.harmonic_drone_glue;
        self.live_pre_drop_cut = false;
        self.drum_bed
            .configure_groove(pad_hz, self.rules.techno_rumble_amount, false);
        self.drum_bed.set_transition_fx(0.0, 0.0, false);
        self.live_sidechain_depth = if self.rules.smart_kick_engine {
            (self.drum_bed.level() * self.rules.sidechain_ducking * 0.85).clamp(0.0, 0.45)
        } else {
            0.0
        };
        self.live_sub_carve_pct = if self.rules.smart_kick_engine {
            (self.drum_bed.level() * self.rules.auto_sub_carve * 0.85).clamp(0.0, 0.88)
        } else {
            0.0
        };

        match tr.strategy {
            TransitionStrategy::DrumBridgeDrop => {
                self.update_drum_bridge_transition(&mut tr, p, pad_hz, pad_max);
            }
            TransitionStrategy::HarmonicBlend => {
                self.update_seamless_transition(&mut tr, p, pad_hz, pad_max);
            }
            TransitionStrategy::AcapellaWordplay => {
                self.update_wordplay_transition(&mut tr, p, pad_hz, pad_max);
            }
        }

        if p >= 1.0 {
            let master_bpm = self.master_bpm;
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.unlock_delay_bpm();
            out_deck.set_delay(0.0, 0.35, master_bpm);
            out_deck.stop();

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_filter(0.0);
            in_deck.unlock_delay_bpm();

            self.active_deck = tr.to_deck;
            self.cruising_drop_fired = true;
            if !self.rules.smart_kick_engine {
                self.drum_bed.set_level(0.0);
            }
            self.bridge_pad.set_target(pad_hz, 0.0);
            return;
        }

        self.transition = Some(tr);
    }

    /// Tight, Vocal-Pure, Key-Clash-Safe DRUM-BRIDGE DROP Transition (ZERO vocal pitch-bend, ZERO 12s dead air!):
    /// - Phase 1 (Bars 1-4): Outgoing finishes singing naturally with ZERO vocal filter & BPM-locked warm echo.
    /// - Phase 2 (Bars 5-8):
    ///   - Close tempo (<= 1.5%): Incoming instrumental hook enters right at Bar 5 (0s dead air!) as outgoing dissolves.
    ///   - Tempo climb/drop (> 1.5%): Tight 2-bar vocal-free BPM glide (Bars 5-6), then Incoming enters FULL at Bar 7!
    /// - Phase 3 (Bars 9-12): Full open unfiltered Incoming groove & natural vocal phrase -> crisp 2-beat breath at end of Bar 12!
    /// - Phase 4 (Bars 13-16): Clean Bar 13 Beat 1 Drop Slam + Peak-Time 909/Rumble!
    fn update_drum_bridge_transition(
        &mut self,
        tr: &mut ActiveTransition,
        p: f32,
        _pad_hz: f32,
        pad_max: f32,
    ) {
        let bed_max = self
            .config
            .techno_bed_intensity
            .max(if self.rules.smart_kick_engine {
                self.rules.live_kick_drive
            } else {
                0.58
            })
            .clamp(0.55, 0.82);
        let bed_floor = if self.rules.smart_kick_engine {
            self.rules.live_kick_drive * 0.90
        } else {
            0.0
        };
        let smart_on = self.rules.smart_kick_engine && self.rules.live_kick_drive > 0.15;
        // Strictly lock outgoing delay to tr.start_bpm (ZERO Doppler/zipper modulation!)
        let out_bpm = tr.start_bpm;
        let in_bpm = tr.target_bpm;
        let bridge_rumble = (self.rules.techno_rumble_amount + 0.10).clamp(0.32, 0.68);
        // Strictly honor rules.md `harmonic_drone_glue` (no forced 0.32 override!)
        let target_pad_hz = tr.to_root_hz;
        let bridge_pad_max = pad_max.clamp(0.0, 0.25);

        // Inspect incoming track's groove characteristics (live 1970s band vs modern quantized track)
        let (in_kick_dom, in_live_groove, in_slow_groove, in_pre_drop_bar) = self
            .deck_ref(tr.to_deck)
            .track()
            .map(|tk| {
                let pos = self.deck_ref(tr.to_deck).position_secs();
                (
                    tk.analysis.kick_dominance,
                    tk.beat_grid.tempo_jitter_ms() > 22.0,
                    tk.analysis.bpm < 105.0,
                    self.rules.pre_drop_kick_cut && tk.analysis.is_pre_drop_tension_bar(pos),
                )
            })
            .unwrap_or((0.5, false, false, false));

        if p < 0.25 {
            // PHASE 1: CLEAN OUTGOING FADE + WARM BPM-LOCKED ECHO TAIL (NO VOCAL FILTER, NO NEW VERSE CUT!)
            tr.phase = TransitionPhase::TeaseInBackground;
            let t = p / 0.25;

            let out_voc = if tr.out_vocals_muted_cleanly {
                // Exited cleanly right after previous hook/chorus -> latch vocals OFF so NO brand-new
                // verse can ever begin during Phase 1 and get sliced mid-sentence!
                0.0
            } else {
                (0.96 * (1.0 - t * 1.35)).max(0.0)
            };
            // On clashing keys (<0.40), clear outgoing melody completely by p=0.23 for a crisp key palate-cleanser!
            let out_other = if tr.key_compatibility < 0.40 {
                (0.96 * (1.0 - t * 1.05)).max(0.0)
            } else {
                (0.96 * (1.0 - t * 0.62)).max(0.32)
            };

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains::unity());
            out_deck.set_stem_gains(StemGains {
                drums: 0.65,
                bass: (0.78 * (1.0 - t)).max(0.0),
                vocals: out_voc,
                other: out_other,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !out_deck.has_stems() {
                out_deck.set_bands(BandGains {
                    sub: (0.7 - 0.5 * t).max(0.0),
                    low_mid: 0.78 - 0.30 * t,
                    mid: 0.78 - 0.40 * t,
                    high: 0.88,
                });
            }
            // Gentle instrument-only HPF sweep (vocals bypass filter completely!)
            out_deck.set_filter(0.18 * t);
            // Warm, tasteful, start_bpm-locked dub echo (never metallic or Doppler-scraped!)
            out_deck.set_delay(0.10 + 0.22 * t, 0.46, out_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.0);
            in_deck.set_stem_gains(StemGains::silent());
            in_deck.set_filter(0.28);

            self.drum_bed
                .configure_groove(target_pad_hz, bridge_rumble, false);
            self.drum_bed.set_perc_blend(0.54 + 0.14 * t);
            self.drum_bed.set_ride_lift(0.24 + 0.16 * t);
            self.drum_bed.set_level(bed_max * (0.94 + 0.06 * t));
            self.bridge_pad
                .set_target_with_filter(target_pad_hz, bridge_pad_max * 0.25 * t, 0.20);
        } else if p < 0.50 {
            // PHASE 2: TIGHT 2-BAR VOCAL-FREE BRIDGE (BPM GLIDE / KEY PALATE-CLEANSER) + SILKY SMOOTH INCOMING ENTRY!
            tr.phase = TransitionPhase::FlKickLoopBreak;
            let t = (p - 0.25) / 0.25;
            tr.fl_loop_engaged = true;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader((0.76 * (1.0 - t * 1.45)).max(0.0));
            out_deck.set_stem_gains(StemGains {
                drums: (0.55 * (1.0 - t * 1.5)).max(0.0),
                bass: 0.0,
                vocals: 0.0,
                other: if tr.key_compatibility < 0.40 {
                    0.0
                } else {
                    (0.32 * (1.0 - t * 2.8)).max(0.0)
                },
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            out_deck.set_filter(0.22 + 0.28 * t);
            out_deck.set_delay(0.12 * (1.0 - t), 0.42 * (1.0 - 0.4 * t), out_bpm);

            // Smooth cosine fade-in (~2 bars) once p >= tr.incoming_start_p so brass/guitar hooks
            // NEVER pop in abruptly!
            let in_active = p >= tr.incoming_start_p;
            let in_fade = if in_active {
                smoothstep(((p - tr.incoming_start_p) / 0.14).clamp(0.0, 1.0))
            } else {
                0.0
            };
            let in_deck = self.deck_mut(tr.to_deck);
            if !in_active {
                in_deck.set_fader(0.0);
                in_deck.set_stem_gains(StemGains::silent());
                in_deck.set_filter(0.28);
            } else {
                in_deck.set_fader(0.15 + 0.85 * in_fade);
                in_deck.set_bands(BandGains::unity());
                let target_drums = if in_live_groove { 0.85 } else { 0.64 };
                in_deck.set_stem_gains(StemGains {
                    drums: target_drums * (0.30 + 0.70 * in_fade),
                    bass: 0.45 * in_fade,
                    vocals: 0.96 * in_fade,
                    other: 0.28 + 0.72 * in_fade,
                    drums_kick_cut: true,
                    bass_sub_cut: true,
                });
                // Gentle instrument-only HPF glides completely open (vocals bypass filter!)
                in_deck.set_filter(0.28 * (1.0 - in_fade));
            }

            // Energetic 2-bar bridge percussion + subtle warm sine pad prevent ANY loudness sag!
            let pad_env = if in_active {
                (1.15 - 0.65 * in_fade).max(0.0)
            } else {
                0.85 + 0.45 * t
            };
            self.bridge_pad.set_target_with_filter(
                target_pad_hz,
                (bridge_pad_max * pad_env).min(0.22),
                0.28 + 0.32 * t,
            );
            let bridge_bed = if !in_active {
                (bed_max * 1.10).clamp(0.68, 0.86)
            } else if in_live_groove {
                bed_max * (1.0 - 0.30 * in_fade)
            } else {
                bed_max
            };
            self.drum_bed.configure_groove(
                target_pad_hz,
                if !in_active {
                    (bridge_rumble + 0.08).clamp(0.42, 0.74)
                } else {
                    bridge_rumble
                },
                false,
            );
            self.drum_bed.set_perc_blend(if !in_active {
                0.76
            } else if in_live_groove {
                0.35 * (1.0 - in_fade)
            } else {
                0.56
            });
            self.drum_bed.set_ride_lift(if in_live_groove && in_active {
                0.0
            } else {
                0.42
            });
            self.drum_bed.set_level(bridge_bed);
        } else if p < 0.75 {
            // PHASE 3: FULL OPEN UNFILTERED INCOMING PRE-DROP BUILD -> CLEAN BREATH BEFORE DROP SLAM!
            tr.phase = TransitionPhase::BuildAndBassSwap;
            let t = (p - 0.50) / 0.25;
            // On live-band tracks / pre-drop guitar-stab breaks (e.g. Dum Maro Dum bar 15), pull
            // the 909 kick for the FULL final bar (t >= 0.75) so iconic guitar stabs breathe raw!
            // Otherwise crisp 2-beat breath at t >= 0.875.
            let bar12_breath = if in_live_groove || in_pre_drop_bar {
                t >= 0.75
            } else {
                t >= 0.875
            };
            let in_fade = smoothstep(((p - tr.incoming_start_p) / 0.14).clamp(0.0, 1.0));
            let riser_prog = if in_live_groove {
                0.0
            } else {
                ((t - 0.38) / 0.48).clamp(0.0, 0.80)
            };
            let build_roll = if !in_live_groove && t >= 0.62 && !bar12_breath {
                ((t - 0.62) / 0.25).clamp(0.0, 0.55)
            } else {
                0.0
            };

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_stem_gains(StemGains::silent());
            out_deck.set_delay(0.0, 0.20 * (1.0 - t), out_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.15 + 0.85 * in_fade);
            in_deck.set_bands(BandGains::unity());
            let drums_g = if in_live_groove {
                if bar12_breath {
                    0.90
                } else {
                    0.88
                }
            } else if bar12_breath {
                0.48
            } else {
                0.66
            };
            in_deck.set_stem_gains(StemGains {
                drums: drums_g,
                bass: if bar12_breath {
                    if in_live_groove {
                        0.72
                    } else {
                        0.35
                    }
                } else {
                    0.56 + 0.18 * t
                },
                vocals: 0.96,
                other: 1.00,
                drums_kick_cut: !bar12_breath,
                bass_sub_cut: !bar12_breath,
            });
            // Keep filter 100% OPEN across Phase 3 (ZERO nasal filter snap-back!)
            in_deck.set_filter(0.20 * (1.0 - in_fade));

            self.bridge_pad.set_target_with_filter(
                target_pad_hz,
                if bar12_breath {
                    0.0
                } else {
                    bridge_pad_max * 0.35 * (1.0 - t)
                },
                0.42,
            );
            self.live_pre_drop_cut = bar12_breath;
            self.drum_bed
                .set_perc_blend(if bar12_breath || in_live_groove {
                    0.0
                } else {
                    0.50
                });
            self.drum_bed
                .set_ride_lift(if bar12_breath || in_live_groove {
                    0.0
                } else {
                    0.40
                });
            self.drum_bed.configure_groove(
                target_pad_hz,
                if in_live_groove {
                    bridge_rumble * 0.65
                } else {
                    bridge_rumble
                },
                bar12_breath,
            );
            self.drum_bed.set_transition_fx(
                if bar12_breath { 0.0 } else { riser_prog },
                build_roll,
                false,
            );
            self.drum_bed.set_level(if in_live_groove {
                bed_max * 0.68
            } else {
                bed_max
            });
        } else {
            // PHASE 4: CLEAN PRO DROP SLAM + LOCKED GROOVE!
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            let fire_impact = !tr.drop_impact_fired;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                tr.drop_impact_fired = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains {
                drums: if smart_on {
                    if in_live_groove {
                        0.92
                    } else if in_slow_groove {
                        0.80
                    } else if in_kick_dom >= 0.50 {
                        0.66
                    } else {
                        0.72
                    }
                } else {
                    1.0
                },
                bass: if smart_on { 0.90 } else { 1.0 },
                vocals: 0.96,
                other: 1.00,
                drums_kick_cut: smart_on,
                bass_sub_cut: smart_on,
            });
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.25, in_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_stem_gains(StemGains::silent());
            out_deck.set_delay(0.0, 0.20 * (1.0 - t), out_bpm);

            self.bridge_pad
                .set_target_with_filter(target_pad_hz, 0.0, 0.25);
            self.live_pre_drop_cut = false;
            self.drum_bed.set_perc_blend(if in_live_groove {
                0.0
            } else if in_slow_groove {
                0.24
            } else if in_kick_dom >= 0.50 {
                0.44
            } else {
                0.56
            });
            self.drum_bed
                .set_ride_lift(if in_live_groove || in_slow_groove {
                    0.0
                } else {
                    0.42
                });
            self.drum_bed.configure_groove(
                target_pad_hz,
                (self.rules.techno_rumble_amount * if in_live_groove { 0.62 } else { 1.0 }
                    + if in_live_groove {
                        0.0
                    } else {
                        0.05 * (1.0 - t)
                    })
                .clamp(0.0, 0.78),
                false,
            );
            self.drum_bed.set_transition_fx(0.0, 0.0, fire_impact);
            let target_bed = if in_live_groove {
                bed_floor * 0.68
            } else if in_slow_groove {
                bed_floor * 0.80
            } else {
                bed_floor
            };
            self.drum_bed.set_level(if in_live_groove {
                target_bed
            } else {
                target_bed + (bed_max - target_bed) * (1.0 - t)
            });
        }
    }

    /// Seamless KI/KI + FL 4-phase overlapping transition for harmonically compatible keys (>= 0.65).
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
            self.rules.live_kick_drive * 0.78
        } else {
            0.0
        };
        let smart_on = self.rules.smart_kick_engine && self.rules.live_kick_drive > 0.15;
        let master_bpm = self.master_bpm;

        if p < 0.25 {
            // PHASE 1 (Bars 1-4): HARMONIC MELODY TEASE IN BACKGROUND
            // Incoming enters with ONLY `other` (melody/hook!) — ZERO clashing drums, bass, or vocals!
            tr.phase = TransitionPhase::TeaseInBackground;
            let t = p / 0.25;

            let out_voc = if tr.out_vocals_muted_cleanly {
                0.0
            } else {
                (1.0 - t * 1.25).max(0.0)
            };
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains::unity());
            out_deck.set_filter(0.0);
            out_deck.set_stem_gains(StemGains {
                drums: 0.52,
                bass: if smart_on { 0.72 } else { 0.90 },
                vocals: out_voc,
                other: 1.0 - 0.22 * t,
                drums_kick_cut: smart_on,
                bass_sub_cut: smart_on,
            });

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.45 + 0.35 * t);
            in_deck.set_bands(if in_deck.has_stems() {
                BandGains::unity()
            } else {
                BandGains {
                    sub: 0.0,
                    low_mid: 0.20 + 0.35 * t,
                    mid: 0.20 + 0.40 * t,
                    high: 0.40 + 0.40 * t,
                }
            });
            in_deck.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 0.0,
                other: 0.25 + 0.55 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.48 - 0.30 * t);

            self.drum_bed.set_perc_blend(0.45);
            self.drum_bed.set_level(bed_floor.max(bed_max * 0.75));
            self.bridge_pad
                .set_target(pad_hz, pad_max * (0.30 + 0.60 * t));
        } else if p < 0.50 {
            // PHASE 2 (Bars 5-8): FL STUDIO VOCAL-FREE TUNE & DRUMS LOOP (SEAMLESS CURRENT BAR!)
            tr.phase = TransitionPhase::FlKickLoopBreak;
            let t = (p - 0.25) / 0.25;

            if !tr.fl_loop_engaged {
                let clean_anchor = if self.deck_ref(tr.from_deck).has_stems() {
                    None
                } else if self.rules.loop_clean_instrumental_tune {
                    let deck = self.deck_ref(tr.from_deck);
                    let pos = deck.position_secs();
                    deck.track().and_then(|tk| {
                        if tk.analysis.is_clean_instrumental_bar(pos) {
                            None
                        } else {
                            Some(tk.analysis.clean_loop_secs)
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
            out_deck.set_fader(1.0);
            out_deck.set_loop_kick_isolation(0.25 + 0.35 * t);
            out_deck.set_stem_gains(StemGains {
                drums: 0.52 * (1.0 - 0.25 * t),
                bass: (0.45 - 0.45 * t).max(0.0),
                vocals: 0.0,
                other: 0.65 - 0.50 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !out_deck.has_stems() {
                out_deck.set_bands(BandGains {
                    sub: 1.0,
                    low_mid: 0.85 - 0.25 * t,
                    mid: 0.65 - 0.40 * t,
                    high: 0.80 - 0.20 * t,
                });
            }
            out_deck.set_delay(0.14 + 0.20 * t, 0.48, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.80 + 0.20 * t);
            in_deck.set_stem_gains(StemGains {
                drums: 0.15 + 0.35 * t,
                bass: 0.0,
                vocals: 0.0,
                other: 0.80 + 0.20 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !in_deck.has_stems() {
                in_deck.set_bands(BandGains {
                    sub: 0.0,
                    low_mid: 0.60 + 0.30 * t,
                    mid: 0.65 + 0.30 * t,
                    high: 0.80 + 0.20 * t,
                });
            }
            in_deck.set_filter(0.18 * (1.0 - t));

            self.drum_bed.set_perc_blend(0.65);
            self.drum_bed.set_level(bed_max * (0.80 + 0.20 * t));
            self.bridge_pad.set_target(pad_hz, pad_max * 0.85);
        } else if p < 0.75 {
            // PHASE 3 (Bars 9-12): TENSION BUILD · RISER · SNARE ROLL · CRISP 2-BEAT BREATH!
            tr.phase = TransitionPhase::BuildAndBassSwap;
            let t = (p - 0.50) / 0.25;
            let bar12_breath = t >= 0.875;
            let riser_prog = ((t - 0.30) / 0.55).clamp(0.0, 1.0);
            let build_roll = if t >= 0.54 && !bar12_breath {
                ((t - 0.54) / 0.32).clamp(0.0, 0.65)
            } else {
                0.0
            };

            if !tr.roll_halved && t >= 0.50 {
                // Keep the 2-bar instrumental loop smooth (never stutter-halve into a skipping CD!)
                tr.roll_halved = true;
            }

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_stem_gains(StemGains {
                drums: if bar12_breath { 0.0 } else { 0.38 * (1.0 - t) },
                bass: 0.0,
                vocals: 0.0,
                other: if bar12_breath { 0.0 } else { 0.16 * (1.0 - t) },
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !out_deck.has_stems() {
                out_deck.set_bands(BandGains {
                    sub: if bar12_breath { 0.0 } else { 0.85 - 0.4 * t },
                    low_mid: 0.45 - 0.25 * t,
                    mid: 0.14,
                    high: 0.50,
                });
            }
            out_deck.set_filter(if bar12_breath { 0.55 } else { 0.20 + 0.32 * t });
            out_deck.set_delay(0.22 + 0.16 * t, 0.46, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_stem_gains(StemGains {
                drums: if bar12_breath { 0.40 } else { 0.60 },
                bass: if bar12_breath { 0.25 } else { 0.45 + 0.20 * t },
                vocals: (0.88 + 0.08 * t).min(0.96),
                other: 1.00,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !in_deck.has_stems() {
                in_deck.set_bands(BandGains {
                    sub: 0.0,
                    low_mid: 0.90 + 0.10 * t,
                    mid: 0.95 + 0.05 * t,
                    high: 1.0,
                });
            }
            in_deck.set_filter(0.0);

            self.live_pre_drop_cut = bar12_breath;
            self.drum_bed
                .set_perc_blend(if bar12_breath { 0.15 } else { 0.65 });
            self.drum_bed
                .configure_groove(pad_hz, self.rules.techno_rumble_amount, bar12_breath);
            self.drum_bed.set_transition_fx(
                if bar12_breath { 0.0 } else { riser_prog },
                build_roll,
                false,
            );
            self.drum_bed.set_level(bed_max);
            self.bridge_pad
                .set_target(pad_hz, pad_max * (0.85 - 0.35 * t));
        } else {
            // PHASE 4 (Bars 13-16): HEAVY DROP SLAM + IMPACT CRASH & GHOST ECHO RIDE-OUT!
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            let fire_impact = !tr.drop_impact_fired;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                tr.drop_impact_fired = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_kick_dom = self
                .deck_ref(tr.to_deck)
                .track()
                .map(|tk| tk.analysis.kick_dominance)
                .unwrap_or(0.5);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains {
                drums: if smart_on {
                    if in_kick_dom >= 0.50 {
                        0.48
                    } else {
                        0.56
                    }
                } else {
                    1.0
                },
                bass: if smart_on { 0.88 } else { 1.0 },
                vocals: 0.94,
                other: 1.02,
                drums_kick_cut: smart_on,
                bass_sub_cut: smart_on,
            });
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.35, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 0.0,
                other: 0.30 * (1.0 - t),
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !out_deck.has_stems() {
                out_deck.set_bands(BandGains {
                    sub: 0.0,
                    low_mid: 0.15 * (1.0 - t),
                    mid: 0.18 * (1.0 - t),
                    high: 0.45 * (1.0 - t),
                });
            }
            out_deck.set_filter(0.50 + 0.42 * t);
            out_deck.set_delay(0.28 * (1.0 - t), 0.46 * (1.0 - t * 0.5), tr.start_bpm);
            out_deck.set_fader((1.0 - t).powf(1.5));

            self.live_pre_drop_cut = false;
            self.drum_bed
                .set_perc_blend(if in_kick_dom >= 0.50 { 0.58 } else { 0.74 });
            self.drum_bed.set_ride_lift(0.65);
            self.drum_bed
                .configure_groove(pad_hz, self.rules.techno_rumble_amount, false);
            self.drum_bed.set_transition_fx(0.0, 0.0, fire_impact);
            self.drum_bed
                .set_level(bed_floor + (bed_max - bed_floor) * (1.0 - t));
            self.bridge_pad
                .set_target(pad_hz, pad_max * 0.55 * (1.0 - t));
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

        let smart_on = self.rules.smart_kick_engine && self.rules.live_kick_drive > 0.15;

        if p < 0.50 {
            // PHASE 1-2: PURE STUDIO ACAPELLA SPOTLIGHT INTO DUB ECHO!
            tr.phase = TransitionPhase::WordplayVocalEcho;
            let t = p / 0.50;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_stem_gains(StemGains {
                drums: (0.55 * (1.0 - t * 1.5)).max(0.0),
                bass: 0.0,
                vocals: 1.18,
                other: (0.35 - 0.30 * t).max(0.0),
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !out_deck.has_stems() {
                out_deck.set_bands(BandGains {
                    sub: (1.0 - t * 1.4).max(0.0),
                    low_mid: 0.80 - 0.35 * t,
                    mid: 1.0 + 0.22 * t,
                    high: 0.90,
                });
            }
            out_deck.set_filter(0.10 + 0.18 * t);
            out_deck.set_delay(0.26 + 0.34 * t, 0.54, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.25 + 0.35 * t);
            in_deck.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 0.0,
                other: 0.30 + 0.45 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            if !in_deck.has_stems() {
                in_deck.set_bands(BandGains {
                    sub: 0.0,
                    low_mid: 0.20,
                    mid: 0.25 + 0.25 * t,
                    high: 0.45 + 0.35 * t,
                });
            }
            in_deck.set_filter(0.60 - 0.25 * t);

            self.drum_bed.set_level(bed_max * 0.22 * (1.0 - 0.6 * t));
            self.bridge_pad.set_target(pad_hz, pad_max * 0.60);
        } else if p < 0.75 {
            // PHASE 3: VOCAL ECHO FREEZE SUSPENSION -> RISER + SNARE ROLL BEFORE SURPRISE DROP!
            tr.phase = TransitionPhase::BuildAndBassSwap;
            let t = (p - 0.50) / 0.25;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader((1.0 - t * 1.7).max(0.0));
            out_deck.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 1.12,
                other: 0.0,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            out_deck.set_filter(0.28 + 0.20 * t);
            out_deck.set_delay(0.55 * (1.0 - t), 0.56, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.60 + 0.40 * t);
            in_deck.set_stem_gains(StemGains {
                drums: 0.25 * t,
                bass: 0.0,
                vocals: 0.55 * t,
                other: 0.85 + 0.15 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.35 * (1.0 - t));

            self.live_pre_drop_cut = true;
            self.drum_bed
                .configure_groove(pad_hz, self.rules.techno_rumble_amount, true);
            self.drum_bed.set_transition_fx(t, t * 0.85, false);
            self.drum_bed.set_level(bed_max * (0.35 + 0.55 * t));
            self.bridge_pad.set_target(pad_hz, pad_max * 0.75);
        } else {
            // PHASE 4: HARD SURPRISE DROP IMPACT!
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            let fire_impact = !tr.drop_impact_fired;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                tr.drop_impact_fired = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_kick_dom = self
                .deck_ref(tr.to_deck)
                .track()
                .map(|tk| tk.analysis.kick_dominance)
                .unwrap_or(0.5);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains {
                drums: if smart_on {
                    if in_kick_dom >= 0.50 {
                        0.48
                    } else {
                        0.56
                    }
                } else {
                    1.0
                },
                bass: if smart_on { 0.88 } else { 1.0 },
                vocals: 0.94,
                other: 1.02,
                drums_kick_cut: smart_on,
                bass_sub_cut: smart_on,
            });
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_delay(0.0, 0.38 * (1.0 - t), tr.start_bpm);

            self.live_pre_drop_cut = false;
            self.drum_bed
                .set_perc_blend(if in_kick_dom >= 0.50 { 0.58 } else { 0.74 });
            self.drum_bed.set_ride_lift(0.65);
            self.drum_bed
                .configure_groove(pad_hz, self.rules.techno_rumble_amount, false);
            self.drum_bed.set_transition_fx(0.0, 0.0, fire_impact);
            self.drum_bed.set_level(if smart_on {
                self.rules.live_kick_drive
            } else {
                bed_max * 0.4 * (1.0 - t)
            });
            self.bridge_pad
                .set_target(pad_hz, pad_max * 0.45 * (1.0 - t));
        }
    }
}

/// Maps a track's true studio BPM cleanly into the club window WITHOUT chipmunking vocals!
///
/// - Tracks inside `[window.0, window.1]` play at **1.000x exact native tempo**.
/// - Tracks within `max_shift_pct` (default `<= 2.0%`) of the window edge nudge gently into the edge.
/// - Tracks FAR outside the window (e.g. 90 BPM *Chaiyya Chaiyya* vs 116 BPM floor) stay at
///   **1.000x exact native tempo** instead of pointlessly chipmunking by +2..4.5% — the vocal-free
///   Drum Bridge handles the tempo change cleanly!
fn clamp_bpm_to_window(bpm: f32, window: (f32, f32), max_shift_pct: f32) -> f32 {
    let mut b = bpm.clamp(55.0, 200.0);
    // Only double/halve genuinely extreme half-time (< 72 BPM) or double-time (> 175 BPM) tracks
    if b < 72.0 && (b * 2.0) <= window.1 * 1.05 {
        b *= 2.0;
    } else if b > 175.0 && (b * 0.5) >= window.0 * 0.80 {
        b *= 0.5;
    }
    if b >= window.0 && b <= window.1 {
        return b;
    }
    let frac = (max_shift_pct / 100.0).clamp(0.0, 0.03);
    if b < window.0 && (window.0 - b) / b <= frac * 1.5 {
        window.0.min(b * (1.0 + frac))
    } else if b > window.1 && (b - window.1) / b <= frac * 1.5 {
        window.1.max(b * (1.0 - frac))
    } else {
        // Far outside club window -> keep 1.000x native vocal pitch!
        b
    }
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
                has_stems: t.has_stems(),
                playback_rate: deck.current_rate(),
                stem_gains: deck.stem_gains(),
                stem_mutes: deck.stem_mutes(),
                sections: t.sections.clone(),
                stem_waveforms: t.stem_waveforms.clone(),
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
            has_stems: false,
            playback_rate: 1.0,
            stem_gains: StemGains::silent(),
            stem_mutes: [false; 4],
            sections: Vec::new(),
            stem_waveforms: None,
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
            engine.enqueue_track(LoadedTrack::from_stereo(meta, analysis, Arc::new(buf)));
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
        engine.enqueue_track(LoadedTrack::from_stereo(m1, a1, Arc::new(buf1)));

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
            LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)),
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
        engine.enqueue_track(LoadedTrack::from_stereo(m1, a1, Arc::new(buf1)));

        let buf2 = synth_kiki_desi_track(128.0, 261.63, 45.0, 2);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata("t2", "Next Groove", "DJ", "synth://2", buf2.duration_secs());
        engine.enqueue_track(LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)));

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
        engine.enqueue_track(LoadedTrack::from_stereo(meta, analysis, Arc::new(buf)));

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
        assert!(snap.sidechain_pct > 0.10);
    }

    #[test]
    fn constant_playback_rate_ignores_wild_beatgrid_jitter() {
        use crate::stems::{BeatGrid, StemBuffers};
        use crate::AudioBuffer;

        // Build a 4-stem track with a pure 440 Hz vocal tone AND wildly +-14% jittered beat_times!
        let sr = ENGINE_SAMPLE_RATE;
        let len = (sr * 6) as usize;
        let mut vocal_frames = Vec::with_capacity(len);
        for i in 0..len {
            let s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.25;
            vocal_frames.push([s, s]);
        }
        let silent = Arc::new(AudioBuffer::new(sr, vec![[0.0, 0.0]; len]));
        let vocals = Arc::new(AudioBuffer::new(sr, vocal_frames));

        let mut analysis = analyze_buffer(&vocals);
        analysis.bpm = 126.0;
        analysis.auto_gain = 1.0;
        let meta = analysis.into_metadata("jitter", "Jitter Test", "Test", "mem://j", 6.0);

        // Intentionally alternate short (0.41s = 146 BPM) and long (0.54s = 111 BPM) beat intervals!
        let mut beat_times = Vec::new();
        let mut t = 0.0_f64;
        for i in 0..16 {
            beat_times.push(t);
            t += if i % 2 == 0 { 0.41 } else { 0.54 };
        }
        let loaded = LoadedTrack {
            metadata: meta,
            analysis,
            buffer: Arc::clone(&vocals),
            stems: Some(StemBuffers {
                drums: Arc::clone(&silent),
                bass: Arc::clone(&silent),
                vocals,
                other: Arc::clone(&silent),
            }),
            beat_grid: BeatGrid {
                beat_times,
                fallback_bpm: 126.0,
                first_beat_secs: 0.0,
            },
            sections: Vec::new(),
            stem_waveforms: None,
        };

        let mut deck = AudioDeck::new(DeckId::A);
        deck.load(loaded, 0.0);
        deck.snap_fader(1.0);
        deck.play();

        let params = DeckPlaybackParams {
            deck_bpm: 126.0,
            sidechain_depth: 0.35,
            drum_phase: 0.05,
            max_vocal_pitch_shift_pct: 2.0,
            vocal_sidechain_amount: 0.0,
            vocal_filter_bypass: true,
            vocal_glide_lock: true,
            vocal_air_hz: 13_500.0,
        };

        // Sweep resonant HPF hard while running across multiple jittered beats -> rate must stay 1.000!
        deck.set_filter(0.85);
        let mut min_rate = f64::INFINITY;
        let mut max_rate = f64::NEG_INFINITY;
        let mut vocal_energy = 0.0_f32;
        for step in 0..88_200 {
            let phase = (step % 21_000) as f64 / 21_000.0;
            let frame = deck.next_frame_with_params(DeckPlaybackParams {
                drum_phase: phase,
                ..params
            });
            let r = deck.current_rate();
            min_rate = min_rate.min(r);
            max_rate = max_rate.max(r);
            if step > 4_410 {
                vocal_energy += frame[0] * frame[0];
            }
        }
        assert!(
            (max_rate - min_rate).abs() < 1e-6 && (min_rate - 1.0).abs() < 1e-6,
            "playback rate MUST remain rock-steady 1.000 (got min={min_rate}, max={max_rate})"
        );
        let rms = (vocal_energy / (88_200 - 4_410) as f32).sqrt();
        assert!(
            rms > 0.14,
            "440 Hz vocal must bypass highpass DJ filter completely! got rms={rms}"
        );
    }

    #[test]
    fn clamp_bpm_never_chipmunks_distant_or_in_window_tracks() {
        // Inside 116..136 window -> exact 1.000x
        assert!((clamp_bpm_to_window(118.0, (116.0, 136.0), 2.0) - 118.0).abs() < 1e-4);
        assert!((clamp_bpm_to_window(126.43, (116.0, 136.0), 2.0) - 126.43).abs() < 1e-4);
        // Far outside window (90 BPM Chaiyya Chaiyya) -> exact native 90.0 BPM (ZERO chipmunking!)
        assert!((clamp_bpm_to_window(90.01, (116.0, 136.0), 2.0) - 90.01).abs() < 1e-4);
        // Just below window (114.5 BPM) -> gently nudged <= +2.0%
        let nudged = clamp_bpm_to_window(114.5, (116.0, 136.0), 2.0);
        assert!((115.9..=114.5 * 1.0201).contains(&nudged));
    }
}
