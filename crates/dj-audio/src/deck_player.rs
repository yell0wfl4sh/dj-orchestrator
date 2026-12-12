use std::sync::Arc;

use dj_core::deck::DeckId;
use dj_core::track::TrackMetadata;

use crate::analysis::TrackAnalysis;
use crate::dsp::{BandGains, DjFilter, DubDelay, FourBandIsolator};
use crate::slicer::BeatLoopSlice;
use crate::{sample_cubic, AudioBuffer, ENGINE_SAMPLE_RATE};

/// Loaded audio track ready for zero-allocation real-time playback on a deck.
#[derive(Debug, Clone)]
pub struct LoadedTrack {
    pub metadata: TrackMetadata,
    pub analysis: TrackAnalysis,
    pub buffer: Arc<AudioBuffer>,
}

impl LoadedTrack {
    pub fn mix_out_secs(&self) -> f64 {
        self.analysis.mix_out_secs
    }

    pub fn intro_secs(&self) -> f64 {
        self.analysis.pick_in_secs
    }

    pub fn drop_secs(&self) -> f64 {
        self.analysis.drop_secs
    }

    /// Computes a beat-aligned entry point so that the track's main Drop lands `tease_beats`
    /// after playback starts (aligning the Drop directly onto the downbeat Bass Swap!).
    pub fn drop_aligned_entry_secs(&self, tease_beats: f64, skip_slow_intros: bool) -> f64 {
        let beat_secs = 60.0 / f64::from(self.analysis.bpm.max(60.0));
        let desired = self.analysis.drop_secs - tease_beats * beat_secs;
        let floor = if skip_slow_intros {
            self.analysis.first_beat_secs
        } else {
            0.0
        };
        let entry = if desired >= floor {
            desired
        } else if skip_slow_intros {
            self.analysis.pick_in_secs
        } else {
            self.analysis.first_beat_secs
        };
        // Snap cleanly to the track's beat grid so Beat 1 hits dead-on!
        let beats_from_grid = ((entry - self.analysis.first_beat_secs) / beat_secs)
            .round()
            .max(0.0);
        (self.analysis.first_beat_secs + beats_from_grid * beat_secs)
            .clamp(0.0, (self.buffer.duration_secs() - 4.0).max(0.0))
    }
}

