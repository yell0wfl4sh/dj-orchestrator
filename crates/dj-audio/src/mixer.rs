use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::fmt;

use dj_core::deck::DeckId;
use dj_core::rules::{snap_to_binary_bars, DjRules, StylePersona};
use dj_core::track::CamelotKey;
use dj_core::transition::{route_transition, TransitionArchetype};

use crate::analysis::camelot_root_hz;
use crate::deck_player::{AudioDeck, DeckPlaybackParams, LoadedTrack};
use crate::dsp::{
    BandGains, Biquad, LowMidMudScoop, MasterGlueBus, MasterLimiter, SubBassMonoMaker,
};
use crate::slicer::TechnoDrumBed;
use crate::stems::{ArrangementSection, StemGains, StemWaveforms};
use crate::ENGINE_SAMPLE_RATE;

/// Style preset tuning how the club mixing engine choreographs transitions and tempo windows.
#[derive(Debug, Clone)]
pub struct MixStyleConfig {
    /// Active underground club mixing persona.
    pub persona: StylePersona,
    /// Total overlapping transition length in binary 4/4 bars (`4`, `8`, `16`, `32`, or `64`).
    pub transition_bars: u32,
    /// Target club BPM floor/ceiling (`(min_bpm, max_bpm)`).
    pub bpm_window: (f32, f32),
    /// Auxiliary 909 drum reinforcement intensity (`0.0` = keep mastered club records untouched).
    pub techno_bed_intensity: f32,
    /// Length in beats of vocal-free rhythmic loops when holding outgoing tails (`4.0` or `8.0`).
    pub fl_loop_beats: f64,
}

impl Default for MixStyleConfig {
    fn default() -> Self {
        Self::amsterdam_acid()
    }
}

impl MixStyleConfig {
    /// High-energy Amsterdam warehouse acid & driving 90s trance-techno (134–148 BPM).
    pub fn amsterdam_acid() -> Self {
        Self {
            persona: StylePersona::AmsterdamAcid,
            transition_bars: 16,
            bpm_window: (134.0, 148.0),
            techno_bed_intensity: 0.0,
            fl_loop_beats: 8.0,
        }
    }

    /// Deep Berlin hypnotic warehouse techno with extended 32-bar architectural blends (126–136 BPM).
    pub fn berlin_hypnotic() -> Self {
        Self {
            persona: StylePersona::BerlinHypnotic,
            transition_bars: 32,
            bpm_window: (126.0, 136.0),
            techno_bed_intensity: 0.0,
            fl_loop_beats: 8.0,
        }
    }

    /// Relentless percussive rolling groove & hardgroove techno (136–144 BPM).
    pub fn groove_techno() -> Self {
        Self {
            persona: StylePersona::GrooveTechno,
            transition_bars: 16,
            bpm_window: (136.0, 144.0),
            techno_bed_intensity: 0.0,
            fl_loop_beats: 8.0,
        }
    }

    /// Warm deep melodic house & progressive underground sets (118–130 BPM).
    pub fn deep_melodic() -> Self {
        Self {
            persona: StylePersona::DeepMelodic,
            transition_bars: 16,
            bpm_window: (118.0, 130.0),
            techno_bed_intensity: 0.0,
            fl_loop_beats: 8.0,
        }
    }

    /// Raw electro, breakbeat techno & UK bass favoring snare-locked short blends (124–138 BPM).
    pub fn broken_electro() -> Self {
        Self {
            persona: StylePersona::BrokenElectro,
            transition_bars: 8,
            bpm_window: (124.0, 138.0),
            techno_bed_intensity: 0.0,
            fl_loop_beats: 4.0,
        }
    }

    /// Applies overrides from user-editable `rules.md`, preserving strict binary hypermeter.
    pub fn with_rules(mut self, rules: &DjRules) -> Self {
        self.transition_bars = snap_to_binary_bars(rules.transition_bars);
        self.bpm_window = (rules.min_bpm, rules.max_bpm);
        self.techno_bed_intensity = rules.techno_bed_intensity;
        self.fl_loop_beats = rules.fl_loop_beats;
        self
    }
}

/// High-level transition trigger intent queued alongside the incoming track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    /// Deterministic acoustic-routed transition (phrase bass swap, architectural blend, snare lock, or filter-echo dissolve).
    SeamlessThread,
    /// Intentional Beat-1 contrast quick-cut slam.
    ContrastCut,
}

impl fmt::Display for TransitionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SeamlessThread => f.write_str("SEAMLESS CLUB MIX"),
            Self::ContrastCut => f.write_str("CONTRAST CUT"),
        }
    }
}

/// Active phase of a beat-locked club transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionPhase {
    /// Single active deck riding the floor; next track queued & awaiting phrase exit.
    Cruising,
    /// Incoming track enters beat-locked with `<100 Hz` sub mutex active.
    TeaseInBackground,
    /// Extended architectural / phrase overlap or filter-echo dissolve prep.
    PhraseOverlap,
    /// Crisp high-passed quick-cut preparation.
    ContrastCutPrep,
    /// Tension build & exact downbeat single-owner sub-bass swap.
    BuildAndBassSwap,
    /// Incoming owns full sub & groove; outgoing exits smoothly through HPF + dark dub tail.
    GhostRideOut,
}

impl fmt::Display for TransitionPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cruising => f.write_str("CRUISING"),
            Self::TeaseInBackground => f.write_str("1/4 TEASE-IN"),
            Self::PhraseOverlap => f.write_str("2/4 PHRASE-BLEND"),
            Self::ContrastCutPrep => f.write_str("2/4 QUICK-CUT"),
            Self::BuildAndBassSwap => f.write_str("3/4 BASS-SWAP"),
            Self::GhostRideOut => f.write_str("4/4 RIDE-OUT"),
        }
    }
}

/// A queued track paired with transition intent and DJ planner rationale.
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
    archetype: TransitionArchetype,
    key_compatibility: f32,
    mud_dip_db: f32,
    reason: String,
    start_beat: f64,
    total_beats: f64,
    start_bpm: f32,
    target_bpm: f32,
    incoming_start_p: f32,
    swap_p: f32,
    out_vocals_muted_cleanly: bool,
    from_root_hz: f32,
    to_root_hz: f32,
    incoming_started: bool,
    bass_swapped: bool,
    phase: TransitionPhase,
}

/// Lightweight real-time audio meters for driving 60fps booth visuals.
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
    pub transition_strategy: TransitionArchetype,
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
    pub mud_dip_db: f32,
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
            sub_lp: Biquad::lowpass(sr, 120.0, 0.707),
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

/// Dual-deck real-time club DJ engine driven by `dj-core`'s deterministic transition router.
///
/// Enforces single-owner `<100 Hz` sub-bass mutex, strict binary hypermeter (`4/8/16/32/64` bars),
/// dynamic `220 Hz` overlap mud carving, master `<120 Hz` elliptical sub-bass mono-maker,
/// continuous energy conservation across transitions, and phase-compensated vocal routing.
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
    last_archetype: TransitionArchetype,
    last_key_compat: f32,
    master_bpm: f32,
    total_beats: f64,
    prev_grid_beat: u8,
    drum_bed: TechnoDrumBed,
    mud_scoop: LowMidMudScoop,
    sub_mono: SubBassMonoMaker,
    glue_bus: MasterGlueBus,
    limiter: MasterLimiter,
    meters: LiveMeterTracker,
    live_sub_carve_pct: f32,
    live_sidechain_depth: f32,
    live_pre_drop_cut: bool,
    live_mud_dip_db: f32,
    tracks_played: usize,
    paused: bool,
    force_mix_now: Option<TransitionKind>,
    max_track_play_secs_override: Option<f64>,
    current_track_started_beat: f64,
    retired_tracks: Vec<LoadedTrack>,
}

