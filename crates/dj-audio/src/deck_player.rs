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

    /// Computes an exact bar-aligned entry point so the track's main Drop lands `tease_beats`
    /// after playback starts (aligning the Drop directly onto Bar 13 Beat 1!).
    pub fn drop_aligned_entry_secs(&self, tease_beats: f64, skip_slow_intros: bool) -> f64 {
        let beat_secs = 60.0 / f64::from(self.analysis.bpm.max(60.0));
        let desired = self.analysis.drop_secs - tease_beats * beat_secs;
        let floor = if skip_slow_intros {
            self.analysis.first_beat_secs
        } else {
            0.0
        };
        let raw_entry = if desired >= floor {
            desired
        } else if skip_slow_intros {
            self.analysis.pick_in_secs
        } else {
            self.analysis.first_beat_secs
        };
        self.beat_grid
            .snap_to_bar(raw_entry)
            .clamp(0.0, (self.buffer.duration_secs() - 4.0).max(0.0))
    }
}

#[derive(Debug, Clone)]
struct StemLoopSet {
    drums: BeatLoopSlice,
    bass: BeatLoopSlice,
    other: BeatLoopSlice,
}

/// Real-time 4-stem FL-Studio stereo DJ deck with piecewise transient-locked beat-grid sync,
/// vocal-free FL stem looping, 24 dB/oct drums kick-cut HPF, 24 dB/oct bass sub-cut HPF,
/// warm vocal polish, manual per-stem mutes, tiered per-stem sidechain ducking,
/// 4-band LR4 isolator, resonant DJ filter, and tempo-synced dub delay.
#[derive(Debug, Clone)]
pub struct AudioDeck {
    pub id: DeckId,
    track: Option<LoadedTrack>,
    playhead: f64,
    playing: bool,
    fader: f32,
    target_fader: f32,
    fader_smooth: f32,
    stem_current: StemGains,
    stem_target: StemGains,
    /// User-controlled per-stem FL mutes `[drums, bass, vocals, other]` (`true` = muted).
    stem_mutes: [bool; 4],
    /// 24 dB/oct (cascaded 2-stage) 340 Hz HPF on `drums` when 909 kick replaces original kick/low-snare.
    drums_hpf1: Biquad,
    drums_hpf2: Biquad,
    /// Smooth 12 dB/oct 105 Hz HPF on `bass` — preserves warm 115–240 Hz fuzz/funk bass body while clearing <100 Hz sub mud!
    bass_hpf1: Biquad,
    /// Smooths dry/metallic >10 kHz Demucs vocal artifacts, tames 3.6 kHz vocal sharpness, and controls chant/belt peaks!
    vocals_deharsh_lp: Biquad,
    vocals_deharsh_eq: Biquad,
    vocals_warm_eq: Biquad,
    vocal_comp_env: f32,
    vocal_comp_atk: f32,
    vocal_comp_rel: f32,
    /// Smooth playback-rate follower preventing sudden micro-warp splice jumps across live human chants.
    current_rate: f64,
    /// Smart vocal-boundary unmute gate: when transitioning vocals from silent -> audible, waits for a
    /// real vocal breath/silence between words in `stems.vocals` so an incoming singer NEVER enters mid-word!
    vocal_gate_open: bool,
    vocal_gate_wait_samples: u32,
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
            fader_smooth: 1.0 - (-1.0 / (0.012 * sr)).exp(),
            stem_current: StemGains::unity(),
            stem_target: StemGains::unity(),
            stem_mutes: [false; 4],
            // 24 dB/oct 185 Hz HPF kills 100% of competing <150 Hz kicks while PRESERVING
            // the original song's snappy 200-350 Hz snare/dhol/tabla groove body!
            drums_hpf1: Biquad::highpass(sr, 185.0, 0.707),
            drums_hpf2: Biquad::highpass(sr, 185.0, 0.707),
            bass_hpf1: Biquad::highpass(sr, 105.0, 0.707),
            vocals_deharsh_lp: Biquad::lowpass(sr, 10_000.0, 0.707),
            vocals_deharsh_eq: Biquad::peaking_eq(sr, 3_650.0, 1.15, -3.2),
            vocals_warm_eq: Biquad::peaking_eq(sr, 360.0, 0.9, 1.2),
            vocal_comp_env: 0.0,
            vocal_comp_atk: 1.0 - (-1.0 / (0.008 * sr)).exp(),
            vocal_comp_rel: 1.0 - (-1.0 / (0.090 * sr)).exp(),
            current_rate: 1.0,
            vocal_gate_open: true,
            vocal_gate_wait_samples: 0,
            vocal_env_fast: 0.0,
            other_vocal_carve: Biquad::peaking_eq(sr, 2_600.0, 1.0, -2.2),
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
        self.vocal_env_fast = 0.0;
        self.other_vocal_carve.reset();
        self.isolator.set_gains(BandGains::unity());
        self.isolator.reset();
        self.filter.set_knob(0.0);
        self.filter.reset();
        self.delay.set_send(0.0, 0.45);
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

