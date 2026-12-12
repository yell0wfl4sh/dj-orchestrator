use std::sync::Arc;

use dj_core::deck::DeckId;
use dj_core::track::TrackMetadata;

use crate::analysis::TrackAnalysis;
use crate::dsp::{BandGains, Biquad, DjFilter, DubDelay, FourBandIsolator};
use crate::slicer::BeatLoopSlice;
use crate::stems::{ArrangementSection, BeatGrid, StemBuffers, StemGains, StemWaveforms};
use crate::{sample_cubic, AudioBuffer, ENGINE_SAMPLE_RATE};

/// Loaded audio track ready for zero-allocation real-time playback on a deck.
///
/// Supports full 4-stem studio playback (`drums`, `bass`, `vocals`, `other`) with exact
/// tracked `BeatGrid` timestamps, or graceful fallback to a single stereo `AudioBuffer`.
#[derive(Debug, Clone)]
pub struct LoadedTrack {
    pub metadata: TrackMetadata,
    pub analysis: TrackAnalysis,
    pub buffer: Arc<AudioBuffer>,
    pub stems: Option<StemBuffers>,
    pub beat_grid: BeatGrid,
    pub sections: Vec<ArrangementSection>,
    pub stem_waveforms: Option<StemWaveforms>,
}

impl LoadedTrack {
    pub fn from_stereo(
        metadata: TrackMetadata,
        analysis: TrackAnalysis,
        buffer: Arc<AudioBuffer>,
    ) -> Self {
        let beat_grid = BeatGrid::from_constant(analysis.bpm, analysis.first_beat_secs);
        Self {
            metadata,
            analysis,
            buffer,
            stems: None,
            beat_grid,
            sections: Vec::new(),
            stem_waveforms: None,
        }
    }

    pub fn has_stems(&self) -> bool {
        self.stems.is_some()
    }

    pub fn mix_out_secs(&self) -> f64 {
        self.analysis.mix_out_secs
    }

    pub fn intro_secs(&self) -> f64 {
        self.analysis.pick_in_secs
    }

    pub fn drop_secs(&self) -> f64 {
        self.analysis.drop_secs
    }