impl AutoDjEngine {
    pub fn new(config: MixStyleConfig) -> Self {
        Self::with_rules(config, DjRules::default())
    }

    pub fn with_rules(config: MixStyleConfig, rules: DjRules) -> Self {
        let sr = ENGINE_SAMPLE_RATE as f32;
        let sub_mono = SubBassMonoMaker::new(sr, rules.sub_mono_cutoff_hz);
        Self {
            config: config.with_rules(&rules),
            rules,
            deck_a: AudioDeck::new(DeckId::A),
            deck_b: AudioDeck::new(DeckId::B),
            active_deck: DeckId::A,
            queue: VecDeque::new(),
            transition: None,
            last_reason: "Club engine ready — awaiting opening phrase".to_string(),
            last_kind: TransitionKind::SeamlessThread,
            last_archetype: TransitionArchetype::PhraseBassSwap,
            last_key_compat: 1.0,
            master_bpm: 136.0,
            total_beats: 0.0,
            prev_grid_beat: 3,
            drum_bed: TechnoDrumBed::new(sr),
            mud_scoop: LowMidMudScoop::new(sr),
            sub_mono,
            glue_bus: MasterGlueBus::new(sr),
            limiter: MasterLimiter::new(sr),
            meters: LiveMeterTracker::new(sr),
            live_sub_carve_pct: 0.0,
            live_sidechain_depth: 0.0,
            live_pre_drop_cut: false,
            live_mud_dip_db: 0.0,
            tracks_played: 0,
            paused: false,
            force_mix_now: None,
            max_track_play_secs_override: None,
            current_track_started_beat: 0.0,
            retired_tracks: Vec::new(),
        }
    }

    /// Returns any replaced tracks so the caller can drop stem PCM off the audio thread.
    pub fn drain_retired_tracks(&mut self) -> Vec<LoadedTrack> {
        std::mem::take(&mut self.retired_tracks)
    }

    /// Hot-reloads user-edited rules from `rules.md` live without interrupting playback.
    pub fn apply_rules(&mut self, rules: DjRules) {
        self.sub_mono.set_cutoff(rules.sub_mono_cutoff_hz);
        let persona_changed = rules.style_persona != self.rules.style_persona;
        self.config = self.config.clone().with_rules(&rules);
        if persona_changed {
            self.config.persona = rules.style_persona;
        }
        self.rules = rules;
    }

    pub fn rules(&self) -> &DjRules {
        &self.rules
    }

    pub fn set_max_track_play_secs(&mut self, secs: Option<f64>) {
        self.max_track_play_secs_override = secs;
    }

    /// Triggers an immediate deterministic phrase transition on the next bar downbeat.
    pub fn trigger_mix_now(&mut self) {
        if self.transition.is_none() && !self.queue.is_empty() {
            self.force_mix_now = Some(TransitionKind::SeamlessThread);
        }
    }

