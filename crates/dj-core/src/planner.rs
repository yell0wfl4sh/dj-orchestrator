use std::collections::HashSet;

use crate::track::{TrackId, TrackMetadata};

/// Target energy progression across a DJ set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnergyCurve {
    /// Gradually ramps energy up from `start` to `peak`.
    WarmUp { start: f32, peak: f32 },
    /// Holds a steady target energy.
    Steady { target: f32 },
    /// Builds up to `peak` at the midpoint, then cools down to `end`.
    PeakAndRelease { start: f32, peak: f32, end: f32 },
}

impl EnergyCurve {
    /// Evaluates desired energy in `0.0..=1.0` at normalized set progress `progress` (`0.0..=1.0`).
    pub fn target_at(&self, progress: f32) -> f32 {
        let p = progress.clamp(0.0, 1.0);
        match *self {
            Self::WarmUp { start, peak } => (start + (peak - start) * p).clamp(0.0, 1.0),
            Self::Steady { target } => target.clamp(0.0, 1.0),
            Self::PeakAndRelease { start, peak, end } => {
                if p <= 0.65 {
                    let t = p / 0.65;
                    (start + (peak - start) * t).clamp(0.0, 1.0)
                } else {
                    let t = (p - 0.65) / 0.35;
                    (peak + (end - peak) * t).clamp(0.0, 1.0)
                }
            }
        }
    }
}

/// Candidate track ranked by a [`TrackSelector`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScoredCandidate {
    pub track_id: TrackId,
    pub total_score: f32,
    pub harmonic_score: f32,
    pub bpm_score: f32,
    pub energy_score: f32,
}

/// Strategy trait for selecting the next track to mix in.
///
/// Implement this trait to plug in custom heuristics, ML embeddings, or LLM-assisted planners.
pub trait TrackSelector {
    fn select_next(
        &self,
        current: &TrackMetadata,
        candidates: &[&TrackMetadata],
        played: &HashSet<TrackId>,
        target_energy: f32,
    ) -> Option<ScoredCandidate>;
}

/// Deterministic weighted selector combining Camelot key, BPM proximity, and target energy.
#[derive(Debug, Clone, Copy)]
pub struct HarmonicEnergySelector {
    pub harmonic_weight: f32,
    pub bpm_weight: f32,
    pub energy_weight: f32,
}

impl HarmonicEnergySelector {
    pub fn balanced() -> Self {
        Self {
            harmonic_weight: 0.45,
            bpm_weight: 0.35,
            energy_weight: 0.20,
        }
    }

    pub fn tempo_focused() -> Self {
        Self {
            harmonic_weight: 0.30,
            bpm_weight: 0.55,
            energy_weight: 0.15,
        }
    }

    pub fn from_weights(harmonic_weight: f32, bpm_weight: f32, energy_weight: f32) -> Self {
        Self {
            harmonic_weight: harmonic_weight.max(0.0),
            bpm_weight: bpm_weight.max(0.0),
            energy_weight: energy_weight.max(0.0),
        }
    }

    pub fn score(
        &self,
        current: &TrackMetadata,
        candidate: &TrackMetadata,
        target_energy: f32,
    ) -> ScoredCandidate {
        let harmonic_score = current.key.compatibility_with(candidate.key);
        let bpm_score = candidate.bpm_compatibility(current.bpm);
        let energy_delta = (candidate.energy - target_energy.clamp(0.0, 1.0)).abs();
        let energy_score = (1.0 - energy_delta).clamp(0.0, 1.0);

        let weight_sum =
            (self.harmonic_weight + self.bpm_weight + self.energy_weight).max(f32::EPSILON);
        let total_score = (harmonic_score * self.harmonic_weight
            + bpm_score * self.bpm_weight
            + energy_score * self.energy_weight)
            / weight_sum;

        ScoredCandidate {
            track_id: candidate.id.clone(),
            total_score,
            harmonic_score,
            bpm_score,
            energy_score,
        }
    }
}

impl Default for HarmonicEnergySelector {
    fn default() -> Self {
        Self::balanced()
    }
}

impl TrackSelector for HarmonicEnergySelector {
    fn select_next(
        &self,
        current: &TrackMetadata,
        candidates: &[&TrackMetadata],
        played: &HashSet<TrackId>,
        target_energy: f32,
    ) -> Option<ScoredCandidate> {
        candidates
            .iter()
            .filter(|track| track.id != current.id && !played.contains(&track.id))
            .map(|track| self.score(current, track, target_energy))
            .max_by(|a, b| {
                a.total_score
                    .total_cmp(&b.total_score)
                    .then_with(|| b.track_id.as_str().cmp(a.track_id.as_str()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::{CamelotKey, CamelotMode};

    fn sample_track(
        id: &str,
        bpm: f32,
        key_num: u8,
        mode: CamelotMode,
        energy: f32,
    ) -> TrackMetadata {
        TrackMetadata {
            id: TrackId::new(id),
            title: id.to_string(),
            artist: "Artist".to_string(),
            bpm,
            key: CamelotKey::new(key_num, mode).unwrap(),
            energy,
            duration_secs: 300.0,
            uri: format!("file:///tracks/{id}.wav"),
            cues: Vec::new(),
        }
    }

    #[test]
    fn prefers_harmonic_and_bpm_compatible_candidate() {
        let current = sample_track("current", 126.0, 8, CamelotMode::A, 0.55);
        let great_fit = sample_track("great", 127.0, 9, CamelotMode::A, 0.65);
        let poor_fit = sample_track("poor", 142.0, 3, CamelotMode::B, 0.95);

        let selector = HarmonicEnergySelector::balanced();
        let candidates = [&poor_fit, &great_fit];
        let played = HashSet::new();

        let chosen = selector
            .select_next(&current, &candidates, &played, 0.65)
            .expect("should pick a candidate");

        assert_eq!(chosen.track_id, TrackId::new("great"));
        assert!(chosen.total_score > 0.8);
    }

    #[test]
    fn skips_already_played_tracks() {
        let current = sample_track("current", 126.0, 8, CamelotMode::A, 0.55);
        let already_played = sample_track("played", 126.0, 8, CamelotMode::A, 0.60);
        let fresh = sample_track("fresh", 128.0, 9, CamelotMode::A, 0.65);

        let selector = HarmonicEnergySelector::balanced();
        let candidates = [&already_played, &fresh];
        let mut played = HashSet::new();
        played.insert(TrackId::new("played"));

        let chosen = selector
            .select_next(&current, &candidates, &played, 0.60)
            .expect("should select unplayed track");

        assert_eq!(chosen.track_id, TrackId::new("fresh"));
    }
}