    /// Computes an exact bar-aligned, phrase-safe entry point so the track's true high-impact Drop
    /// (or first Chorus drop when preceded by a groove build!) lands cleanly on the downbeat Bass
    /// Swap — NEVER starting in a 20s beatless ambient intro and NEVER dropping the needle mid-word!
    pub fn drop_aligned_entry_secs(&self, tease_beats: f64, skip_slow_intros: bool) -> f64 {
        let beat_secs = 60.0 / f64::from(self.analysis.bpm.max(60.0));
        let bv = &self.analysis.bar_vocal_level;
        let bd = &self.analysis.bar_kick_level;
        let bc = &self.analysis.bar_is_chorus;

        // 1) Resolve true club impact target: if `drop_secs` is an early instrumental/SFX hit
        //    followed within <= 12 bars by the track's first real CHORUS backed by steady drums,
        //    target that Chorus Drop so the pre-chorus groove builds directly into Bar 13 Beat 1!
        let mut target_drop_secs = self.analysis.drop_secs;
        if skip_slow_intros && bc.len() >= 10 && bd.len() >= 10 {
            let d_bar = self
                .analysis
                .bar_index_at(self.analysis.drop_secs)
                .min(bc.len() - 1);
            if !bc[d_bar] {
                let search_hi = (d_bar + 12).min(bc.len() - 1);
                if let Some(chor_bar) = ((d_bar + 1)..=search_hi).find(|&b| bc[b]) {
                    let pre_lo = chor_bar.saturating_sub(4);
                    let pre_avg_d = bd[pre_lo..chor_bar].iter().sum::<f32>()
                        / (chor_bar - pre_lo).max(1) as f32;
                    if pre_avg_d >= 0.40 {
                        target_drop_secs = self
                            .beat_grid
                            .beat_times
                            .get(chor_bar * 4)
                            .copied()
                            .unwrap_or(
                                self.analysis.first_beat_secs + chor_bar as f64 * beat_secs * 4.0,
                            );
                    }
                }
            }
        }

        // 2) Compute earliest sustained groove floor (skip beatless ambient / SFX intros!)
        let mut floor = if skip_slow_intros {
            self.analysis.first_beat_secs
        } else {
            0.0
        };
        if skip_slow_intros && bd.len() >= 6 {
            if let Some(groove_bar) = (0..bd.len().saturating_sub(3))
                .find(|&b| bd[b] >= 0.35 && bd[b + 1] >= 0.35 && bd[b + 2] >= 0.35)
            {
                let g_secs = self
                    .beat_grid
                    .beat_times
                    .get(groove_bar * 4)
                    .copied()
                    .unwrap_or(self.analysis.first_beat_secs + groove_bar as f64 * beat_secs * 4.0);
                if g_secs <= target_drop_secs {
                    floor = floor.max(g_secs);
                }
            }
        }

        let desired = target_drop_secs - tease_beats * beat_secs;
        let raw_entry = if desired >= floor { desired } else { floor };
        let snapped = self
            .beat_grid
            .snap_to_bar(raw_entry)
            .clamp(0.0, (self.buffer.duration_secs() - 4.0).max(0.0));

        // 3) Phrase-boundary vocal guard: never drop the needle in the middle of an ongoing sung phrase!
        if bv.len() >= 8 {
            let b0 = self.analysis.bar_index_at(snapped).min(bv.len() - 1);
            let mid_phrase = bv[b0] >= 0.28 && b0 > 0 && bv[b0 - 1] >= 0.28;
            if mid_phrase {
                let floor_bar = self.analysis.bar_index_at(floor).min(bv.len() - 1);
                let lo = b0.saturating_sub(6).max(floor_bar);
                let hi = (b0 + 4).min(bv.len() - 1);
                let mut best_bar: Option<usize> = None;
                let mut best_cost = i32::MAX;
                for b in lo..=hi {
                    let is_inst = bv[b] < 0.22;
                    let is_phrase_start = b == 0 || bv[b - 1] < 0.25;
                    if is_inst || is_phrase_start {
                        let dist = (b as i32 - b0 as i32).abs() * 2 + if b > b0 { 1 } else { 0 };
                        let cost = dist + if is_inst { 0 } else { 1 };
                        if cost < best_cost {
                            best_cost = cost;
                            best_bar = Some(b);
                        }
                    }
                }
                if let Some(clean_b) = best_bar {
                    let bar_t = self
                        .beat_grid
                        .beat_times
                        .get(clean_b * 4)
                        .copied()
                        .unwrap_or(
                            self.analysis.first_beat_secs + clean_b as f64 * beat_secs * 4.0,
                        );
                    return bar_t.clamp(0.0, (self.buffer.duration_secs() - 4.0).max(0.0));
                }
            }
        }
        snapped
    }
}

#[derive(Debug, Clone)]
struct StemLoopSet {
    drums: BeatLoopSlice,
    bass: BeatLoopSlice,
    other: BeatLoopSlice,
}

/// Real-time vocal-purity & playback parameters passed per sample from the mixer to each deck.
#[derive(Debug, Clone, Copy)]
pub struct DeckPlaybackParams {
    /// Target BPM assigned to this specific deck (locked independently of master BPM glides!).
    pub deck_bpm: f32,
    /// Active instrumental sidechain ducking depth (`0.0..=0.65`).
    pub sidechain_depth: f32,
    /// Current quarter-note beat phase (`0.0..1.0`) driving rhythmic bass/other ducking.
    pub drum_phase: f64,
    /// Maximum allowed varispeed pitch shift on vocals (percent, `0.0..=3.0`).
    pub max_vocal_pitch_shift_pct: f32,
    /// Sidechain depth multiplier on the isolated vocal stem (`0.0..=0.05`, default `0.0`).
    pub vocal_sidechain_amount: f32,
    /// When `true`, `stems.vocals` bypasses `DjFilter` and `FourBandIsolator` completely.
    pub vocal_filter_bypass: bool,
    /// When `true`, locks `current_rate` bit-for-bit constant whenever vocals are audible.
    pub vocal_glide_lock: bool,
    /// Natural studio vocal lowpass air cutoff in Hz (`11_000..=16_000`).
    pub vocal_air_hz: f32,
}

impl Default for DeckPlaybackParams {
    fn default() -> Self {
        Self {
            deck_bpm: 120.0,
            sidechain_depth: 0.0,
            drum_phase: 0.0,
            max_vocal_pitch_shift_pct: 2.0,
            vocal_sidechain_amount: 0.0,
            vocal_filter_bypass: true,
            vocal_glide_lock: true,
            vocal_air_hz: 13_500.0,
        }
    }
}

