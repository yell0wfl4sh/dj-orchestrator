use std::collections::{BTreeMap, HashMap, HashSet};

use crate::control::{ControlBackend, ControlCommand};
use crate::deck::{Deck, DeckId, DeckState, EqState};
use crate::planner::{EnergyCurve, ScoredCandidate, TrackSelector};
use crate::track::{CueKind, TrackId, TrackMetadata};
use crate::transition::{TransitionPlan, TransitionStyle};
use crate::{DjError, Result};

/// Configuration controlling how the orchestrator manages decks and transitions.
#[derive(Debug, Clone)]
pub struct OrchestratorConfig {
    pub default_transition_style: TransitionStyle,
    pub default_transition_bars: u16,
    pub planned_set_tracks: usize,
    pub energy_curve: EnergyCurve,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            default_transition_style: TransitionStyle::EqSwap,
            default_transition_bars: 16,
            planned_set_tracks: 12,
            energy_curve: EnergyCurve::PeakAndRelease {
                start: 0.45,
                peak: 0.90,
                end: 0.55,
            },
        }
    }
}

/// High-level events produced as the orchestrator progresses through a set.
#[derive(Debug, Clone, PartialEq)]
pub enum OrchestratorEvent {
    TrackCued {
        deck: DeckId,
        track_id: TrackId,
        cue_secs: f64,
    },
    SetStarted {
        deck: DeckId,
        track_id: TrackId,
    },
    NextTrackPlanned {
        deck: DeckId,
        candidate: ScoredCandidate,
    },
    TransitionExecuted {
        plan: TransitionPlan,
    },
}

/// Stateful coordinator managing decks, track selection, cueing, and transitions.
pub struct DjOrchestrator<B, S> {
    config: OrchestratorConfig,
    backend: B,
    selector: S,
    decks: BTreeMap<DeckId, Deck>,
    library: HashMap<TrackId, TrackMetadata>,
    played: HashSet<TrackId>,
    active_deck: Option<DeckId>,
    crossfader: f32,
    events: Vec<OrchestratorEvent>,
}

