pub mod control;
pub mod deck;
pub mod orchestrator;
pub mod planner;
pub mod rules;
pub mod track;
pub mod transition;

use std::fmt;

use crate::deck::DeckId;
use crate::track::TrackId;

/// Errors returned by DJ orchestration operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DjError {
    DeckNotFound(DeckId),
    DeckEmpty(DeckId),
    TrackNotFound(TrackId),
    InvalidCuePoint(String),
    InvalidTransition(String),
    BackendFailure(String),
}

impl fmt::Display for DjError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeckNotFound(id) => write!(f, "deck {id} not found"),
            Self::DeckEmpty(id) => write!(f, "deck {id} has no track loaded"),
            Self::TrackNotFound(id) => write!(f, "track '{id}' not found in library"),
            Self::InvalidCuePoint(msg) => write!(f, "invalid cue point: {msg}"),
            Self::InvalidTransition(msg) => write!(f, "invalid transition: {msg}"),
            Self::BackendFailure(msg) => write!(f, "control backend error: {msg}"),
        }
    }
}

impl std::error::Error for DjError {}

pub type Result<T> = std::result::Result<T, DjError>;