/// Real-time 4-stem FL-Studio stereo DJ deck with rock-steady constant-rate playback (zero
/// beat-to-beat pitch wobble!), pure studio vocal bus (filter-bypassed, zero vocal sidechain),
/// vocal-free FL stem looping, 24 dB/oct drums kick-cut HPF, 12 dB/oct bass sub-cut HPF,
/// 4-band LR4 isolator, smooth DJ filter, and BPM-lockable dub delay.
#[derive(Debug, Clone)]
pub struct AudioDeck {
    pub id: DeckId,
    track: Option<LoadedTrack>,
    playhead: f64,
    playing: bool,
    fader: f32,
    target_fader: f32,
    fader_smooth: f32,
    vocal_smooth_open: f32,
    stem_current: StemGains,
    stem_target: StemGains,
    /// User-controlled per-stem FL mutes `[drums, bass, vocals, other]` (`true` = muted).
    stem_mutes: [bool; 4],
    /// 24 dB/oct (cascaded 2-stage) 185 Hz HPF on `drums` when 909 kick replaces original kick.
    drums_hpf1: Biquad,
    drums_hpf2: Biquad,
    /// Smooth 12 dB/oct 105 Hz HPF on `bass` — preserves warm 115–240 Hz bass body while clearing <100 Hz sub mud!
    bass_hpf1: Biquad,
    /// Transparent studio vocal polish: airy top-end LP (`vocal_air_hz`), gentle 3.6 kHz de-harsh, warm 280 Hz body.
    vocals_deharsh_lp: Biquad,
    vocal_air_hz_cached: f32,
    vocals_deharsh_eq: Biquad,
    vocals_warm_eq: Biquad,
    vocal_comp_env: f32,
    vocal_comp_atk: f32,
    vocal_comp_rel: f32,
    /// Rock-steady constant playback rate (ZERO beat-to-beat local_bpm wobble!).
    current_rate: f64,
    /// Smooth vocal-boundary unmute gate: waits for a real breath pause before fading vocals in over ~85 ms.
    vocal_gate_open: bool,
    vocal_gate_wait_samples: u32,
    vocal_quiet_samples: u32,
    vocal_env_fast: f32,
    /// Subtle 2.6 kHz vocal-pocket carve on `other` melody when vocals are present.
    other_vocal_carve: Biquad,
    isolator: FourBandIsolator,
    filter: DjFilter,
    delay: DubDelay,
    active_loop: Option<BeatLoopSlice>,
    active_stem_loop: Option<StemLoopSet>,
}

impl AudioDeck {
    pub fn new(id: DeckId) -> Self {
        let sr = ENGINE_SAMPLE_RATE as f32;
        Self {
            id,
            track: None,
            playhead: 0.0,
            playing: false,
            fader: 0.0,
            target_fader: 0.0,
            fader_smooth: 1.0 - (-1.0 / (0.015 * sr)).exp(),
            // Smooth ~85 ms fade-in for vocal entries so vocals NEVER snap in abruptly mid-word!
            vocal_smooth_open: 1.0 - (-1.0 / (0.085 * sr)).exp(),
            stem_current: StemGains::unity(),
            stem_target: StemGains::unity(),
            stem_mutes: [false; 4],
            // 24 dB/oct 185 Hz HPF kills 100% of competing <150 Hz kicks while PRESERVING
            // the original song's snappy 200-350 Hz snare/dhol/tabla groove body!
            drums_hpf1: Biquad::highpass(sr, 185.0, 0.707),
            drums_hpf2: Biquad::highpass(sr, 185.0, 0.707),
            bass_hpf1: Biquad::highpass(sr, 105.0, 0.707),
            vocals_deharsh_lp: Biquad::lowpass(sr, 13_500.0, 0.707),
            vocal_air_hz_cached: 13_500.0,
            vocals_deharsh_eq: Biquad::peaking_eq(sr, 3_600.0, 1.0, -1.2),
            vocals_warm_eq: Biquad::peaking_eq(sr, 280.0, 0.85, 0.8),
            vocal_comp_env: 0.0,
            vocal_comp_atk: 1.0 - (-1.0 / (0.018 * sr)).exp(),
            vocal_comp_rel: 1.0 - (-1.0 / (0.180 * sr)).exp(),
            current_rate: 1.0,
            vocal_gate_open: true,
            vocal_gate_wait_samples: 0,
            vocal_quiet_samples: 0,
            vocal_env_fast: 0.0,
            other_vocal_carve: Biquad::peaking_eq(sr, 2_600.0, 1.0, -1.8),
            isolator: FourBandIsolator::new(sr),
            filter: DjFilter::new(sr),
            delay: DubDelay::new(sr),
            active_loop: None,
            active_stem_loop: None,
        }
    }

