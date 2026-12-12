use std::collections::VecDeque;
use std::fmt;

use dj_core::deck::DeckId;
use dj_core::track::{CamelotKey, CueKind};

use crate::deck_player::{AudioDeck, LoadedTrack};
use crate::dsp::{BandGains, Biquad, MasterLimiter};
use crate::slicer::TechnoDrumBed;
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
            bpm_window: (126.0, 142.0),
            techno_bed_intensity: 0.42,
            fl_loop_beats: 4.0,
        }
    }

    /// Deep late-night hypnotic transitions (longer 24-bar overlapping journeys).
    pub fn hypnotic_extended() -> Self {
        Self {
            transition_bars: 24,
            bpm_window: (130.0, 144.0),
            techno_bed_intensity: 0.50,
            fl_loop_beats: 8.0,
        }
    }

    /// Warm sunset melodic groove (gentler percussion bed, 118–128 BPM).
    pub fn chill_groove() -> Self {
        Self {
            transition_bars: 16,
            bpm_window: (116.0, 128.0),
            techno_bed_intensity: 0.15,
            fl_loop_beats: 4.0,
        }
    }
}

/// Active phase of a pro 4-stage KI/KI + FL overlapping transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionPhase {
    /// Single active deck riding the floor; next track queued & waiting for MixOut.
    Cruising,
    /// Phase 1: Incoming track enters beat-locked in the background (Sub killed, HPF sweeping down).
    TeaseInBackground,
    /// Phase 2: FL beat break — outgoing engages kick/groove loop while incoming vocals/melody bloom.
    FlKickLoopBreak,
    /// Phase 3: Build tension (loop roll + dub echo) -> instant downbeat Bass/Kick Swap!
    BuildAndBassSwap,
    /// Phase 4: Incoming owns full sub/kick; outgoing rides out through resonant HPF + dub echo tail.
    GhostRideOut,
}

impl fmt::Display for TransitionPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cruising => f.write_str("CRUISING"),
            Self::TeaseInBackground => f.write_str("1/4 TEASE-BG"),
            Self::FlKickLoopBreak => f.write_str("2/4 FL-KICK-LOOP"),
            Self::BuildAndBassSwap => f.write_str("3/4 BUILD->BASS-SWAP"),
            Self::GhostRideOut => f.write_str("4/4 ECHO-RIDEOUT"),
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveTransition {
    from_deck: DeckId,
    to_deck: DeckId,
    start_beat: f64,
    total_beats: f64,
    start_bpm: f32,
    target_bpm: f32,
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
}

/// Real-time telemetry snapshot for CLI HUD and Web UI rendering.
#[derive(Debug, Clone)]
pub struct DeckSnapshot {
    pub id: DeckId,
    pub title: Option<String>,
    pub bpm: Option<f32>,
    pub key: Option<CamelotKey>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub drop_secs: Option<f64>,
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
    pub transition_progress: f32,
    pub techno_bed_level: f32,
    pub techno_bed_intensity: f32,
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

        // Fast attack, smooth club-meter release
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

/// Dual-deck real-time DJ engine performing continuous beat-locked KI/KI + FL transitions.
pub struct AutoDjEngine {
    config: MixStyleConfig,
    deck_a: AudioDeck,
    deck_b: AudioDeck,
    active_deck: DeckId,
    queue: VecDeque<LoadedTrack>,
    transition: Option<ActiveTransition>,
    master_bpm: f32,
    total_beats: f64,
    drum_bed: TechnoDrumBed,
    limiter: MasterLimiter,
    meters: LiveMeterTracker,
    tracks_played: usize,
    paused: bool,
    force_mix_now: bool,
    /// Optional cap on how many seconds to play each track before mixing (great for fast demos).
    max_track_play_secs: Option<f64>,
    current_track_started_beat: f64,
}

impl AutoDjEngine {
    pub fn new(config: MixStyleConfig) -> Self {
        let sr = ENGINE_SAMPLE_RATE as f32;
        Self {
            config,
            deck_a: AudioDeck::new(DeckId::A),
            deck_b: AudioDeck::new(DeckId::B),
            active_deck: DeckId::A,
            queue: VecDeque::new(),
            transition: None,
            master_bpm: 132.0,
            total_beats: 0.0,
            drum_bed: TechnoDrumBed::new(sr),
            limiter: MasterLimiter::new(sr),
            meters: LiveMeterTracker::new(sr),
            tracks_played: 0,
            paused: false,
            force_mix_now: false,
            max_track_play_secs: None,
            current_track_started_beat: 0.0,
        }
    }