    /// Triggers an immediate Beat-1 contrast quick-cut on the next bar downbeat.
    pub fn trigger_contrast_cut_now(&mut self) {
        if self.transition.is_none() && !self.queue.is_empty() {
            self.force_mix_now = Some(TransitionKind::ContrastCut);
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
        self.rules.smart_kick_engine = clamped > 0.02;
    }

    pub fn toggle_deck_stem_mute(&mut self, deck: DeckId, stem_idx: usize) -> bool {
        self.deck_mut(deck).toggle_stem_mute(stem_idx)
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear();
    }

    pub fn enqueue_track(&mut self, track: LoadedTrack) {
        self.enqueue_planned(
            track,
            TransitionKind::SeamlessThread,
            "Harmonic & groove continuity match".to_string(),
        );
    }

    pub fn enqueue_planned(&mut self, track: LoadedTrack, kind: TransitionKind, reason: String) {
        if self.deck_a.track().is_none() && self.deck_b.track().is_none() {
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
            self.last_reason = format!(
                "Opener cued @ {:.0}s (Drop {:.0}s) · {:.1} BPM {} · sub/mid {:+.1} dB",
                start,
                track.drop_secs(),
                track.analysis.bpm,
                track.analysis.key,
                track.analysis.sub_to_mid_db,
            );
            if let Some(prev) = self.deck_a.load(track, start) {
                self.retired_tracks.push(prev);
            }
            self.deck_a.snap_fader(1.0);
            self.deck_a.set_bands(BandGains::unity());
            self.deck_a.set_stem_gains(StemGains::unity());
            self.deck_a.play();
            self.active_deck = DeckId::A;
            self.tracks_played = 1;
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
                    tr.archetype,
                    tr.key_compatibility,
                    tr.reason.clone(),
                )
            }
            None => (
                TransitionPhase::Cruising,
                0.0,
                self.last_kind,
                self.last_archetype,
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
            mud_dip_db: self.live_mud_dip_db,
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

    pub fn process_block(&mut self, out: &mut [[f32; 2]]) {
        for frame in out.iter_mut() {
            *frame = self.next_frame();
        }
    }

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

        let (drum_phase, drum_beat_in_bar) = match &self.transition {
            None => self
                .deck_ref(self.active_deck)
                .grid_beat_position()
                .unwrap_or((fallback_phase, fallback_beat)),
            Some(tr) => {
                let ref_deck = if tr.bass_swapped {
                    tr.to_deck
                } else {
                    tr.from_deck
                };
                self.deck_ref(ref_deck)
                    .grid_beat_position()
                    .unwrap_or((fallback_phase, fallback_beat))
            }
        };

        let hit_real_downbeat = drum_beat_in_bar == 0 && self.prev_grid_beat != 0;
        self.prev_grid_beat = drum_beat_in_bar;
        let active_finished = self.deck_ref(self.active_deck).is_finished();
        if self.transition.is_none() && (hit_real_downbeat || active_finished) {
            self.maybe_start_transition(drum_phase, drum_beat_in_bar);
        }

        self.update_transition(drum_phase, drum_beat_in_bar);

        let sc = if self.live_pre_drop_cut {
            0.0
        } else {
            self.live_sidechain_depth
        };

        let (deck_a_bpm, deck_b_bpm) = match &self.transition {
            Some(tr)
                if matches!(
                    tr.archetype,
                    TransitionArchetype::FilterEchoDissolve | TransitionArchetype::HardCutSlam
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

        // Pro club master signal chain:
        // Deck A + Deck B (+ optional aux bed) -> 220 Hz overlap mud dip -> <120 Hz mono sub -> VCA glue -> Limiter
        let sum = [a[0] + b[0] + bed[0], a[1] + b[1] + bed[1]];
        let sculpted = self.mud_scoop.process(sum);
        let mono_sub = self.sub_mono.process(sculpted);
        let glued = self.glue_bus.process(mono_sub);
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
        let current_summary = current_track
            .analysis
            .acoustic_summary(current_track.beat_grid.tempo_jitter_ms());
        let in_chorus = current_track.analysis.is_in_chorus(pos);
        let vocal_active = current_track.analysis.is_vocal_active(pos);
        let current_vocal_bar = current_track.analysis.vocal_level_at(pos);

        let played_beats = (self.total_beats - self.current_track_started_beat).max(0.0);
        let played_secs = played_beats * (60.0 / f64::from(self.master_bpm.max(60.0)));

        let hit_budget = played_secs >= budget_secs;
        let hit_structural_exit = pos >= mix_out && played_secs >= 24.0;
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

        // Respect vocal choruses and phrase boundaries before initiating automatic transitions.
        if manual_kind.is_none() && !must_exit_now && upcoming_kind != TransitionKind::ContrastCut {
            if self.rules.let_chorus_complete
                && in_chorus
                && played_secs < budget_secs + self.rules.chorus_hold_max_secs
            {
                self.last_reason =
                    "Chorus active — holding full energy until phrase completes cleanly"
                        .to_string();
                return;
            }

            if self.rules.avoid_switching_on_words
                && vocal_active
                && played_secs < budget_secs + self.rules.vocal_hold_max_secs
            {
                self.last_reason =
                    "Vocals active — awaiting clean instrumental phrase boundary".to_string();
                return;
            }
        }

        let Some(planned) = self.queue.pop_front() else {
            return;
        };

        let kind = manual_kind.unwrap_or(planned.kind);
        let next_track = planned.track;
        let next_summary = next_track
            .analysis
            .acoustic_summary(next_track.beat_grid.tempo_jitter_ms());

        let from_deck = self.active_deck;
        let to_deck = if from_deck == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        };

        let out_vocals_muted_cleanly =
            current_vocal_bar < 0.25 && kind != TransitionKind::ContrastCut;
        let target_bpm = clamp_bpm_to_window(
            next_track.analysis.bpm,
            self.config.bpm_window,
            self.rules.max_vocal_pitch_shift_pct,
        );
        let from_root_hz = camelot_root_hz(current_key);
        let to_root_hz = camelot_root_hz(next_track.analysis.key);

        // Route transition deterministically via `dj-core`!
        let ascending = next_summary.energy >= current_summary.energy - 0.05;
        let decision = route_transition(
            &current_summary,
            &next_summary,
            self.config.persona,
            &self.rules,
            ascending,
            kind == TransitionKind::ContrastCut,
        );

        let mut bars = snap_to_binary_bars(decision.bars);
        // Never allow a transition to outlive the outgoing track and hit EOF mid-blend!
        let bar_secs = (60.0 / f64::from(self.master_bpm.max(60.0))) * 4.0;
        let max_safe_bars = ((remaining - 1.5).max(0.0) / bar_secs).floor() as u32;
        if max_safe_bars < bars {
            bars = if max_safe_bars >= 16 {
                16
            } else if max_safe_bars >= 8 {
                8
            } else {
                4
            };
        }
        let total_beats = f64::from(bars * 4);

        let (incoming_start_p, swap_p) = match decision.archetype {
            TransitionArchetype::FilterEchoDissolve => (0.50_f32, 0.50_f32),
            TransitionArchetype::BinaryBeat1Slam => (0.0_f32, 0.75_f32),
            TransitionArchetype::PhraseBassSwap
            | TransitionArchetype::LongArchitecturalBlend
            | TransitionArchetype::SnareLockShortBlend
            | TransitionArchetype::HardCutSlam => (0.0_f32, 0.50_f32),
        };

        let beats_to_swap = total_beats * f64::from((swap_p - incoming_start_p).max(0.0));
        let next_entry = if self.rules.align_incoming_drop_to_bass_swap && beats_to_swap > 0.5 {
            next_track.drop_aligned_entry_secs(beats_to_swap, self.rules.skip_slow_intros)
        } else if self.rules.skip_slow_intros {
            next_track.intro_secs()
        } else {
            next_track.analysis.first_beat_secs
        };

        let trigger_note = if manual_kind.is_some() {
            "Manual trigger".to_string()
        } else if hit_budget && lyrics_heavy {
            format!("Vocal pacing @ {:.0}s", played_secs)
        } else if hit_budget {
            format!("Club arc pacing ({:.0}s)", budget_secs)
        } else {
            "Phrase MixOut".to_string()
        };
        let reason = format!(
            "{trigger_note} · {} · cue @{:.0}s",
            decision.summary, next_entry
        );

        let lock_bpm = self.master_bpm;
        self.deck_mut(from_deck).lock_delay_bpm(lock_bpm);

        let start_immediately = incoming_start_p <= 0.001;
        let prev_track = {
            let incoming = self.deck_mut(to_deck);
            let prev = incoming.load(next_track, next_entry);
            if decision.archetype == TransitionArchetype::FilterEchoDissolve {
                incoming.align_to_beat_and_bar(0.0, 0);
            } else {
                incoming.align_to_beat_and_bar(beat_phase, beat_in_bar);
            }
            incoming.snap_fader(0.0);
            incoming.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.35,
                mid: 0.30,
                high: 0.45,
            });
            incoming.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 0.0,
                other: 0.0,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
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
        self.last_archetype = decision.archetype;
        self.last_key_compat = decision.key_compatibility;
        self.last_reason = reason.clone();

        self.transition = Some(ActiveTransition {
            from_deck,
            to_deck,
            kind,
            archetype: decision.archetype,
            key_compatibility: decision.key_compatibility,
            mud_dip_db: decision.mud_dip_db,
            reason,
            start_beat: self.total_beats,
            total_beats,
            start_bpm: self.master_bpm,
            target_bpm,
            incoming_start_p,
            swap_p,
            out_vocals_muted_cleanly,
            from_root_hz,
            to_root_hz,
            incoming_started: start_immediately,
            bass_swapped: false,
            phase: TransitionPhase::TeaseInBackground,
        });
    }

    fn update_smart_cruise_kick(&mut self) {
        self.drum_bed.set_transition_fx(0.0, 0.0, false);
        self.mud_scoop.set_gain_db(0.0);
        self.live_mud_dip_db = 0.0;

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
                let in_beatless_intro = pos + 0.12 < t.analysis.drop_secs && native_kick < 0.28;
                (
                    native_kick,
                    t.analysis.kick_dominance,
                    t.analysis.sub_to_mid_db,
                    t.beat_grid.tempo_jitter_ms(),
                    camelot_root_hz(t.analysis.key),
                    self.rules.pre_drop_kick_cut && t.analysis.is_pre_drop_tension_bar(pos),
                    in_beatless_intro,
                )
            })
        };

        let Some((
            native_kick,
            kick_dom,
            sub_to_mid_db,
            tempo_jitter_ms,
            root_hz,
            pre_drop_cut,
            in_beatless_intro,
        )) = info
        else {
            self.drum_bed.set_level(0.0);
            self.live_sub_carve_pct = 0.0;
            self.live_sidechain_depth = 0.0;
            self.live_pre_drop_cut = false;
            return;
        };

        // Respect beatless intros & already heavy mastered club tracks unless explicitly pushed hard.
        let mastered_club_sub =
            sub_to_mid_db >= 8.0 && kick_dom >= 0.65 && self.rules.live_kick_drive < 0.72;
        if in_beatless_intro || mastered_club_sub {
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

        let live_human_groove = tempo_jitter_ms > 22.0;
        let adaptive_scale = if native_kick < 0.45 {
            1.0
        } else {
            (1.0 - 0.35 * kick_dom).clamp(0.55, 0.90)
        } * if live_human_groove { 0.72 } else { 1.0 };

        let effective_kick = (self.rules.live_kick_drive * adaptive_scale).clamp(0.0, 1.0);
        let effective_rumble = (self.rules.techno_rumble_amount
            * if live_human_groove { 0.55 } else { 1.0 })
        .clamp(0.0, 0.75);

        self.drum_bed
            .set_perc_blend(if live_human_groove { 0.0 } else { 0.38 });
        self.drum_bed.set_ride_lift(0.0);
        self.drum_bed
            .configure_groove(root_hz, effective_rumble, pre_drop_cut);
        self.drum_bed.set_level(effective_kick);

        let carve = if pre_drop_cut {
            0.12
        } else {
            (effective_kick * self.rules.auto_sub_carve).clamp(0.0, 0.85)
        };
        let deck = self.deck_mut(active_id);
        if deck.has_stems() {
            deck.set_bands(BandGains::unity());
            deck.set_stem_gains(StemGains {
                drums: if pre_drop_cut { 0.70 } else { 0.80 },
                bass: if pre_drop_cut { 0.45 } else { 0.92 },
                vocals: 1.0,
                other: 1.0,
                drums_kick_cut: !pre_drop_cut && effective_kick > 0.20,
                bass_sub_cut: !pre_drop_cut && effective_kick > 0.20,
            });
        } else {
            let orig_sub = (1.0 - carve).clamp(0.15, 1.0);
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
            (effective_kick * self.rules.sidechain_ducking).clamp(0.0, 0.45)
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

        // Tempo control: smooth glide during beatmatched overlaps; clean downbeat lock on dissolves/cuts.
        match tr.archetype {
            TransitionArchetype::FilterEchoDissolve | TransitionArchetype::HardCutSlam => {
                self.master_bpm = if p >= tr.swap_p {
                    tr.target_bpm
                } else {
                    tr.start_bpm
                };
            }
            _ => {
                self.master_bpm = tr.start_bpm + (tr.target_bpm - tr.start_bpm) * smoothstep(p);
            }
        }

        // Start incoming deck precisely at `tr.incoming_start_p` locked to Beat 1.
        if !tr.incoming_started && p >= tr.incoming_start_p {
            let in_deck = self.deck_mut(tr.to_deck);
            if tr.archetype != TransitionArchetype::FilterEchoDissolve {
                in_deck.align_to_beat_and_bar(drum_phase, drum_beat_in_bar);
            }
            in_deck.play();
            tr.incoming_started = true;
        }

        // Hard anti-crater invariant: if the outgoing deck ever hits EOF before `swap_p`,
        // immediately launch & hand sub-bass ownership to the incoming deck so dead air is impossible.
        let out_stopped_early = !self.deck_ref(tr.from_deck).is_playing() && p < tr.swap_p;
        if out_stopped_early {
            if !tr.incoming_started {
                let in_deck = self.deck_mut(tr.to_deck);
                if tr.archetype != TransitionArchetype::FilterEchoDissolve {
                    in_deck.align_to_beat_and_bar(drum_phase, drum_beat_in_bar);
                }
                in_deck.play();
                tr.incoming_started = true;
            }
            tr.swap_p = p;
        }

        // Dynamic 220 Hz low-mid mud scoop peaked smoothly during dual-deck overlap.
        let overlap_bell = if tr.archetype == TransitionArchetype::FilterEchoDissolve {
            0.0
        } else {
            (std::f32::consts::PI * p).sin().clamp(0.0, 1.0)
        };
        let mud_db = tr.mud_dip_db * overlap_bell;
        self.mud_scoop.set_gain_db(mud_db);
        self.live_mud_dip_db = mud_db;

        // Keep auxiliary 909 drum bed silent by default on mastered club tracks!
        let aux_hz = tr.from_root_hz + (tr.to_root_hz - tr.from_root_hz) * smoothstep(p);
        self.drum_bed.set_transition_fx(0.0, 0.0, false);
        self.live_pre_drop_cut = false;
        if self.rules.smart_kick_engine && self.rules.live_kick_drive > 0.15 {
            self.drum_bed
                .configure_groove(aux_hz, self.rules.techno_rumble_amount, false);
            self.drum_bed
                .set_level(self.rules.live_kick_drive.min(0.65));
            self.live_sidechain_depth = (self.rules.sidechain_ducking * 0.7).clamp(0.0, 0.35);
            self.live_sub_carve_pct = (self.rules.auto_sub_carve * 0.7).clamp(0.0, 0.75);
        } else {
            self.drum_bed.set_level(0.0);
            self.live_sidechain_depth = 0.0;
            self.live_sub_carve_pct = 0.0;
        }

        match tr.archetype {
            TransitionArchetype::PhraseBassSwap => self.run_phrase_bass_swap(&mut tr, p),
            TransitionArchetype::LongArchitecturalBlend => {
                self.run_long_architectural_blend(&mut tr, p)
            }
            TransitionArchetype::BinaryBeat1Slam => self.run_binary_beat1_slam(&mut tr, p),
            TransitionArchetype::SnareLockShortBlend => self.run_snare_lock_blend(&mut tr, p),
            TransitionArchetype::FilterEchoDissolve => self.run_filter_echo_dissolve(&mut tr, p),
            TransitionArchetype::HardCutSlam => self.run_hard_cut_slam(&mut tr, p),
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
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.unlock_delay_bpm();

            self.active_deck = tr.to_deck;
            self.mud_scoop.set_gain_db(0.0);
            self.live_mud_dip_db = 0.0;
            if !self.rules.smart_kick_engine {
                self.drum_bed.set_level(0.0);
            }
            return;
        }

        self.transition = Some(tr);
    }

    /// Universal 16-bar phrase-locked club blend with strict single-owner `<100 Hz` bass swap at `p = 0.50`.
    fn run_phrase_bass_swap(&mut self, tr: &mut ActiveTransition, p: f32) {
        let master_bpm = self.master_bpm;
        let swap_p = tr.swap_p.max(0.05);
        if p < swap_p {
            let t = (p / swap_p).clamp(0.0, 1.0);
            tr.phase = if p < swap_p * 0.5 {
                TransitionPhase::TeaseInBackground
            } else {
                TransitionPhase::PhraseOverlap
            };

            let s = (FRAC_PI_2 * t).sin();
            let out_voc = if tr.out_vocals_muted_cleanly {
                0.0
            } else {
                (1.0 - t * 1.4).max(0.0)
            };

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains {
                sub: 1.0,
                low_mid: 1.0 - 0.22 * s,
                mid: 1.0 - 0.14 * t,
                high: 1.0 - 0.12 * t,
            });
            out_deck.set_stem_gains(StemGains {
                drums: 1.0,
                bass: 1.0,
                vocals: out_voc,
                other: 1.0 - 0.18 * t,
                drums_kick_cut: false,
                bass_sub_cut: false,
            });
            out_deck.set_filter(0.0);
            out_deck.set_delay(0.0, 0.35, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.32 + 0.68 * s);
            in_deck.set_bands(BandGains {
                sub: 0.0, // Strict Sub-Bass Mutex!
                low_mid: 0.32 + 0.52 * s,
                mid: 0.30 + 0.65 * s,
                high: 0.45 + 0.55 * s,
            });
            in_deck.set_stem_gains(StemGains {
                drums: 0.55 + 0.45 * s,
                bass: 0.25 + 0.45 * s,
                vocals: if out_voc > 0.05 { 0.0 } else { 0.75 * s },
                other: 0.40 + 0.60 * s,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.30 * (1.0 - t));
            in_deck.set_delay(0.0, 0.30, master_bpm);
        } else {
            let t = ((p - swap_p) / (1.0 - swap_p).max(0.05)).clamp(0.0, 1.0);
            tr.phase = if t < 0.50 {
                TransitionPhase::BuildAndBassSwap
            } else {
                TransitionPhase::GhostRideOut
            };

            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let c = (FRAC_PI_2 * t).cos();
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(c.powf(1.15));
            out_deck.set_bands(BandGains {
                sub: 0.0, // Sub handed off cleanly!
                low_mid: 0.72 * c,
                mid: 0.80 * c,
                high: 0.88 * c,
            });
            out_deck.set_stem_gains(StemGains {
                drums: 0.65 * c,
                bass: 0.0,
                vocals: 0.0,
                other: 0.70 * c,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            out_deck.set_filter(0.08 + 0.46 * t);
            out_deck.set_delay(0.18 * (1.0 - t), 0.42 * (1.0 - 0.4 * t), tr.start_bpm);
        }
    }

    /// Extended 32-bar equal-power hypnotic blend with single-owner sub handoff across `p = 0.46..0.54`.
    fn run_long_architectural_blend(&mut self, tr: &mut ActiveTransition, p: f32) {
        let master_bpm = self.master_bpm;
        tr.phase = if p < 0.25 {
            TransitionPhase::TeaseInBackground
        } else if p < 0.46 {
            TransitionPhase::PhraseOverlap
        } else if p < 0.62 {
            TransitionPhase::BuildAndBassSwap
        } else {
            TransitionPhase::GhostRideOut
        };

        let out_curve = (FRAC_PI_2 * p).cos();
        let in_curve = (FRAC_PI_2 * p).sin();

        // Linear sub-bass handoff guaranteeing G_A,sub + G_B,sub <= 1.0 at every sample!
        let (out_sub, in_sub) = if p < 0.46 {
            (1.0, 0.0)
        } else if p <= 0.54 {
            let u = (p - 0.46) / 0.08;
            (1.0 - u, u)
        } else {
            (0.0, 1.0)
        };

        if p >= 0.50 && !tr.bass_swapped {
            tr.bass_swapped = true;
            self.active_deck = tr.to_deck;
            self.current_track_started_beat = self.total_beats;
        }

        let out_deck = self.deck_mut(tr.from_deck);
        out_deck.set_fader((out_curve * 1.08).min(1.0));
        out_deck.set_bands(BandGains {
            sub: out_sub,
            low_mid: 0.90 * out_curve,
            mid: out_curve,
            high: (0.20 + 0.80 * out_curve).min(1.0),
        });
        out_deck.set_stem_gains(StemGains {
            drums: 0.95 * out_curve.max(if p < 0.50 { 0.85 } else { 0.0 }),
            bass: out_sub,
            vocals: if tr.out_vocals_muted_cleanly {
                0.0
            } else {
                (1.0 - p * 3.0).max(0.0)
            },
            other: out_curve,
            drums_kick_cut: p >= 0.50,
            bass_sub_cut: p >= 0.50,
        });
        out_deck.set_filter(if p > 0.52 {
            ((p - 0.52) / 0.48) * 0.62
        } else {
            0.0
        });
        out_deck.set_delay(
            if p > 0.60 {
                0.20 * (1.0 - (p - 0.60) / 0.40)
            } else {
                0.0
            },
            0.44,
            tr.start_bpm,
        );

        let in_deck = self.deck_mut(tr.to_deck);
        in_deck.set_fader((in_curve * 1.08).min(1.0));
        in_deck.set_bands(BandGains {
            sub: in_sub,
            low_mid: (0.35 + 0.65 * in_curve).min(1.0),
            mid: (0.25 + 0.75 * in_curve).min(1.0),
            high: (0.40 + 0.60 * in_curve).min(1.0),
        });
        in_deck.set_stem_gains(StemGains {
            drums: (0.45 + 0.55 * in_curve).min(1.0),
            bass: in_sub.max(0.25 * in_curve),
            vocals: if p >= 0.50 { in_curve } else { 0.0 },
            other: (0.35 + 0.65 * in_curve).min(1.0),
            drums_kick_cut: p < 0.50,
            bass_sub_cut: p < 0.50,
        });
        in_deck.set_filter(if p < 0.45 {
            0.28 * (1.0 - p / 0.45)
        } else {
            0.0
        });
        in_deck.set_delay(0.0, 0.30, master_bpm);
    }

    /// High-passed tease + brief 1-beat tension lift into a full-band Beat-1 Drop Slam at `p = 0.75`.
    fn run_binary_beat1_slam(&mut self, tr: &mut ActiveTransition, p: f32) {
        let master_bpm = self.master_bpm;
        let swap_p = tr.swap_p.max(0.1);
        if p < swap_p {
            let t = (p / swap_p).clamp(0.0, 1.0);
            let beats_left = (f64::from(swap_p - p) * tr.total_beats).max(0.0);
            let breath = beats_left <= 1.0; // Crisp 1-beat breath only (no multi-second RMS crater!)
            tr.phase = if p < swap_p * 0.45 {
                TransitionPhase::TeaseInBackground
            } else if p < swap_p * 0.75 {
                TransitionPhase::PhraseOverlap
            } else {
                TransitionPhase::BuildAndBassSwap
            };

            let sweep = ((t - 0.72) / 0.28).clamp(0.0, 1.0);
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(if breath { 0.88 } else { 1.0 });
            out_deck.set_bands(BandGains {
                sub: if breath { 0.35 } else { 1.0 - 0.15 * sweep },
                low_mid: 1.0 - 0.22 * sweep,
                mid: 1.0 - 0.12 * sweep,
                high: 1.0,
            });
            out_deck.set_stem_gains(StemGains {
                drums: if breath { 0.65 } else { 1.0 },
                bass: if breath { 0.25 } else { 1.0 - 0.25 * sweep },
                vocals: if tr.out_vocals_muted_cleanly {
                    0.0
                } else {
                    (1.0 - t * 1.4).max(0.0)
                },
                other: 1.0 - 0.20 * sweep,
                drums_kick_cut: false,
                bass_sub_cut: breath,
            });
            out_deck.set_filter(0.26 * sweep);
            out_deck.set_delay(0.24 * sweep, 0.46, tr.start_bpm);

            let s = (FRAC_PI_2 * t).sin();
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.42 + 0.58 * s);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.35 + 0.55 * s,
                mid: 0.40 + 0.60 * s,
                high: 0.55 + 0.45 * s,
            });
            in_deck.set_stem_gains(StemGains {
                drums: 0.50 + 0.40 * s,
                bass: 0.25 * s,
                vocals: 0.0,
                other: 0.48 + 0.52 * s,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.34 * (1.0 - 0.72 * t));
            in_deck.set_delay(0.0, 0.30, master_bpm);
        } else {
            let t = ((p - swap_p) / (1.0 - swap_p).max(0.05)).clamp(0.0, 1.0);
            tr.phase = TransitionPhase::GhostRideOut;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader((1.0 - t * 2.0).max(0.0));
            out_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.0,
                mid: 0.25 * (1.0 - t),
                high: 0.35 * (1.0 - t),
            });
            out_deck.set_stem_gains(StemGains {
                drums: 0.0,
                bass: 0.0,
                vocals: 0.0,
                other: 0.25 * (1.0 - t),
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            out_deck.set_filter(0.50 + 0.30 * t);
            out_deck.set_delay(0.0, 0.42 * (1.0 - t * 0.6), tr.start_bpm);
        }
    }

    /// Broken-beat / electro snare-locked blend strictly isolating incoming `<220 Hz` before Beat-1 swap.
    fn run_snare_lock_blend(&mut self, tr: &mut ActiveTransition, p: f32) {
        let master_bpm = self.master_bpm;
        let swap_p = tr.swap_p.max(0.05);
        if p < swap_p {
            let t = (p / swap_p).clamp(0.0, 1.0);
            tr.phase = if p < swap_p * 0.5 {
                TransitionPhase::TeaseInBackground
            } else {
                TransitionPhase::PhraseOverlap
            };

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains::unity());
            out_deck.set_stem_gains(StemGains::unity());
            out_deck.set_filter(0.0);

            let s = (FRAC_PI_2 * t).sin();
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.35 + 0.65 * s);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.22 * s, // Forbid dual broken-beat 808 kicks!
                mid: 0.40 + 0.60 * s,
                high: 0.50 + 0.50 * s,
            });
            in_deck.set_stem_gains(StemGains {
                drums: 0.60 * s,
                bass: 0.0,
                vocals: 0.0,
                other: 0.45 + 0.55 * s,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.36 - 0.18 * t);
            in_deck.set_delay(0.0, 0.30, master_bpm);
        } else {
            let t = ((p - swap_p) / (1.0 - swap_p).max(0.05)).clamp(0.0, 1.0);
            tr.phase = if t < 0.40 {
                TransitionPhase::BuildAndBassSwap
            } else {
                TransitionPhase::GhostRideOut
            };
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let c = (FRAC_PI_2 * t).cos();
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, master_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(c.powf(1.4));
            out_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.15 * c,
                mid: 0.65 * c,
                high: 0.80 * c,
            });
            out_deck.set_stem_gains(StemGains {
                drums: 0.45 * c,
                bass: 0.0,
                vocals: 0.0,
                other: 0.55 * c,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            out_deck.set_filter(0.28 + 0.42 * t);
            out_deck.set_delay(0.14 * (1.0 - t), 0.38, tr.start_bpm);
        }
    }

    /// Clean resonant HPF + dark 3.5 kHz-damped dub delay dissolve for wide BPM gaps or key clashes.
    ///
    /// Keeps Deck A energetic right up to the Beat-1 handoff (zero loudness cavity!), then
    /// launches Deck B solo and full-band directly into Deck A's decaying dark echo tail.
    fn run_filter_echo_dissolve(&mut self, tr: &mut ActiveTransition, p: f32) {
        let in_bpm = tr.target_bpm;
        let swap_p = tr.swap_p.max(0.1);
        if p < swap_p {
            let t = (p / swap_p).clamp(0.0, 1.0);
            tr.phase = if p < swap_p * 0.5 {
                TransitionPhase::TeaseInBackground
            } else {
                TransitionPhase::BuildAndBassSwap
            };

            // Keep sub/body full through most of the phrase, gently sweeping only in final 35%
            let lift = ((t - 0.65) / 0.35).clamp(0.0, 1.0);
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0 - 0.14 * lift);
            out_deck.set_bands(BandGains {
                sub: 1.0 - 0.45 * lift,
                low_mid: 1.0 - 0.20 * lift,
                mid: 1.0,
                high: 1.0 + 0.06 * lift,
            });
            out_deck.set_stem_gains(StemGains {
                drums: 1.0 - 0.18 * lift,
                bass: 1.0 - 0.50 * lift,
                vocals: if tr.out_vocals_muted_cleanly {
                    0.0
                } else {
                    (1.0 - t * 1.25).max(0.0)
                },
                other: 1.0,
                drums_kick_cut: false,
                bass_sub_cut: lift > 0.70,
            });
            // Tasteful <= 220 Hz HPF sweep + warm 3.5 kHz-damped dub delay holds club energy cleanly!
            out_deck.set_filter(0.32 * lift.powf(1.2));
            out_deck.set_delay(0.12 + 0.38 * t, 0.54, tr.start_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.0);
            in_deck.set_stem_gains(StemGains::silent());
        } else {
            let t = ((p - swap_p) / (1.0 - swap_p).max(0.05)).clamp(0.0, 1.0);
            tr.phase = TransitionPhase::GhostRideOut;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, in_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_stem_gains(StemGains::silent());
            out_deck.set_delay(0.0, 0.46 * (1.0 - t * 0.60), tr.start_bpm);
        }
    }

    /// Crisp Beat-1 quick-cut preventing dual-vocal collisions or injecting rapid contrast.
    fn run_hard_cut_slam(&mut self, tr: &mut ActiveTransition, p: f32) {
        let in_bpm = tr.target_bpm;
        let swap_p = tr.swap_p.max(0.05);
        if p < swap_p {
            let t = (p / swap_p).clamp(0.0, 1.0);
            tr.phase = TransitionPhase::ContrastCutPrep;

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(1.0);
            out_deck.set_bands(BandGains {
                sub: 1.0,
                low_mid: 1.0,
                mid: 1.0,
                high: 1.0,
            });
            out_deck.set_stem_gains(StemGains::unity());
            out_deck.set_filter(0.18 * t * t);
            out_deck.set_delay(0.24 * t, 0.46, tr.start_bpm);

            // Brief high-passed rhythmic tease without bringing in incoming vocals or sub!
            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.20 + 0.25 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0,
                low_mid: 0.15,
                mid: 0.25 * t,
                high: 0.45 * t,
            });
            in_deck.set_stem_gains(StemGains {
                drums: 0.35 * t,
                bass: 0.0,
                vocals: 0.0,
                other: 0.30 * t,
                drums_kick_cut: true,
                bass_sub_cut: true,
            });
            in_deck.set_filter(0.45);
        } else {
            let t = ((p - swap_p) / (1.0 - swap_p).max(0.05)).clamp(0.0, 1.0);
            tr.phase = TransitionPhase::GhostRideOut;
            if !tr.bass_swapped {
                tr.bass_swapped = true;
                self.active_deck = tr.to_deck;
                self.current_track_started_beat = self.total_beats;
            }

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_stem_gains(StemGains::unity());
            in_deck.set_filter(0.0);
            in_deck.set_delay(0.0, 0.30, in_bpm);

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_stem_gains(StemGains::silent());
            out_deck.set_delay(0.0, 0.38 * (1.0 - t * 0.6), tr.start_bpm);
        }
    }
}