    pub fn load(&mut self, track: LoadedTrack, start_secs: f64) -> Option<LoadedTrack> {
        let start_sample = (start_secs * f64::from(ENGINE_SAMPLE_RATE))
            .clamp(0.0, track.buffer.frames.len().saturating_sub(1) as f64);
        let prev = self.track.replace(track);
        self.playhead = start_sample;
        self.playing = false;
        self.active_loop = None;
        self.active_stem_loop = None;
        self.stem_target = StemGains::unity();
        self.stem_current = StemGains::unity();
        self.stem_mutes = [false; 4];
        self.drums_hpf1.reset();
        self.drums_hpf2.reset();
        self.bass_hpf1.reset();
        self.vocals_deharsh_lp.reset();
        self.vocals_deharsh_eq.reset();
        self.vocals_warm_eq.reset();
        self.vocal_comp_env = 0.0;
        self.current_rate = 0.0;
        self.vocal_gate_open = true;
        self.vocal_gate_wait_samples = 0;
        self.vocal_quiet_samples = 0;
        self.vocal_env_fast = 0.0;
        self.other_vocal_carve.reset();
        self.isolator.set_gains(BandGains::unity());
        self.isolator.reset();
        self.filter.set_knob(0.0);
        self.filter.reset();
        self.delay.set_send(0.0, 0.42);
        self.delay.reset();
        prev
    }

    pub fn track(&self) -> Option<&LoadedTrack> {
        self.track.as_ref()
    }

