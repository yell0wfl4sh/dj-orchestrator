use std::fmt;

use crate::deck::DeckId;
use crate::track::TrackId;
use crate::{DjError, Result};

/// Mixing technique used to transition between two decks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionStyle {
    /// Smooth linear/equal-power volume crossfade.
    Crossfade,
    /// Instant beatmatched cut on the downbeat.
    BeatmatchedCut,
    /// Bring incoming track in with lows cut, then swap bass on a phrase boundary.
    EqSwap,
    /// High-pass or low-pass filter sweep on the outgoing deck.
    FilterSweep,
    /// Apply delay/echo tail on outgoing deck while dropping the incoming track.
    EchoOut,
}

impl fmt::Display for TransitionStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Crossfade => f.write_str("crossfade"),
            Self::BeatmatchedCut => f.write_str("beatmatched-cut"),
            Self::EqSwap => f.write_str("eq-swap"),
            Self::FilterSweep => f.write_str("filter-sweep"),
            Self::EchoOut => f.write_str("echo-out"),
        }
    }
}

/// A scheduled transition between an outgoing deck and an incoming deck.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionPlan {
    pub from_deck: DeckId,
    pub to_deck: DeckId,
    pub incoming_track: TrackId,
    pub style: TransitionStyle,
    /// Length of the transition in 4/4 bars.
    pub duration_bars: u16,
    /// Target BPM during the blend.
    pub target_bpm: f32,
    /// Start position in seconds on the incoming track.
    pub incoming_cue_secs: f64,
}

impl TransitionPlan {
    /// Validates basic transition invariants.
    pub fn validate(&self) -> Result<()> {
        if self.from_deck == self.to_deck {
            return Err(DjError::InvalidTransition(
                "from_deck and to_deck must be distinct".to_string(),
            ));
        }
        if self.target_bpm <= 0.0 {
            return Err(DjError::InvalidTransition(
                "target_bpm must be greater than zero".to_string(),
            ));
        }
        if self.incoming_cue_secs < 0.0 {
            return Err(DjError::InvalidTransition(
                "incoming_cue_secs cannot be negative".to_string(),
            ));
        }
        Ok(())
    }

    /// Computes transition duration in seconds assuming 4 beats per bar.
    pub fn duration_secs(&self) -> f64 {
        if self.target_bpm <= 0.0 || self.duration_bars == 0 {
            return 0.0;
        }
        let beats = f64::from(self.duration_bars) * 4.0;
        beats * (60.0 / f64::from(self.target_bpm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_bar_duration_in_seconds() {
        let plan = TransitionPlan {
            from_deck: DeckId::A,
            to_deck: DeckId::B,
            incoming_track: TrackId::new("t2"),
            style: TransitionStyle::EqSwap,
            duration_bars: 16,
            target_bpm: 120.0,
            incoming_cue_secs: 0.0,
        };

        assert!(plan.validate().is_ok());
        // 16 bars * 4 beats = 64 beats; at 120 BPM (0.5s/beat) => 32.0s
        assert!((plan.duration_secs() - 32.0).abs() < 0.001);
    }

    #[test]
    fn rejects_same_deck_transition() {
        let plan = TransitionPlan {
            from_deck: DeckId::A,
            to_deck: DeckId::A,
            incoming_track: TrackId::new("t2"),
            style: TransitionStyle::Crossfade,
            duration_bars: 8,
            target_bpm: 128.0,
            incoming_cue_secs: 0.0,
        };

        assert!(plan.validate().is_err());
    }
}