/// Real-time stereo DJ deck with pitch-sync resampling, FL beat loop slicer,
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
    isolator: FourBandIsolator,
    filter: DjFilter,
    delay: DubDelay,
    active_loop: Option<BeatLoopSlice>,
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
            isolator: FourBandIsolator::new(sr),
            filter: DjFilter::new(sr),
            delay: DubDelay::new(sr),
            active_loop: None,
        }
    }

    pub fn load(&mut self, track: LoadedTrack, start_secs: f64) {
        let start_sample = (start_secs * f64::from(ENGINE_SAMPLE_RATE))
            .clamp(0.0, track.buffer.frames.len().saturating_sub(1) as f64);
        self.track = Some(track);
        self.playhead = start_sample;
        self.playing = false;
        self.active_loop = None;
        self.isolator.set_gains(BandGains::unity());
        self.isolator.reset();
        self.filter.set_knob(0.0);
        self.filter.reset();
        self.delay.set_send(0.0, 0.45);
        self.delay.reset();
    }

    pub fn track(&self) -> Option<&LoadedTrack> {
        self.track.as_ref()
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn is_looping(&self) -> bool {
        self.active_loop.is_some()
    }

    pub fn play(&mut self) {
        if self.track.is_some() {
            self.playing = true;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.active_loop = None;
    }

    pub fn set_fader(&mut self, level: f32) {
        self.target_fader = level.clamp(0.0, 1.0);
    }

    pub fn snap_fader(&mut self, level: f32) {
        let clamped = level.clamp(0.0, 1.0);
        self.fader = clamped;
        self.target_fader = clamped;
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

    /// Returns `(beat_phase_0_to_1, beat_in_bar_0_to_3)` directly from the loaded track's analyzed
    /// beat grid so live 909 kicks and sidechain pumping stay sample-locked to the song!
    pub fn grid_beat_position(&self) -> Option<(f64, u8)> {
        let track = self.track.as_ref()?;
        let sr = f64::from(ENGINE_SAMPLE_RATE);
        let beat_samples = sr * 60.0 / f64::from(track.analysis.bpm.max(60.0));
        let first_beat = track.analysis.first_beat_secs * sr;
        let beats = (self.playhead - first_beat) / beat_samples;
        let phase = beats.rem_euclid(1.0);
        let beat_in_bar = (beats.floor().rem_euclid(4.0)) as u8;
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
        self.active_loop.is_none() && self.playhead >= track.buffer.frames.len() as f64
    }

    /// Engages an FL-style beat-locked loop captured cleanly from either the current beat boundary
    /// or a specific `clean_source_secs` instrumental tune/groove position (never chopping words!).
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
        let beat_samples = sr * 60.0 / f64::from(track.analysis.bpm.max(60.0));
        let first_beat = track.analysis.first_beat_secs * sr;

        let anchor_sample = match clean_source_secs {
            Some(secs) => secs * sr,
            None => self.playhead,
        };

        // Align loop capture cleanly to the nearest completed beat boundary.
        let beats_elapsed = ((anchor_sample - first_beat) / beat_samples)
            .floor()
            .max(0.0);
        let aligned_start = (first_beat + beats_elapsed * beat_samples)
            .clamp(0.0, track.buffer.frames.len().saturating_sub(1024) as f64);

        let mut slice = BeatLoopSlice::capture(
            &track.buffer.frames,
            aligned_start,
            beat_samples,
            loop_beats,
            ENGINE_SAMPLE_RATE as f32,
        );
        slice.set_kick_isolation(kick_isolation);
        self.active_loop = Some(slice);
    }

    pub fn set_loop_kick_isolation(&mut self, amount: f32) {
        if let Some(loop_slice) = &mut self.active_loop {
            loop_slice.set_kick_isolation(amount);
        }
    }

    pub fn halve_active_loop(&mut self) {
        if let Some(loop_slice) = &mut self.active_loop {
            loop_slice.halve_length();
        }
    }

    pub fn release_loop(&mut self) {
        self.active_loop = None;
    }

    /// Aligns the deck's playhead phase to match `master_beat_phase` (`0.0..1.0`) on Beat 1.
    pub fn align_to_beat_phase(&mut self, master_beat_phase: f64) {
        let Some(track) = &self.track else {
            return;
        };
        let sr = f64::from(ENGINE_SAMPLE_RATE);
        let beat_samples = sr * 60.0 / f64::from(track.analysis.bpm.max(60.0));
        let first_beat = track.analysis.first_beat_secs * sr;

        let beats_from_grid = ((self.playhead - first_beat) / beat_samples)
            .floor()
            .max(0.0);
        let synced = first_beat + (beats_from_grid + master_beat_phase) * beat_samples;
        self.playhead = synced.clamp(0.0, track.buffer.frames.len().saturating_sub(1) as f64);
    }

    /// Generates one stereo output frame pitch-matched to `master_bpm`.
    #[inline]
    pub fn next_frame(&mut self, master_bpm: f32) -> [f32; 2] {
        self.fader += (self.target_fader - self.fader) * self.fader_smooth;

        if !self.playing {
            // Let dub delay tail decay naturally even after pause!
            let tail = self.delay.process([0.0, 0.0]);
            return [tail[0] * 0.6, tail[1] * 0.6];
        }

        let Some(track) = &self.track else {
            return [0.0, 0.0];
        };

        let track_bpm = track.analysis.bpm.max(60.0);
        // Clamp tempo stretch to musical ±16% bounds (half/double time already folded in analysis).
        let rate = (f64::from(master_bpm) / f64::from(track_bpm)).clamp(0.84, 1.18);
        let gain = track.analysis.auto_gain;

        let raw = if let Some(loop_slice) = &mut self.active_loop {
            loop_slice.next_frame(rate)
        } else {
            let sample = sample_cubic(&track.buffer.frames, self.playhead);
            self.playhead += rate;
            if self.playhead >= track.buffer.frames.len() as f64 {
                self.playing = false;
            }
            sample
        };

        let leveled = [raw[0] * gain, raw[1] * gain];
        let eqed = self.isolator.process(leveled);
        let filtered = self.filter.process(eqed);
        let with_fader = [filtered[0] * self.fader, filtered[1] * self.fader];
        self.delay.process(with_fader)
    }
}