    pub fn has_stems(&self) -> bool {
        self.track.as_ref().is_some_and(LoadedTrack::has_stems)
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn is_looping(&self) -> bool {
        self.active_loop.is_some() || self.active_stem_loop.is_some()
    }

    pub fn play(&mut self) {
        if self.track.is_some() {
            self.playing = true;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.active_loop = None;
        self.active_stem_loop = None;
    }

    pub fn set_fader(&mut self, level: f32) {
        self.target_fader = level.clamp(0.0, 1.0);
    }

    pub fn snap_fader(&mut self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        self.fader = clamped;
        self.target_fader = clamped;
    }

    pub fn set_stem_gains(&mut self, gains: StemGains) {
        self.stem_target = StemGains {
            drums: if self.stem_mutes[0] {
                0.0
            } else {
                gains.drums.clamp(0.0, 1.5)
            },
            bass: if self.stem_mutes[1] {
                0.0
            } else {
                gains.bass.clamp(0.0, 1.5)
            },
            vocals: if self.stem_mutes[2] {
                0.0
            } else {
                gains.vocals.clamp(0.0, 1.5)
            },
            other: if self.stem_mutes[3] {
                0.0
            } else {
                gains.other.clamp(0.0, 1.5)
            },
            drums_kick_cut: gains.drums_kick_cut,
            bass_sub_cut: gains.bass_sub_cut,
        };
    }

    pub fn toggle_stem_mute(&mut self, stem_idx: usize) -> bool {
        if stem_idx < 4 {
            self.stem_mutes[stem_idx] = !self.stem_mutes[stem_idx];
            self.stem_mutes[stem_idx]
        } else {
            false
        }
    }

    pub fn stem_mutes(&self) -> [bool; 4] {
        self.stem_mutes
    }

    pub fn stem_gains(&self) -> StemGains {
        StemGains {
            drums_kick_cut: self.stem_target.drums_kick_cut,
            bass_sub_cut: self.stem_target.bass_sub_cut,
            ..self.stem_current
        }
    }

    pub fn set_bands(&mut self, gains: BandGains) {
        self.isolator.set_gains(gains);
    }

    pub fn bands(&self) -> BandGains {
        self.isolator.current_gains()
    }

    pub fn set_filter(&mut self, knob: f32) {
        self.filter.set_knob(knob);
    }

    pub fn filter_knob(&self) -> f32 {
        self.filter.knob()
    }

    pub fn set_delay(&mut self, send: f32, feedback: f32, master_bpm: f32) {
        self.delay.sync_bpm(master_bpm);
        self.delay.set_send(send, feedback);
    }

    /// Locks this deck's dub delay tap time to a constant BPM for zipper-free transition echo tails.
    pub fn lock_delay_bpm(&mut self, bpm: f32) {
        self.delay.lock_bpm(bpm);
    }

    pub fn unlock_delay_bpm(&mut self) {
        self.delay.unlock_bpm();
    }

    /// Returns the deck's current actual playback speed ratio (`1.000` = native studio pitch).
    pub fn current_rate(&self) -> f64 {
        if self.current_rate <= 0.0 {
            1.0
        } else {
            self.current_rate
        }
    }

    pub fn position_secs(&self) -> f64 {
        self.playhead / f64::from(ENGINE_SAMPLE_RATE)
    }

    /// Returns `(beat_phase_0_to_1, beat_in_bar_0_to_3)` directly from the loaded track's exact
    /// piecewise `BeatGrid` so live 909 kicks and sidechain pumping stay sample-locked to every beat!
    pub fn grid_beat_position(&self) -> Option<(f64, u8)> {
        let track = self.track.as_ref()?;
        let (phase, beat_in_bar, _local_bpm) = track.beat_grid.query(self.position_secs());
        Some((phase, beat_in_bar))
    }

    pub fn remaining_secs(&self) -> f64 {
        let Some(track) = &self.track else {
            return 0.0;
        };
        (track.buffer.duration_secs() - self.position_secs()).max(0.0)
    }

    pub fn is_finished(&self) -> bool {
        let Some(track) = &self.track else {
            return true;
        };
        !self.is_looping() && self.playhead >= track.buffer.frames.len() as f64
    }

    /// Engages an FL-style beat-locked loop.
    /// When real 4 stems are loaded, loops ONLY `drums + bass + other` (100% ZERO vocals bleed!).
    pub fn engage_fl_beat_loop(&mut self, loop_beats: f64, kick_isolation: f32) {
        self.engage_fl_tune_loop(None, loop_beats, kick_isolation);
    }

    pub fn engage_fl_tune_loop(
        &mut self,
        clean_source_secs: Option<f64>,
        loop_beats: f64,
        kick_isolation: f32,
    ) {
        let Some(track) = &self.track else {
            return;
        };
        let sr = f64::from(ENGINE_SAMPLE_RATE);
        let anchor_secs = clean_source_secs.unwrap_or_else(|| self.position_secs());
        let snapped_secs = track.beat_grid.snap_to_beat(anchor_secs);
        let (_, _, local_bpm) = track.beat_grid.query(snapped_secs);
        let beat_samples = sr * 60.0 / f64::from(local_bpm.clamp(65.0, 185.0));
        let aligned_start =
            (snapped_secs * sr).clamp(0.0, track.buffer.frames.len().saturating_sub(1024) as f64);

        if let Some(stems) = &track.stems {
            let mut drums = BeatLoopSlice::capture(
                &stems.drums.frames,
                aligned_start,
                beat_samples,
                loop_beats,
                ENGINE_SAMPLE_RATE as f32,
            );
            drums.set_kick_isolation(kick_isolation);
            let bass = BeatLoopSlice::capture(
                &stems.bass.frames,
                aligned_start,
                beat_samples,
                loop_beats,
                ENGINE_SAMPLE_RATE as f32,
            );
            let other = BeatLoopSlice::capture(
                &stems.other.frames,
                aligned_start,
                beat_samples,
                loop_beats,
                ENGINE_SAMPLE_RATE as f32,
            );
            self.active_stem_loop = Some(StemLoopSet { drums, bass, other });
            self.active_loop = None;
        } else {
            let mut slice = BeatLoopSlice::capture(
                &track.buffer.frames,
                aligned_start,
                beat_samples,
                loop_beats,
                ENGINE_SAMPLE_RATE as f32,
            );
            slice.set_kick_isolation(kick_isolation);
            self.active_loop = Some(slice);
            self.active_stem_loop = None;
        }
    }

    pub fn set_loop_kick_isolation(&mut self, amount: f32) {
        if let Some(loop_slice) = &mut self.active_loop {
            loop_slice.set_kick_isolation(amount);
        }
        if let Some(stem_loop) = &mut self.active_stem_loop {
            stem_loop.drums.set_kick_isolation(amount);
        }
    }

    pub fn halve_active_loop(&mut self) {
        if let Some(loop_slice) = &mut self.active_loop {
            loop_slice.halve_length();
        }
        if let Some(stem_loop) = &mut self.active_stem_loop {
            stem_loop.drums.halve_length();
            stem_loop.bass.halve_length();
            stem_loop.other.halve_length();
        }
    }

    pub fn release_loop(&mut self) {
        self.active_loop = None;
        self.active_stem_loop = None;
    }

    /// Aligns the deck's playhead phase AND bar downbeat (`beat_in_bar`) directly to the master
    /// groove so Beat 1 of the incoming song lands on the exact millisecond of Beat 1 of the mix!
    pub fn align_to_beat_and_bar(&mut self, master_beat_phase: f64, master_beat_in_bar: u8) {
        let Some(track) = &self.track else {
            return;
        };
        let sr = f64::from(ENGINE_SAMPLE_RATE);
        let snapped = track
            .beat_grid
            .snap_to_beat_in_bar(self.position_secs(), master_beat_in_bar);
        let (_, _, local_bpm) = track.beat_grid.query(snapped);
        let beat_secs = 60.0 / f64::from(local_bpm.clamp(65.0, 185.0));
        let synced_secs = snapped + master_beat_phase * beat_secs;
        self.playhead =
            (synced_secs * sr).clamp(0.0, track.buffer.frames.len().saturating_sub(1) as f64);
    }

    /// Generates one stereo frame pitch-matched to `master_bpm` using default vocal-purity rules.
    #[inline]
    pub fn next_frame(&mut self, master_bpm: f32) -> [f32; 2] {
        self.next_frame_with_params(DeckPlaybackParams {
            deck_bpm: master_bpm,
            ..DeckPlaybackParams::default()
        })
    }

    #[inline]
    pub fn next_frame_with_sidechain(
        &mut self,
        master_bpm: f32,
        sidechain_depth: f32,
        drum_phase: f64,
    ) -> [f32; 2] {
        self.next_frame_with_params(DeckPlaybackParams {
            deck_bpm: master_bpm,
            sidechain_depth,
            drum_phase,
            ..DeckPlaybackParams::default()
        })
    }

    /// Generates one stereo frame enforcing constant-rate vocal playback, vocal filter bypass,
    /// zero vocal sidechain pumping, and natural studio vocal polish.
    #[inline]
    pub fn next_frame_with_params(&mut self, params: DeckPlaybackParams) -> [f32; 2] {
        let c = self.fader_smooth;
        self.fader += (self.target_fader - self.fader) * c;
        self.stem_current.drums += (self.stem_target.drums - self.stem_current.drums) * c;
        self.stem_current.bass += (self.stem_target.bass - self.stem_current.bass) * c;
        self.stem_current.other += (self.stem_target.other - self.stem_current.other) * c;

        // Smooth vocal-boundary unmute gate:
        // If mixer muted vocals (`target <= 0.03`), arm gate (`vocal_gate_open = false`).
        // When mixer later wants vocals IN (`target >= 0.08`), open immediately on a clean breath
        // (or smoothly fade in over ~85 ms after breath/timeout — NEVER a harsh 12 ms mid-word pop!).
        if self.stem_target.vocals <= 0.03 {
            self.vocal_gate_open = false;
            self.vocal_gate_wait_samples = 0;
            self.vocal_quiet_samples = 0;
            self.stem_current.vocals += (self.stem_target.vocals - self.stem_current.vocals) * c;
        } else if self.vocal_gate_open {
            let vc = if self.stem_target.vocals > self.stem_current.vocals {
                self.vocal_smooth_open
            } else {
                c
            };
            self.stem_current.vocals += (self.stem_target.vocals - self.stem_current.vocals) * vc;
        } else {
            self.vocal_gate_wait_samples = self.vocal_gate_wait_samples.saturating_add(1);
            if self.vocal_env_fast < 0.022 {
                self.vocal_quiet_samples = self.vocal_quiet_samples.saturating_add(1);
            } else {
                self.vocal_quiet_samples = 0;
            }
            // Open cleanly once we hear >= 35 ms of breath (or instant on start before audio enters),
            // or after 1.6s max safety cap with gentle 85 ms musical fade-in!
            let clean_breath = self.vocal_quiet_samples >= (ENGINE_SAMPLE_RATE / 28)
                || (self.vocal_gate_wait_samples <= 4 && self.vocal_env_fast < 0.025);
            let safety_cap = self.vocal_gate_wait_samples > (ENGINE_SAMPLE_RATE * 8) / 5;
            if clean_breath || safety_cap {
                self.vocal_gate_open = true;
                self.vocal_gate_wait_samples = 0;
                self.vocal_quiet_samples = 0;
            }
            let effective_v_target = if self.vocal_gate_open {
                self.stem_target.vocals
            } else {
                0.0
            };
            self.stem_current.vocals +=
                (effective_v_target - self.stem_current.vocals) * self.vocal_smooth_open;
        }

        if !self.playing {
            let tail = self.delay.process([0.0, 0.0]);
            return [tail[0] * 0.6, tail[1] * 0.6];
        }

        let Some(track) = &self.track else {
            return [0.0, 0.0];
        };

        // ROCK-STEADY CONSTANT STUDIO PLAYBACK RATE (ZERO beat-to-beat local_bpm varispeed wobble!):
        // Uses the track's true global multi-bar BPM, capped strictly at +-max_vocal_pitch_shift_pct,
        // and completely frozen whenever vocals are audible and vocal_glide_lock is enabled!
        let base_bpm = track.analysis.bpm.clamp(55.0, 200.0);
        let max_shift = f64::from((params.max_vocal_pitch_shift_pct / 100.0).clamp(0.0, 0.035));
        let target_rate = (f64::from(params.deck_bpm) / f64::from(base_bpm))
            .clamp(1.0 - max_shift, 1.0 + max_shift);
        let vocals_audible = self.stem_current.vocals > 0.02 && self.fader > 0.02;
        if self.current_rate <= 0.0 {
            self.current_rate = target_rate;
        } else if !(params.vocal_glide_lock && vocals_audible) {
            self.current_rate += (target_rate - self.current_rate) * 0.0005;
        }
        let rate = self.current_rate;
        let gain = track.analysis.auto_gain;

        // Smooth musical sidechain envelope keyed to the 909 kick (carves bass & subtle other ONLY!)
        let sidechain_depth = params.sidechain_depth;
        let sc_pulse = if sidechain_depth > 0.005 {
            (-((params.drum_phase as f32) * 7.5)).exp()
        } else {
            0.0
        };

        // Hot-update studio vocal air lowpass if `rules.md` changed `vocal_air_hz`
        let air_hz = params.vocal_air_hz.clamp(11_000.0, 16_000.0);
        if (air_hz - self.vocal_air_hz_cached).abs() > 100.0 {
            self.vocal_air_hz_cached = air_hz;
            self.vocals_deharsh_lp
                .set_lowpass(ENGINE_SAMPLE_RATE as f32, air_hz, 0.707);
        }

        if let Some(stem_loop) = &mut self.active_stem_loop {
            // 4-stem FL Loop: VOCALS are 100% muted inside loops so words NEVER stutter!
            let mut d = stem_loop.drums.next_frame(rate);
            if self.stem_target.drums_kick_cut {
                d = self.drums_hpf2.process(self.drums_hpf1.process(d));
            }
            let mut b = stem_loop.bass.next_frame(rate);
            if self.stem_target.bass_sub_cut {
                b = self.bass_hpf1.process(b);
            }
            let o = stem_loop.other.next_frame(rate);
            let gd = self.stem_current.drums;
            let gb =
                self.stem_current.bass * (1.0 - sidechain_depth * 1.65 * sc_pulse).clamp(0.25, 1.0);
            let go = self.stem_current.other
                * (1.0 - sidechain_depth * 0.42 * sc_pulse).clamp(0.72, 1.0);
            let raw = [
                (d[0] * gd + b[0] * gb + o[0] * go) * gain,
                (d[1] * gd + b[1] * gb + o[1] * go) * gain,
            ];
            let eqed = self.isolator.process(raw);
            let filtered = self.filter.process(eqed);
            let with_fader = [filtered[0] * self.fader, filtered[1] * self.fader];
            return self.delay.process(with_fader);
        }

        if let Some(stems) = &track.stems {
            let mut d = sample_cubic(&stems.drums.frames, self.playhead);
            if self.stem_target.drums_kick_cut {
                d = self.drums_hpf2.process(self.drums_hpf1.process(d));
            }
            let mut b = sample_cubic(&stems.bass.frames, self.playhead);
            if self.stem_target.bass_sub_cut {
                b = self.bass_hpf1.process(b);
            }
            let v_raw = sample_cubic(&stems.vocals.frames, self.playhead);
            let v_leveled = [v_raw[0] * gain, v_raw[1] * gain];

            // Track fast ~30 ms leveled vocal envelope BEFORE gating so quiet/loud tracks match!
            let v_abs = v_leveled[0].abs().max(v_leveled[1].abs());
            let env_c = if v_abs > self.vocal_env_fast {
                0.015
            } else {
                0.0012
            };
            self.vocal_env_fast += (v_abs - self.vocal_env_fast) * env_c;

            // Natural studio vocal polish (airy 13.5 kHz LP, gentle -1.2 dB @ 3.6 kHz, +0.8 dB @ 280 Hz)
            let v_eq = self.vocals_warm_eq.process(
                self.vocals_deharsh_eq
                    .process(self.vocals_deharsh_lp.process(v_leveled)),
            );
            // Relaxed transparent vocal leveling compressor (1.8:1, 18ms/180ms, thresh=0.38) — ZERO chatter!
            let v_det = v_eq[0].abs().max(v_eq[1].abs());
            let v_coeff = if v_det > self.vocal_comp_env {
                self.vocal_comp_atk
            } else {
                self.vocal_comp_rel
            };
            self.vocal_comp_env += (v_det - self.vocal_comp_env) * v_coeff;
            let v_thresh = 0.38_f32;
            let v_comp = if self.vocal_comp_env > v_thresh {
                let over_db = 20.0 * (self.vocal_comp_env / v_thresh).log10();
                let gr_db = over_db * (1.0 - 1.0 / 1.8);
                10.0_f32.powf(-gr_db / 20.0)
            } else {
                1.0
            };
            let v = [v_eq[0] * v_comp, v_eq[1] * v_comp];

            let o_raw = sample_cubic(&stems.other.frames, self.playhead);
            // Carve a gentle 2.6 kHz pocket in `other` when vocals are active so lyrics sit effortlessly upfront!
            let o = if self.stem_current.vocals > 0.35 {
                self.other_vocal_carve.process(o_raw)
            } else {
                o_raw
            };

            self.playhead += rate;
            if self.playhead >= track.buffer.frames.len() as f64 {
                self.playing = false;
            }

            let gd = self.stem_current.drums;
            // Sidechain carves BASS & gentle OTHER ONLY; VOCALS obey vocal_sidechain_amount (default 0.0!)
            let gb =
                self.stem_current.bass * (1.0 - sidechain_depth * 1.65 * sc_pulse).clamp(0.25, 1.0);
            let go = self.stem_current.other
                * (1.0 - sidechain_depth * 0.42 * sc_pulse).clamp(0.72, 1.0);
            let v_sc = params.vocal_sidechain_amount.clamp(0.0, 0.05);
            let gv = self.stem_current.vocals
                * (1.0 - sidechain_depth * v_sc * sc_pulse).clamp(0.95, 1.0);

            let inst_leveled = [
                (d[0] * gd + b[0] * gb + o[0] * go) * gain,
                (d[1] * gd + b[1] * gb + o[1] * go) * gain,
            ];
            let voc_scaled = [v[0] * gv, v[1] * gv];

            let with_fader = if params.vocal_filter_bypass {
                // PURE STUDIO VOCAL BUS: instruments ride isolator + DJ filter; vocals stay 100% pure!
                let inst_eqed = self.isolator.process(inst_leveled);
                let inst_filtered = self.filter.process(inst_eqed);
                [
                    (inst_filtered[0] + voc_scaled[0]) * self.fader,
                    (inst_filtered[1] + voc_scaled[1]) * self.fader,
                ]
            } else {
                let sum = [
                    inst_leveled[0] + voc_scaled[0],
                    inst_leveled[1] + voc_scaled[1],
                ];
                let eqed = self.isolator.process(sum);
                let filtered = self.filter.process(eqed);
                [filtered[0] * self.fader, filtered[1] * self.fader]
            };
            return self.delay.process(with_fader);
        }

        // Stereo fallback (no stems): cap ducking tightly when vocals are active so voices never pump!
        let raw = if let Some(loop_slice) = &mut self.active_loop {
            let s = loop_slice.next_frame(rate);
            let duck = (1.0 - sidechain_depth * 0.65 * sc_pulse).clamp(0.55, 1.0);
            [s[0] * duck, s[1] * duck]
        } else {
            let pos_secs = self.position_secs();
            let s = sample_cubic(&track.buffer.frames, self.playhead);
            self.playhead += rate;
            if self.playhead >= track.buffer.frames.len() as f64 {
                self.playing = false;
            }
            let stereo_duck_cap = if track.analysis.is_vocal_active(pos_secs) {
                0.15
            } else {
                0.45
            };
            let duck = (1.0 - (sidechain_depth * sc_pulse).min(stereo_duck_cap)).clamp(0.55, 1.0);
            [s[0] * duck, s[1] * duck]
        };

        let leveled = [raw[0] * gain, raw[1] * gain];
        let eqed = self.isolator.process(leveled);
        let filtered = self.filter.process(eqed);
        let with_fader = [filtered[0] * self.fader, filtered[1] * self.fader];
        self.delay.process(with_fader)
    }
}