impl<B: ControlBackend, S: TrackSelector> DjOrchestrator<B, S> {
    /// Creates a standard two-deck (`Deck A` and `Deck B`) orchestrator.
    pub fn two_deck(backend: B, selector: S, config: OrchestratorConfig) -> Self {
        let mut decks = BTreeMap::new();
        decks.insert(DeckId::A, Deck::new(DeckId::A));
        decks.insert(DeckId::B, Deck::new(DeckId::B));

        Self {
            config,
            backend,
            selector,
            decks,
            library: HashMap::new(),
            played: HashSet::new(),
            active_deck: None,
            crossfader: -1.0,
            events: Vec::new(),
        }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    pub fn active_deck(&self) -> Option<DeckId> {
        self.active_deck
    }

    pub fn crossfader(&self) -> f32 {
        self.crossfader
    }

    pub fn deck(&self, id: DeckId) -> Option<&Deck> {
        self.decks.get(&id)
    }

    pub fn events(&self) -> &[OrchestratorEvent] {
        &self.events
    }

    pub fn played_count(&self) -> usize {
        self.played.len()
    }

    /// Registers a track in the orchestrator's crate/library.
    pub fn add_track(&mut self, track: TrackMetadata) {
        self.library.insert(track.id.clone(), track);
    }

    /// Loads multiple tracks into the library.
    pub fn add_tracks(&mut self, tracks: impl IntoIterator<Item = TrackMetadata>) {
        for track in tracks {
            self.add_track(track);
        }
    }

    /// Loads and cues a track onto the specified deck.
    pub fn cue_track(&mut self, deck_id: DeckId, track_id: &TrackId) -> Result<()> {
        let track = self
            .library
            .get(track_id)
            .cloned()
            .ok_or_else(|| DjError::TrackNotFound(track_id.clone()))?;

        let cue_secs = track
            .first_cue(CueKind::Intro)
            .map(|cue| cue.position_secs)
            .unwrap_or(0.0);

        let deck = self
            .decks
            .get_mut(&deck_id)
            .ok_or(DjError::DeckNotFound(deck_id))?;

        self.backend.execute(ControlCommand::LoadTrack {
            deck: deck_id,
            track_id: track.id.clone(),
            uri: track.uri.clone(),
        })?;
        self.backend.execute(ControlCommand::Seek {
            deck: deck_id,
            position_secs: cue_secs,
        })?;
        self.backend.execute(ControlCommand::SetTempo {
            deck: deck_id,
            bpm: track.bpm,
        })?;

        deck.load(track.id.clone(), track.bpm, cue_secs);
        self.events.push(OrchestratorEvent::TrackCued {
            deck: deck_id,
            track_id: track.id,
            cue_secs,
        });

        Ok(())
    }

    /// Starts playback on `deck_id` with full fader and neutral EQ.
    pub fn start_set(&mut self, deck_id: DeckId, opening_track: &TrackId) -> Result<()> {
        self.cue_track(deck_id, opening_track)?;

        let eq = EqState::neutral();
        self.backend
            .execute(ControlCommand::SetEq { deck: deck_id, eq })?;
        self.backend.execute(ControlCommand::SetFader {
            deck: deck_id,
            level: 1.0,
        })?;

        let cf_pos = crossfader_for_deck(deck_id);
        self.backend
            .execute(ControlCommand::SetCrossfader { position: cf_pos })?;
        self.backend
            .execute(ControlCommand::Play { deck: deck_id })?;

        let deck = self
            .decks
            .get_mut(&deck_id)
            .ok_or(DjError::DeckNotFound(deck_id))?;
        deck.eq = eq;
        deck.set_fader(1.0);
        deck.play();

        self.crossfader = cf_pos;
        self.active_deck = Some(deck_id);
        self.played.insert(opening_track.clone());
        self.events.push(OrchestratorEvent::SetStarted {
            deck: deck_id,
            track_id: opening_track.clone(),
        });

        Ok(())
    }

    /// Selects the next compatible track, cues it on a standby deck, and returns a [`TransitionPlan`].
    pub fn plan_next_transition(&mut self) -> Result<Option<(ScoredCandidate, TransitionPlan)>> {
        let from_deck = self.active_deck.ok_or(DjError::DeckEmpty(DeckId::A))?;
        let current_track_id = self
            .decks
            .get(&from_deck)
            .and_then(|deck| deck.loaded_track.clone())
            .ok_or(DjError::DeckEmpty(from_deck))?;

        let current_track = self
            .library
            .get(&current_track_id)
            .cloned()
            .ok_or_else(|| DjError::TrackNotFound(current_track_id.clone()))?;

        let to_deck = self
            .standby_deck(from_deck)
            .ok_or(DjError::DeckNotFound(DeckId::B))?;

        let progress = if self.config.planned_set_tracks <= 1 {
            1.0
        } else {
            self.played.len() as f32 / self.config.planned_set_tracks as f32
        };
        let target_energy = self.config.energy_curve.target_at(progress);

        let candidates: Vec<&TrackMetadata> = self.library.values().collect();
        let Some(scored) =
            self.selector
                .select_next(&current_track, &candidates, &self.played, target_energy)
        else {
            return Ok(None);
        };

        self.cue_track(to_deck, &scored.track_id)?;

        let incoming_cue_secs = self
            .library
            .get(&scored.track_id)
            .and_then(|t| t.first_cue(CueKind::Intro))
            .map(|c| c.position_secs)
            .unwrap_or(0.0);

        let plan = TransitionPlan {
            from_deck,
            to_deck,
            incoming_track: scored.track_id.clone(),
            style: self.config.default_transition_style,
            duration_bars: self.config.default_transition_bars,
            target_bpm: current_track.bpm,
            incoming_cue_secs,
        };
        plan.validate()?;

        self.events.push(OrchestratorEvent::NextTrackPlanned {
            deck: to_deck,
            candidate: scored.clone(),
        });

        Ok(Some((scored, plan)))
    }

    /// Executes a validated [`TransitionPlan`], switching the active deck to `plan.to_deck`.
    pub fn execute_transition(&mut self, plan: TransitionPlan) -> Result<()> {
        plan.validate()?;

        if !self.decks.contains_key(&plan.from_deck) {
            return Err(DjError::DeckNotFound(plan.from_deck));
        }
        if !self.decks.contains_key(&plan.to_deck) {
            return Err(DjError::DeckNotFound(plan.to_deck));
        }

        // Beatmatch incoming deck to target BPM and bring in with low EQ cut for EQ-swap transitions.
        self.backend.execute(ControlCommand::SetTempo {
            deck: plan.to_deck,
            bpm: plan.target_bpm,
        })?;

        let incoming_initial_eq = if plan.style == TransitionStyle::EqSwap {
            EqState::low_cut()
        } else {
            EqState::neutral()
        };
        self.backend.execute(ControlCommand::SetEq {
            deck: plan.to_deck,
            eq: incoming_initial_eq,
        })?;
        self.backend
            .execute(ControlCommand::Play { deck: plan.to_deck })?;
        self.backend.execute(ControlCommand::TriggerTransition {
            from: plan.from_deck,
            to: plan.to_deck,
            style: plan.style,
            duration_bars: plan.duration_bars,
        })?;

        // Finalize post-transition mixer state.
        let neutral_eq = EqState::neutral();
        self.backend.execute(ControlCommand::SetEq {
            deck: plan.to_deck,
            eq: neutral_eq,
        })?;
        self.backend.execute(ControlCommand::SetFader {
            deck: plan.to_deck,
            level: 1.0,
        })?;
        self.backend.execute(ControlCommand::SetFader {
            deck: plan.from_deck,
            level: 0.0,
        })?;

        let new_cf = crossfader_for_deck(plan.to_deck);
        self.backend
            .execute(ControlCommand::SetCrossfader { position: new_cf })?;
        self.backend.execute(ControlCommand::Pause {
            deck: plan.from_deck,
        })?;

        if let Some(from) = self.decks.get_mut(&plan.from_deck) {
            from.set_fader(0.0);
            from.pause();
        }
        if let Some(to) = self.decks.get_mut(&plan.to_deck) {
            to.tempo_bpm = Some(plan.target_bpm);
            to.eq = neutral_eq;
            to.set_fader(1.0);
            to.play();
        }

        self.crossfader = new_cf;
        self.active_deck = Some(plan.to_deck);
        self.played.insert(plan.incoming_track.clone());
        self.events
            .push(OrchestratorEvent::TransitionExecuted { plan });

        Ok(())
    }

    fn standby_deck(&self, active: DeckId) -> Option<DeckId> {
        self.decks
            .values()
            .find(|deck| deck.id != active && deck.state != DeckState::Playing)
            .map(|deck| deck.id)
    }
}

fn crossfader_for_deck(deck: DeckId) -> f32 {
    match deck {
        DeckId::A | DeckId::C => -1.0,
        DeckId::B | DeckId::D => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::MockControlBackend;
    use crate::planner::HarmonicEnergySelector;
    use crate::track::{CamelotKey, CamelotMode, CuePoint};

    fn make_track(
        id: &str,
        bpm: f32,
        key_num: u8,
        mode: CamelotMode,
        energy: f32,
    ) -> TrackMetadata {
        TrackMetadata {
            id: TrackId::new(id),
            title: format!("Track {id}"),
            artist: "DJ Test".to_string(),
            bpm,
            key: CamelotKey::new(key_num, mode).unwrap(),
            energy,
            duration_secs: 280.0,
            uri: format!("file:///music/{id}.flac"),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 8.0)],
        }
    }