/// Maps a track's true BPM cleanly into the active club window without excessive pitch shifting.
fn clamp_bpm_to_window(bpm: f32, window: (f32, f32), max_shift_pct: f32) -> f32 {
    let mut b = bpm.clamp(55.0, 200.0);
    if b < 78.0 && (b * 2.0) <= window.1 * 1.08 {
        b *= 2.0;
    } else if b > 175.0 && (b * 0.5) >= window.0 * 0.80 {
        b *= 0.5;
    }
    if b >= window.0 && b <= window.1 {
        return b;
    }
    let frac = (max_shift_pct / 100.0).clamp(0.0, 0.06);
    if b < window.0 && (window.0 - b) / b <= frac * 1.5 {
        window.0.min(b * (1.0 + frac))
    } else if b > window.1 && (b - window.1) / b <= frac * 1.5 {
        window.1.max(b * (1.0 - frac))
    } else {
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
    use crate::analysis::{analyze_buffer, compute_club_telemetry};
    use crate::io::synth_club_demo_track;
    use crate::AudioBuffer;

    #[test]
    fn executes_continuous_phrase_transition_without_clipping_or_rms_crater() {
        let mut engine = AutoDjEngine::new(MixStyleConfig::amsterdam_acid());
        engine.set_max_track_play_secs(Some(4.0));

        for (idx, (bpm, freq)) in [(138.0, 220.0), (140.0, 246.94)].into_iter().enumerate() {
            let buf = synth_club_demo_track(bpm, freq, 48.0, idx as u32 + 1);
            let analysis = analyze_buffer(&buf);
            let meta = analysis.into_metadata(
                format!("trk-{idx}"),
                format!("Amsterdam Acid #{idx}"),
                "Club Synth",
                format!("synth://{idx}"),
                buf.duration_secs(),
            );
            engine.enqueue_track(LoadedTrack::from_stereo(meta, analysis, Arc::new(buf)));
        }

        let mut saw_transition = false;
        let mut saw_rideout = false;
        let mut max_peak = 0.0_f32;
        let mut rendered = Vec::new();
        let mut block = vec![[0.0_f32; 2]; 2048];

        for _ in 0..860 {
            engine.process_block(&mut block);
            rendered.extend_from_slice(&block);
            for &[l, r] in &block {
                max_peak = max_peak.max(l.abs().max(r.abs()));
            }
            let snap = engine.snapshot();
            assert!(
                snap.techno_bed_level < 0.001,
                "default mastered mode must NOT inject synthetic 909 drum bed!"
            );
            if snap.phase != TransitionPhase::Cruising {
                saw_transition = true;
            }
            if snap.phase == TransitionPhase::GhostRideOut {
                saw_rideout = true;
            }
        }

        assert!(saw_transition, "should execute overlapping transition");
        assert!(saw_rideout, "should complete bass swap into ride-out");
        assert!(
            max_peak <= 0.96,
            "limiter must prevent clipping, peak={max_peak}"
        );
        assert_eq!(engine.tracks_played(), 2);

        // Verify master <120 Hz mono-maker & zero -5 dB RMS craters across 2s windows
        let out_buf = AudioBuffer::new(ENGINE_SAMPLE_RATE, rendered);
        let tel = compute_club_telemetry(&out_buf, 139.0, 0.0, &[1.0 / 12.0; 12]);
        assert!(
            tel.low_mono_corr >= 0.96,
            "master elliptical sub mono-maker must hold >= 0.96, got {}",
            tel.low_mono_corr
        );

        let win = ENGINE_SAMPLE_RATE as usize * 2;
        let mut rms_dbs = Vec::new();
        for chunk in out_buf.frames.chunks_exact(win).skip(1) {
            let sq: f64 = chunk
                .iter()
                .map(|&[l, r]| {
                    let m = 0.5 * (f64::from(l) + f64::from(r));
                    m * m
                })
                .sum();
            let rms = (sq / win as f64).sqrt().max(1e-6);
            rms_dbs.push(20.0 * rms.log10());
        }
        let max_db = rms_dbs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min_db = rms_dbs.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(
            max_db - min_db < 4.0,
            "continuous transition must avoid RMS craters (spread {:.2} dB: min={min_db:.2}, max={max_db:.2})",
            max_db - min_db
        );
    }

    #[test]
    fn executes_contrast_cut_cleanly() {
        let mut engine = AutoDjEngine::new(MixStyleConfig::amsterdam_acid());
        engine.set_max_track_play_secs(Some(2.0));

        let buf1 = synth_club_demo_track(136.0, 220.0, 24.0, 1);
        let a1 = analyze_buffer(&buf1);
        let m1 = a1.into_metadata("t1", "Canal Acid", "DJ", "synth://1", buf1.duration_secs());
        engine.enqueue_track(LoadedTrack::from_stereo(m1, a1, Arc::new(buf1)));

        let buf2 = synth_club_demo_track(138.0, 293.66, 24.0, 2);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata(
            "t2",
            "Warehouse Pulse",
            "DJ",
            "synth://2",
            buf2.duration_secs(),
        );
        engine.enqueue_planned(
            LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)),
            TransitionKind::ContrastCut,
            "Beat-1 contrast cut".to_string(),
        );

        let mut saw_cut_prep = false;
        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..450 {
            engine.process_block(&mut block);
            if engine.snapshot().phase == TransitionPhase::ContrastCutPrep {
                saw_cut_prep = true;
            }
        }
        assert!(saw_cut_prep, "should enter ContrastCutPrep phase");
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

        let mut engine = AutoDjEngine::with_rules(MixStyleConfig::deep_melodic(), rules);
        engine.set_max_track_play_secs(Some(2.0));

        let buf1 = synth_club_demo_track(128.0, 220.0, 45.0, 1);
        let mut a1 = analyze_buffer(&buf1);
        a1.first_beat_secs = 0.0;
        a1.pick_in_secs = 0.0;
        a1.bar_times = (0..30).map(|b| b as f64 * (240.0 / 128.0)).collect();
        a1.bar_is_chorus = vec![false; 30];
        a1.bar_vocal_level = vec![0.15; 30];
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

        let buf2 = synth_club_demo_track(128.0, 261.63, 45.0, 2);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata("t2", "Next Groove", "DJ", "synth://2", buf2.duration_secs());
        engine.enqueue_track(LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)));

        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..86 {
            engine.process_block(&mut block);
        }
        let mid_chorus = engine.snapshot();
        assert_eq!(
            mid_chorus.phase,
            TransitionPhase::Cruising,
            "must NOT start switching while chorus is active"
        );
        assert!(mid_chorus.deck_a.in_chorus);

        for _ in 0..160 {
            engine.process_block(&mut block);
        }
        let post_chorus = engine.snapshot();
        assert_ne!(
            post_chorus.phase,
            TransitionPhase::Cruising,
            "should smoothly start mixing right after the chorus completes"
        );
    }

    #[test]
    fn optional_smart_kick_engine_only_engages_when_explicitly_enabled() {
        let rules = DjRules {
            smart_kick_engine: true,
            live_kick_drive: 0.78,
            auto_sub_carve: 0.70,
            sidechain_ducking: 0.35,
            skip_slow_intros: false,
            ..Default::default()
        };
        let mut engine = AutoDjEngine::with_rules(MixStyleConfig::berlin_hypnotic(), rules);
        let buf = synth_club_demo_track(130.0, 220.0, 20.0, 1);
        let mut analysis = analyze_buffer(&buf);
        analysis.bar_kick_level = vec![0.25; 20];
        analysis.kick_dominance = 0.25;
        analysis.sub_to_mid_db = 2.0;
        let meta = analysis.into_metadata(
            "thin-1",
            "Thin Vintage Electro Tool",
            "Artist",
            "synth://thin",
            buf.duration_secs(),
        );
        engine.enqueue_track(LoadedTrack::from_stereo(meta, analysis, Arc::new(buf)));

        let mut block = vec![[0.0_f32; 2]; 2048];
        for _ in 0..20 {
            engine.process_block(&mut block);
        }

        let snap = engine.snapshot();
        assert!(snap.smart_kick_enabled);
        assert!(snap.techno_bed_level > 0.50);
        assert!(snap.sub_carve_pct > 0.30);
    }

    #[test]
    fn constant_playback_rate_ignores_beatgrid_jitter_and_bypasses_vocal_filter_in_phase() {
        use crate::stems::{BeatGrid, StemBuffers};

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
        analysis.bpm = 128.0;
        analysis.auto_gain = 1.0;
        analysis.vocal_density = 0.65;
        let meta = analysis.into_metadata("jitter", "Jitter Test", "Test", "mem://j", 6.0);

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
                fallback_bpm: 128.0,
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
            deck_bpm: 128.0,
            sidechain_depth: 0.35,
            drum_phase: 0.05,
            max_vocal_pitch_shift_pct: 3.0,
            vocal_sidechain_amount: 0.0,
            vocal_filter_bypass: true,
            vocal_glide_lock: true,
            vocal_air_hz: 14_000.0,
        };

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
        assert!((max_rate - min_rate).abs() < 1e-6 && (min_rate - 1.0).abs() < 1e-6);
        let rms = (vocal_energy / (88_200 - 4_410) as f32).sqrt();
        assert!(
            rms > 0.14,
            "440 Hz vocal must bypass HPF cleanly, rms={rms}"
        );
    }

    #[test]
    fn clamp_bpm_preserves_native_pitch_for_distant_tracks() {
        assert!((clamp_bpm_to_window(136.0, (124.0, 148.0), 3.0) - 136.0).abs() < 1e-4);
        assert!((clamp_bpm_to_window(98.0, (124.0, 148.0), 3.0) - 98.0).abs() < 1e-4);
        let nudged = clamp_bpm_to_window(122.0, (124.0, 148.0), 3.0);
        assert!((123.9..=124.1).contains(&nudged));
    }

    #[test]
    fn recovers_cleanly_when_active_deck_reaches_eof_before_next_track_is_queued() {
        let buf1 = synth_club_demo_track(132.0, 220.0, 4.0, 11);
        let a1 = analyze_buffer(&buf1);
        let m1 = a1.into_metadata("eof-1", "EOF Opener", "DJ", "synth://eof1", 4.0);

        let buf2 = synth_club_demo_track(132.0, 247.0, 12.0, 12);
        let a2 = analyze_buffer(&buf2);
        let m2 = a2.into_metadata("eof-2", "EOF Recovery", "DJ", "synth://eof2", 12.0);

        let mut engine = AutoDjEngine::new(MixStyleConfig::amsterdam_acid());
        engine.enqueue_track(LoadedTrack::from_stereo(m1, a1, Arc::new(buf1)));

        // Run past Deck A's 4s duration while the queue is empty so Deck A hits EOF.
        let mut buf = vec![[0.0, 0.0]; (ENGINE_SAMPLE_RATE as usize) * 5];
        engine.process_block(&mut buf);
        assert!(engine.deck_ref(DeckId::A).is_finished());
        assert!(engine.deck_ref(DeckId::A).grid_beat_position().is_none());

        // Now enqueue track 2; the engine must recover immediately without dead-air livelock.
        engine.enqueue_track(LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)));
        let mut recovery = vec![[0.0, 0.0]; ENGINE_SAMPLE_RATE as usize * 2];
        engine.process_block(&mut recovery);

        let tail = &recovery[ENGINE_SAMPLE_RATE as usize..];
        let rms = (tail.iter().map(|f| f[0] * f[0] + f[1] * f[1]).sum::<f32>()
            / (tail.len() as f32 * 2.0))
            .sqrt();
        assert!(
            rms > 0.05,
            "expected immediate audio recovery after EOF queue arrival, rms={rms}"
        );
    }

    #[test]
    fn filter_echo_dissolve_launches_on_beat_one_and_hot_reload_updates_persona() {
        let buf1 = synth_club_demo_track(126.0, 220.0, 24.0, 21);
        let mut a1 = analyze_buffer(&buf1);
        a1.bpm = 126.0;
        let m1 = a1.into_metadata("dissolve-1", "Slow Groover", "DJ", "synth://d1", 24.0);

        let buf2 = synth_club_demo_track(145.0, 220.0, 24.0, 22);
        let mut a2 = analyze_buffer(&buf2);
        a2.bpm = 145.0;
        let m2 = a2.into_metadata("dissolve-2", "Fast Acid", "DJ", "synth://d2", 24.0);

        let mut engine = AutoDjEngine::new(MixStyleConfig::amsterdam_acid());
        let new_rules = DjRules {
            style_persona: dj_core::rules::StylePersona::BerlinHypnotic,
            ..DjRules::default()
        };
        engine.apply_rules(new_rules);
        assert_eq!(
            engine.config.persona,
            dj_core::rules::StylePersona::BerlinHypnotic
        );

        engine.enqueue_track(LoadedTrack::from_stereo(m1, a1, Arc::new(buf1)));
        engine.enqueue_track(LoadedTrack::from_stereo(m2, a2, Arc::new(buf2)));
        engine.trigger_mix_now();

        let mut launched_beat: Option<(f64, u8)> = None;
        let max_steps = (ENGINE_SAMPLE_RATE as usize) * 20;
        for _ in 0..max_steps {
            let _ = engine.next_frame();
            if launched_beat.is_none() && engine.deck_ref(DeckId::B).is_playing() {
                launched_beat = engine.deck_ref(DeckId::B).grid_beat_position();
                break;
            }
        }
        let (phase, beat) = launched_beat.expect("Deck B should launch during FilterEchoDissolve");
        assert_eq!(beat, 0, "FilterEchoDissolve must launch incoming on Beat 1");
        assert!(
            !(0.08..=0.92).contains(&phase),
            "FilterEchoDissolve should launch near Beat 1 phase 0, got {phase}"
        );
    }
}
