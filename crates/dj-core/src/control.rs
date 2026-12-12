use crate::deck::{DeckId, EqState};
use crate::track::TrackId;
use crate::transition::TransitionStyle;
use crate::Result;

/// Low-level control commands emitted by the orchestrator to a hardware or software backend.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlCommand {
    LoadTrack {
        deck: DeckId,
        track_id: TrackId,
        uri: String,
    },
    Seek {
        deck: DeckId,
        position_secs: f64,
    },
    SetTempo {
        deck: DeckId,
        bpm: f32,
    },
    SetEq {
        deck: DeckId,
        eq: EqState,
    },
    SetFader {
        deck: DeckId,
        level: f32,
    },
    Play {
        deck: DeckId,
    },
    Pause {
        deck: DeckId,
    },
    SetCrossfader {
        /// `-1.0` = full left (Deck A/C), `0.0` = center, `1.0` = full right (Deck B/D).
        position: f32,
    },
    TriggerTransition {
        from: DeckId,
        to: DeckId,
        style: TransitionStyle,
        duration_bars: u16,
    },
}

/// Output bridge that executes [`ControlCommand`]s on a DJ deck, MIDI controller, OSC endpoint, or audio engine.
pub trait ControlBackend {
    fn execute(&mut self, command: ControlCommand) -> Result<()>;
}

/// In-memory backend that records every emitted [`ControlCommand`] for tests and dry-run simulations.
#[derive(Debug, Default)]
pub struct MockControlBackend {
    commands: Vec<ControlCommand>,
}

impl MockControlBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn commands(&self) -> &[ControlCommand] {
        &self.commands
    }

    pub fn clear(&mut self) {
        self.commands.clear();
    }
}

impl ControlBackend for MockControlBackend {
    fn execute(&mut self, command: ControlCommand) -> Result<()> {
        self.commands.push(command);
        Ok(())
    }
}