    #[test]
    fn runs_start_plan_and_transition_lifecycle() {
        let backend = MockControlBackend::new();
        let selector = HarmonicEnergySelector::balanced();
        let mut orch = DjOrchestrator::two_deck(backend, selector, OrchestratorConfig::default());

        orch.add_tracks([
            make_track("opener", 124.0, 8, CamelotMode::A, 0.45),
            make_track("builder", 125.0, 9, CamelotMode::A, 0.60),
            make_track("clash", 140.0, 2, CamelotMode::B, 0.95),
        ]);

        orch.start_set(DeckId::A, &TrackId::new("opener"))
            .expect("set should start");
        assert_eq!(orch.active_deck(), Some(DeckId::A));
        assert_eq!(orch.deck(DeckId::A).unwrap().state, DeckState::Playing);

        let (candidate, plan) = orch
            .plan_next_transition()
            .expect("planning should succeed")
            .expect("should choose a next track");
        assert_eq!(candidate.track_id, TrackId::new("builder"));
        assert_eq!(plan.from_deck, DeckId::A);
        assert_eq!(plan.to_deck, DeckId::B);

        orch.execute_transition(plan)
            .expect("transition should succeed");
        assert_eq!(orch.active_deck(), Some(DeckId::B));
        assert_eq!(orch.deck(DeckId::A).unwrap().state, DeckState::Paused);
        assert_eq!(orch.deck(DeckId::B).unwrap().state, DeckState::Playing);
        assert_eq!(orch.played_count(), 2);
        assert!(!orch.backend().commands().is_empty());
    }
}