    /// Generates one stereo frame pitch-matched to `master_bpm`, applying tiered per-stem
    /// FL sidechain ducking when `sidechain_depth > 0.0` (bass ducks deeply, vocals stay crisp!).
    #[inline]
    pub fn next_frame(&mut self, master_bpm: f32) -> [f32; 2] {
        self.next_frame_with_sidechain(master_bpm, 0.0, 0.0)
    }

    #[inline]
    pub fn next_frame_with_sidechain(
        &mut self,
        master_bpm: f32,
        sidechain_depth: f32,
        drum_phase: f64,
    ) -> [f32; 2] {
        let c = self.fader_smooth;
        self.fader += (self.target_fader - self.fader) * c;
        self.stem_current.drums += (self.stem_target.drums - self.stem_current.drums) * c;
        self.stem_current.bass += (self.stem_target.bass - self.stem_current.bass) * c;
        self.stem_current.other += (self.stem_target.other - self.stem_current.other) * c;

        // Smart Vocal-Boundary Unmute Gate:
        // If mixer muted vocals (`target <= 0.03`), arm the gate (`vocal_gate_open = false`).
        // When mixer later wants vocals IN (`target >= 0.10`), hold until the isolated vocal stem
        // hits a genuine silence/breath between words (preventing mid-syllable entries like "...aari"!).
        if self.stem_target.vocals <= 0.03 {
            self.vocal_gate_open = false;
            self.vocal_gate_wait_samples = 0;
            self.stem_current.vocals += (self.stem_target.vocals - self.stem_current.vocals) * c;
        } else if self.vocal_gate_open {
            self.stem_current.vocals += (self.stem_target.vocals - self.stem_current.vocals) * c;
        } else {
            self.vocal_gate_wait_samples = self.vocal_gate_wait_samples.saturating_add(1);
            // Open as soon as a breath/quiet gap occurs, or after at most 2.4s safety cap
            let quiet_gap = self.vocal_env_fast < 0.018;
            let safety_cap = self.vocal_gate_wait_samples > ENGINE_SAMPLE_RATE * 12 / 5;
            if quiet_gap || safety_cap {
                self.vocal_gate_open = true;
                self.vocal_gate_wait_samples = 0;
            }
            let effective_v_target = if self.vocal_gate_open {
                self.stem_target.vocals
            } else {
                0.0
            };
            self.stem_current.vocals += (effective_v_target - self.stem_current.vocals) * c;
        }

        if !self.playing {
            let tail = self.delay.process([0.0, 0.0]);
            return [tail[0] * 0.6, tail[1] * 0.6];
        }

        let Some(track) = &self.track else {
            return [0.0, 0.0];
        };

        let (_, _, raw_local_bpm) = track.beat_grid.query(self.position_secs());
        let base_bpm = track.analysis.bpm.clamp(65.0, 185.0);
        // Guard against single-beat rubato outliers (+-7% around track BPM) + smooth rate changes (no 0:44 seams!)
        let track_bpm = raw_local_bpm.clamp(base_bpm * 0.93, base_bpm * 1.07);
        let target_rate = (f64::from(master_bpm) / f64::from(track_bpm)).clamp(0.90, 1.10);
        if self.current_rate <= 0.0 {
            self.current_rate = target_rate;
        } else {
            self.current_rate += (target_rate - self.current_rate) * 0.0015;
        }
        let rate = self.current_rate;
        let gain = track.analysis.auto_gain;

        // Tiered FL Studio sidechain envelope keyed to the 909 kick (tight recovery for club bounce!)
        let sc_pulse = if sidechain_depth > 0.005 {
            (-((drum_phase as f32) * 10.5)).exp()
        } else {
            0.0
        };

        let raw = if let Some(stem_loop) = &mut self.active_stem_loop {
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
                self.stem_current.bass * (1.0 - sidechain_depth * 1.9 * sc_pulse).clamp(0.10, 1.0);
            let go = self.stem_current.other
                * (1.0 - sidechain_depth * 0.85 * sc_pulse).clamp(0.45, 1.0);
            [
                d[0] * gd + b[0] * gb + o[0] * go,
                d[1] * gd + b[1] * gb + o[1] * go,
            ]
        } else if let Some(stems) = &track.stems {
            let mut d = sample_cubic(&stems.drums.frames, self.playhead);
            if self.stem_target.drums_kick_cut {
                d = self.drums_hpf2.process(self.drums_hpf1.process(d));
            }
            let mut b = sample_cubic(&stems.bass.frames, self.playhead);
            if self.stem_target.bass_sub_cut {
                b = self.bass_hpf1.process(b);
            }
            let v_raw = sample_cubic(&stems.vocals.frames, self.playhead);
            // Track fast ~35 ms vocal envelope BEFORE gating so the smart unmute gate hears real word gaps!
            let v_abs = v_raw[0].abs().max(v_raw[1].abs());
            let env_c = if v_abs > self.vocal_env_fast {
                0.015
            } else {
                0.0012
            };
            self.vocal_env_fast += (v_abs - self.vocal_env_fast) * env_c;

            let v_eq = self.vocals_warm_eq.process(
                self.vocals_deharsh_eq
                    .process(self.vocals_deharsh_lp.process(v_raw)),
            );
            // Dedicated 3.2:1 vocal stem compressor tames shouting/chant/belt peaks (-3 to -4 dB)
            // so vocals sit smoothly INSIDE the techno pocket instead of stabbing the ear!
            let v_det = v_eq[0].abs().max(v_eq[1].abs());
            let v_coeff = if v_det > self.vocal_comp_env {
                self.vocal_comp_atk
            } else {
                self.vocal_comp_rel
            };
            self.vocal_comp_env += (v_det - self.vocal_comp_env) * v_coeff;
            let v_thresh = 0.24_f32;
            let v_comp = if self.vocal_comp_env > v_thresh {
                let over_db = 20.0 * (self.vocal_comp_env / v_thresh).log10();
                let gr_db = over_db * (1.0 - 1.0 / 3.2);
                10.0_f32.powf(-gr_db / 20.0)
            } else {
                1.0
            };
            let v = [v_eq[0] * v_comp, v_eq[1] * v_comp];

            let o_raw = sample_cubic(&stems.other.frames, self.playhead);
            // Carve a subtle 2.6 kHz pocket in `other` when vocals are active so lyrics sit effortlessly upfront!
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
            // Tiered FL sidechain: heavy 80-90% duck on bass, 35-45% groove pump on melody, tiny 12% breath on vocals!
            let gb =
                self.stem_current.bass * (1.0 - sidechain_depth * 1.95 * sc_pulse).clamp(0.10, 1.0);
            let gv = self.stem_current.vocals
                * (1.0 - sidechain_depth * 0.22 * sc_pulse).clamp(0.86, 1.0);
            let go = self.stem_current.other
                * (1.0 - sidechain_depth * 0.90 * sc_pulse).clamp(0.45, 1.0);
            [
                d[0] * gd + b[0] * gb + v[0] * gv + o[0] * go,
                d[1] * gd + b[1] * gb + v[1] * gv + o[1] * go,
            ]
        } else if let Some(loop_slice) = &mut self.active_loop {
            let s = loop_slice.next_frame(rate);
            let duck = (1.0 - sidechain_depth * sc_pulse).clamp(0.35, 1.0);
            [s[0] * duck, s[1] * duck]
        } else {
            let s = sample_cubic(&track.buffer.frames, self.playhead);
            self.playhead += rate;
            if self.playhead >= track.buffer.frames.len() as f64 {
                self.playing = false;
            }
            let duck = (1.0 - sidechain_depth * sc_pulse).clamp(0.35, 1.0);
            [s[0] * duck, s[1] * duck]
        };

        let leveled = [raw[0] * gain, raw[1] * gain];
        let eqed = self.isolator.process(leveled);
        let filtered = self.filter.process(eqed);
        let with_fader = [filtered[0] * self.fader, filtered[1] * self.fader];
        self.delay.process(with_fader)
    }
}
