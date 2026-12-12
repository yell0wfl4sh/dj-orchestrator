use std::fmt;

use crate::track::TrackId;

/// Logical DJ deck slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DeckId {
    A,
    B,
    C,
    D,
}

impl fmt::Display for DeckId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::A => f.write_str("Deck A"),
            Self::B => f.write_str("Deck B"),
            Self::C => f.write_str("Deck C"),
            Self::D => f.write_str("Deck D"),
        }
    }
}

/// Playback lifecycle state of a deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckState {
    Empty,
    Cued,
    Playing,
    Paused,
}

/// Three-band isolator/EQ values normalized to `0.0..=1.0` (`0.5` is neutral/12 o'clock).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqState {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

impl EqState {
    pub fn neutral() -> Self {
        Self {
            low: 0.5,
            mid: 0.5,
            high: 0.5,
        }
    }

    pub fn low_cut() -> Self {
        Self {
            low: 0.0,
            mid: 0.5,
            high: 0.5,
        }
    }
}

impl Default for EqState {
    fn default() -> Self {
        Self::neutral()
    }
}

/// Runtime state of an individual DJ deck.
#[derive(Debug, Clone, PartialEq)]
pub struct Deck {
    pub id: DeckId,
    pub state: DeckState,
    pub loaded_track: Option<TrackId>,
    pub position_secs: f64,
    /// Target playback BPM after pitch adjustment.
    pub tempo_bpm: Option<f32>,
    /// Channel fader level in `0.0..=1.0`.
    pub fader: f32,
    pub eq: EqState,
}

impl Deck {
    pub fn new(id: DeckId) -> Self {
        Self {
            id,
            state: DeckState::Empty,
            loaded_track: None,
            position_secs: 0.0,
            tempo_bpm: None,
            fader: 0.0,
            eq: EqState::neutral(),
        }
    }

    pub fn load(&mut self, track_id: TrackId, bpm: f32, cue_secs: f64) {
        self.loaded_track = Some(track_id);
        self.tempo_bpm = Some(bpm);
        self.position_secs = cue_secs.max(0.0);
        self.state = DeckState::Cued;
    }

    pub fn play(&mut self) {
        if self.loaded_track.is_some() {
            self.state = DeckState::Playing;
        }
    }

    pub fn pause(&mut self) {
        if self.loaded_track.is_some() {
            self.state = DeckState::Paused;
        }
    }

    pub fn set_fader(&mut self, level: f32) {
        self.fader = level.clamp(0.0, 1.0);
    }
}