    /// Limits cruise duration per track before triggering the next overlapping transition.
    pub fn set_max_track_play_secs(&mut self, secs: Option<f64>) {
        self.max_track_play_secs = secs;
    }

    /// Requests an immediate KI/KI + FL overlapping transition on the very next bar downbeat.
    pub fn trigger_mix_now(&mut self) {
        if self.transition.is_none() && !self.queue.is_empty() {
            self.force_mix_now = true;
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
        self.config = style;
    }

    pub fn set_techno_bed_intensity(&mut self, intensity: f32) {
        self.config.techno_bed_intensity = intensity.clamp(0.0, 1.0);
    }

    /// Clears waiting queued tracks (e.g. when switching moods live) without interrupting playback.
    pub fn clear_queue(&mut self) {
        self.queue.clear();
    }

    /// Pushes a decoded & analyzed track into the rolling playback queue.
    /// If no track is currently playing, immediately starts it on Deck A.
    pub fn enqueue_track(&mut self, track: LoadedTrack) {
        if self.deck_a.track().is_none() && self.deck_b.track().is_none() {
            let intro = track.intro_secs();
            self.master_bpm = clamp_bpm_to_window(track.analysis.bpm, self.config.bpm_window);
            self.deck_a.load(track, intro);
            self.deck_a.snap_fader(1.0);
            self.deck_a.set_bands(BandGains::unity());
            self.deck_a.play();
            self.active_deck = DeckId::A;
            self.tracks_played = 1;
            self.current_track_started_beat = self.total_beats;
        } else {
            self.queue.push_back(track);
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

    pub fn snapshot(&self) -> MixerSnapshot {
        let bar = (self.total_beats / 4.0).floor() as u64 + 1;
        let beat_in_bar = ((self.total_beats.floor() as u64) % 4) as u8 + 1;
        let (phase, progress) = match &self.transition {
            Some(tr) => {
                let p = ((self.total_beats - tr.start_beat) / tr.total_beats).clamp(0.0, 1.0);
                (tr.phase, p as f32)
            }
            None => (TransitionPhase::Cruising, 0.0),
        };

        MixerSnapshot {
            master_bpm: self.master_bpm,
            bar,
            beat_in_bar,
            beat_phase: self.total_beats.fract() as f32,
            paused: self.paused,
            active_deck: self.active_deck,
            phase,
            transition_progress: progress,
            techno_bed_level: self.drum_bed.level(),
            techno_bed_intensity: self.config.techno_bed_intensity,
            queued_count: self.queue.len(),
            queued_tracks: self
                .queue
                .iter()
                .map(|t| QueuedTrackInfo {
                    title: t.metadata.title.clone(),
                    bpm: t.analysis.bpm,
                    key: t.analysis.key,
                    duration_secs: t.buffer.duration_secs(),
                    energy: t.analysis.energy,
                })
                .collect(),
            tracks_played: self.tracks_played,
            deck_a: snapshot_deck(&self.deck_a),
            deck_b: snapshot_deck(&self.deck_b),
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

        // Trigger new overlapping transition cleanly on a bar downbeat when MixOut approaches
        // or when the DJ hits MIX NOW.
        if self.transition.is_none()
            && curr_beat_floor != prev_beat_floor
            && curr_beat_floor.is_multiple_of(4)
        {
            self.maybe_start_transition(beat_phase);
        }

        // Update 4-phase KI/KI + FL transition automation curves.
        self.update_transition();

        // Mix Deck A + Deck B + optional 909 techno percussion bed into master bus.
        let a = self.deck_a.next_frame(self.master_bpm);
        let b = self.deck_b.next_frame(self.master_bpm);
        let bed = self.drum_bed.next_frame(beat_phase, self.master_bpm);

        let sum = [a[0] + b[0] + bed[0], a[1] + b[1] + bed[1]];
        let out = self.limiter.process(sum);
        self.meters.push(out);
        out
    }

    fn maybe_start_transition(&mut self, beat_phase: f64) {
        if self.queue.is_empty() {
            return;
        }

        let active = self.deck_ref(self.active_deck);
        let Some(current_track) = active.track() else {
            return;
        };

        let transition_secs =
            f64::from(self.config.transition_bars * 4) * (60.0 / f64::from(self.master_bpm));
        let pos = active.position_secs();
        let remaining = active.remaining_secs();
        let mix_out = current_track.mix_out_secs();

        let reached_cap = self.max_track_play_secs.is_some_and(|cap| {
            let played_beats = self.total_beats - self.current_track_started_beat;
            let played_secs = played_beats * (60.0 / f64::from(self.master_bpm));
            played_secs >= cap
        });

        let should_mix = self.force_mix_now
            || pos >= mix_out
            || remaining <= transition_secs + 2.0
            || reached_cap
            || active.is_finished();
        if !should_mix {
            return;
        }
        self.force_mix_now = false;

        let Some(next_track) = self.queue.pop_front() else {
            return;
        };

        let from_deck = self.active_deck;
        let to_deck = if from_deck == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        };

        let next_intro = next_track.intro_secs();
        let target_bpm = clamp_bpm_to_window(next_track.analysis.bpm, self.config.bpm_window);

        let incoming = self.deck_mut(to_deck);
        incoming.load(next_track, next_intro);
        incoming.align_to_beat_phase(beat_phase);
        incoming.snap_fader(0.0);
        // Enter in the background: Sub/Kick completely killed so kicks NEVER clash!
        incoming.set_bands(BandGains {
            sub: 0.0,
            low_mid: 0.25,
            mid: 0.20,
            high: 0.35,
        });
        incoming.set_filter(0.55);
        incoming.play();

        self.tracks_played += 1;
        self.transition = Some(ActiveTransition {
            from_deck,
            to_deck,
            start_beat: self.total_beats,
            total_beats: f64::from(self.config.transition_bars.max(8) * 4),
            start_bpm: self.master_bpm,
            target_bpm,
            fl_loop_engaged: false,
            roll_halved: false,
            bass_swapped: false,
            phase: TransitionPhase::TeaseInBackground,
        });
    }

    fn update_transition(&mut self) {
        let Some(mut tr) = self.transition.take() else {
            self.drum_bed.set_level(0.0);
            return;
        };

        let elapsed = (self.total_beats - tr.start_beat).max(0.0);
        let p = (elapsed / tr.total_beats).clamp(0.0, 1.0) as f32;

        // Smooth DJ pitch-fader tempo glide from outgoing BPM toward incoming BPM.
        self.master_bpm = tr.start_bpm + (tr.target_bpm - tr.start_bpm) * smoothstep(p);

        let fl_beats = self.config.fl_loop_beats;
        let bed_max = self.config.techno_bed_intensity;
        let master_bpm = self.master_bpm;

        if p < 0.375 {
            // PHASE 1 (Bars 1..6): TEASE IN BACKGROUND
            // Outgoing plays full energy; incoming blooms softly in the background with ZERO sub.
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
                mid: 0.20 + 0.45 * t,
                high: 0.35 + 0.45 * t,
            });
            in_deck.set_filter(0.55 - 0.35 * t);
            self.drum_bed.set_level(bed_max * 0.25 * t);
        } else if p < 0.625 {
            // PHASE 2 (Bars 7..10): FL BEAT BREAK & KICK LOOP HOLD
            // Outgoing engages a beat-locked FL loop keeping kicks/beats pumping while stripping vocals,
            // letting the incoming Hindi/techno melody & vocals take center stage!
            tr.phase = TransitionPhase::FlKickLoopBreak;
            let t = (p - 0.375) / 0.25;

            if !tr.fl_loop_engaged {
                self.deck_mut(tr.from_deck)
                    .engage_fl_beat_loop(fl_beats, 0.35);
                tr.fl_loop_engaged = true;
            }

            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_loop_kick_isolation(0.35 + 0.45 * t);
            out_deck.set_bands(BandGains {
                sub: 1.0,
                low_mid: 0.85 - 0.25 * t,
                mid: 0.65 - 0.45 * t, // carve space for incoming vocals!
                high: 0.80 - 0.25 * t,
            });
            out_deck.set_delay(0.15 + 0.20 * t, 0.48, master_bpm);

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(0.80 + 0.20 * t);
            in_deck.set_bands(BandGains {
                sub: 0.0, // still zero sub until the downbeat swap!
                low_mid: 0.60 + 0.30 * t,
                mid: 0.65 + 0.30 * t,
                high: 0.80 + 0.20 * t,
            });
            in_deck.set_filter(0.20 * (1.0 - t));

            // Reinforce with driving 909 techno kick/hat groove so energy never dips!
            self.drum_bed.set_level(bed_max * (0.25 + 0.75 * t));
        } else if p < 0.75 {
            // PHASE 3 (Bars 11..12): KI/KI TENSION BUILD -> HALVED FL LOOP ROLL -> BASS SWAP!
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
                mid: 0.20,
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
        } else if p < 1.0 {
            // PHASE 4 (Bars 13..16): DOWNBEAT BASS SWAP & GHOST ECHO RIDE-OUT
            tr.phase = TransitionPhase::GhostRideOut;
            let t = (p - 0.75) / 0.25;

            if !tr.bass_swapped {
                // Exact downbeat bass swap: incoming slams full sub/kick, outgoing cuts sub immediately!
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
                mid: 0.25 * (1.0 - t),
                high: 0.55 * (1.0 - t),
            });
            out_deck.set_filter(0.45 + 0.45 * t);
            out_deck.set_delay(0.55 * (1.0 - t), 0.62 * (1.0 - t * 0.5), master_bpm);
            out_deck.set_fader((1.0 - t).powf(1.4));

            // Fade 909 drum bed out cleanly as incoming track's kick takes full ownership.
            self.drum_bed.set_level(bed_max * (1.0 - t));
        } else {
            // TRANSITION COMPLETE
            let out_deck = self.deck_mut(tr.from_deck);
            out_deck.set_fader(0.0);
            out_deck.set_delay(0.0, 0.35, master_bpm);
            out_deck.stop();

            let in_deck = self.deck_mut(tr.to_deck);
            in_deck.set_fader(1.0);
            in_deck.set_bands(BandGains::unity());
            in_deck.set_filter(0.0);

            self.active_deck = tr.to_deck;
            self.drum_bed.set_level(0.0);
            return;
        }

        self.transition = Some(tr);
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
    // Never stretch more than ±10% away from a track's natural tempo so Hindi vocals stay natural
    // and the beat clock stays strictly phase-locked with the track!
    let target = b.clamp(window.0, window.1);
    target.clamp(b * 0.90, b * 1.10)
}

fn smoothstep(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn snapshot_deck(deck: &AudioDeck) -> DeckSnapshot {
    match deck.track() {
        Some(t) => DeckSnapshot {
            id: deck.id,
            title: Some(t.metadata.title.clone()),
            bpm: Some(t.analysis.bpm),
            key: Some(t.analysis.key),
            position_secs: deck.position_secs(),
            duration_secs: t.buffer.duration_secs(),
            drop_secs: t.metadata.first_cue(CueKind::Drop).map(|c| c.position_secs),
            mix_out_secs: Some(t.mix_out_secs()),
            playing: deck.is_playing(),
            looping: deck.is_looping(),
            bands: deck.bands(),
            filter_knob: deck.filter_knob(),
        },
        None => DeckSnapshot {
            id: deck.id,
            title: None,
            bpm: None,
            key: None,
            position_secs: 0.0,
            duration_secs: 0.0,
            drop_secs: None,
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

        // Render ~38 seconds of audio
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
}
