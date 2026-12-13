use std::fmt;

use crate::deck::DeckId;
use crate::rules::{snap_to_binary_bars, DjRules, StylePersona};
use crate::track::{CamelotKey, TrackId};
use crate::{DjError, Result};

/// High-level mixing technique emitted on control-backend commands.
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

/// Deterministic club transition archetype selected from acoustic telemetry & active persona.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionArchetype {
    /// Universal 16-bar phrase-aligned overlap with single-owner downbeat sub-bass swap.
    PhraseBassSwap,
    /// Extended 32-bar equal-power hypnotic blend with 220 Hz low-mid mud carve.
    LongArchitecturalBlend,
    /// High-passed tease + short breath into a Beat-1 full-band drop slam.
    BinaryBeat1Slam,
    /// Snare-locked 8-to-16 bar blend keeping dual broken-beat kicks isolated before swap.
    SnareLockShortBlend,
    /// Resonant HPF + dark 3.5 kHz-damped dub delay dissolve for wide tempo jumps or harmonic clashes.
    FilterEchoDissolve,
    /// Crisp Beat-1 quick cut avoiding dual-vocal collisions or injecting contrast.
    HardCutSlam,
}

impl TransitionArchetype {
    pub fn to_style(self) -> TransitionStyle {
        match self {
            Self::PhraseBassSwap | Self::SnareLockShortBlend => TransitionStyle::EqSwap,
            Self::LongArchitecturalBlend => TransitionStyle::Crossfade,
            Self::BinaryBeat1Slam => TransitionStyle::FilterSweep,
            Self::FilterEchoDissolve => TransitionStyle::EchoOut,
            Self::HardCutSlam => TransitionStyle::BeatmatchedCut,
        }
    }
}

impl fmt::Display for TransitionArchetype {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PhraseBassSwap => f.write_str("PHRASE BASS SWAP"),
            Self::LongArchitecturalBlend => f.write_str("ARCHITECTURAL BLEND"),
            Self::BinaryBeat1Slam => f.write_str("BEAT-1 DROP SLAM"),
            Self::SnareLockShortBlend => f.write_str("SNARE-LOCK BLEND"),
            Self::FilterEchoDissolve => f.write_str("FILTER ECHO DISSOLVE"),
            Self::HardCutSlam => f.write_str("HARD CUT SLAM"),
        }
    }
}

/// Compact acoustic summary of a track passed into the deterministic transition router.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcousticSummary {
    pub bpm: f32,
    pub key: CamelotKey,
    pub energy: f32,
    pub vocal_density: f32,
    pub kick_dominance: f32,
    pub sub_to_mid_db: f32,
    pub four_on_floor_score: f32,
    pub harmonic_rigidity: f32,
    pub sub_rumble_ratio: f32,
    pub tempo_jitter_ms: f32,
}

/// Output of the deterministic transition router consumed by the audio mixing engine.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionDecision {
    pub archetype: TransitionArchetype,
    /// Guaranteed binary hypermeter bar count (`4`, `8`, `16`, `32`, or `64`).
    pub bars: u32,
    pub key_compatibility: f32,
    pub bpm_gap_pct: f32,
    pub allow_overlap_melody: bool,
    pub mud_dip_db: f32,
    pub summary: String,
}

/// Computes minimum relative tempo delta allowing exact 2:1 / 1:2 half/double-time matches.
pub fn octave_safe_bpm_gap_pct(bpm_a: f32, bpm_b: f32) -> f32 {
    if bpm_a <= 1.0 || bpm_b <= 1.0 {
        return 1.0;
    }
    [bpm_b, bpm_b * 2.0, bpm_b * 0.5]
        .into_iter()
        .map(|cand| (cand - bpm_a).abs() / bpm_a)
        .fold(1.0_f32, f32::min)
}

/// Deterministic club transition router enforcing sub-bass mutex, binary hypermeter,
/// vocal separation, harmonic rigidity gating, and tempo-gap safety.
pub fn route_transition(
    from: &AcousticSummary,
    to: &AcousticSummary,
    persona: StylePersona,
    rules: &DjRules,
    ascending: bool,
    force_cut: bool,
) -> TransitionDecision {
    let rigidity = from.harmonic_rigidity.max(to.harmonic_rigidity);
    let key_compat = from
        .key
        .directional_compatibility(to.key, ascending, rigidity);
    let bpm_gap_pct = octave_safe_bpm_gap_pct(from.bpm, to.bpm);
    let max_blend_gap = (rules.max_vocal_pitch_shift_pct / 100.0).clamp(0.025, 0.065);
    let harmonic_clash = rigidity >= 0.45 && key_compat < 0.45;
    let unstable_grid = (from.tempo_jitter_ms > 24.0 && from.four_on_floor_score < 0.45)
        || (to.tempo_jitter_ms > 24.0 && to.four_on_floor_score < 0.45);
    let dual_vocal = from.vocal_density >= 0.36 && to.vocal_density >= 0.36;

    let (archetype, raw_bars, allow_overlap_melody, note) = if force_cut || dual_vocal {
        (
            TransitionArchetype::HardCutSlam,
            snap_to_binary_bars(rules.wordplay_pivot_bars.clamp(4, 8)),
            false,
            if force_cut {
                "Quick Beat-1 contrast cut"
            } else {
                "Dual-vocal guard -> clean Beat-1 cut"
            },
        )
    } else if bpm_gap_pct > max_blend_gap || unstable_grid || harmonic_clash {
        let reason = if bpm_gap_pct > max_blend_gap {
            "Wide tempo gap -> filter/echo dissolve"
        } else if harmonic_clash {
            "Harmonic clash guard -> dark echo dissolve"
        } else {
            "Live groove timing -> clean echo dissolve"
        };
        (
            TransitionArchetype::FilterEchoDissolve,
            snap_to_binary_bars(rules.transition_bars.clamp(8, 16)),
            false,
            reason,
        )
    } else if from.four_on_floor_score < 0.48 && to.four_on_floor_score < 0.48 {
        (
            TransitionArchetype::SnareLockShortBlend,
            snap_to_binary_bars(rules.transition_bars.clamp(8, 16)),
            true,
            "Broken/electro beats 2&4 snare lock",
        )
    } else if (from.four_on_floor_score < 0.48 && to.four_on_floor_score >= 0.62)
        || (from.sub_rumble_ratio > 0.78 && to.sub_rumble_ratio > 0.78)
        || (persona == StylePersona::AmsterdamAcid && (to.energy - from.energy) >= 0.14)
    {
        (
            TransitionArchetype::BinaryBeat1Slam,
            snap_to_binary_bars(rules.transition_bars.clamp(8, 16)),
            true,
            "High-passed tease -> Beat-1 drop slam",
        )
    } else if matches!(
        persona,
        StylePersona::BerlinHypnotic | StylePersona::GrooveTechno | StylePersona::DeepMelodic
    ) && from.vocal_density < 0.24
        && to.vocal_density < 0.24
        && from.four_on_floor_score >= 0.55
        && to.four_on_floor_score >= 0.55
        && key_compat >= 0.65
    {
        (
            TransitionArchetype::LongArchitecturalBlend,
            snap_to_binary_bars(rules.transition_bars.max(persona.default_overlap_bars())),
            true,
            "Extended architectural blend + low-mid sculpt",
        )
    } else {
        (
            TransitionArchetype::PhraseBassSwap,
            snap_to_binary_bars(rules.transition_bars.clamp(8, 32)),
            true,
            "Phrase-locked overlapping bass swap",
        )
    };

    let bars = snap_to_binary_bars(raw_bars);
    let mud_dip_db = if matches!(
        archetype,
        TransitionArchetype::LongArchitecturalBlend
            | TransitionArchetype::PhraseBassSwap
            | TransitionArchetype::SnareLockShortBlend
    ) {
        rules.transition_mud_dip_db.clamp(-6.0, 0.0)
    } else {
        (rules.transition_mud_dip_db * 0.5).clamp(-3.0, 0.0)
    };

    let summary = format!(
        "{archetype} ({bars} bars) · {note} · {} -> {} ({:.0}% key, {:.1}% BPM delta)",
        from.key,
        to.key,
        key_compat * 100.0,
        bpm_gap_pct * 100.0
    );

    TransitionDecision {
        archetype,
        bars,
        key_compatibility: key_compat,
        bpm_gap_pct,
        allow_overlap_melody,
        mud_dip_db,
        summary,
    }
}

/// A scheduled transition between an outgoing deck and an incoming deck.
#[derive(Debug, Clone, PartialEq)]
pub struct TransitionPlan {
    pub from_deck: DeckId,
    pub to_deck: DeckId,
    pub incoming_track: TrackId,
    pub style: TransitionStyle,
    /// Length of the transition in 4/4 bars (binary hypermeter preferred).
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
    use crate::track::CamelotMode;

    fn club_summary(bpm: f32, key_num: u8, mode: CamelotMode) -> AcousticSummary {
        AcousticSummary {
            bpm,
            key: CamelotKey::new(key_num, mode).unwrap(),
            energy: 0.72,
            vocal_density: 0.12,
            kick_dominance: 0.75,
            sub_to_mid_db: 10.5,
            four_on_floor_score: 0.85,
            harmonic_rigidity: 0.55,
            sub_rumble_ratio: 0.42,
            tempo_jitter_ms: 4.0,
        }
    }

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

    #[test]
    fn routes_wide_bpm_gap_to_filter_echo_dissolve_with_binary_bars() {
        let a = club_summary(126.0, 8, CamelotMode::A);
        let b = club_summary(144.0, 8, CamelotMode::A);
        let dec = route_transition(
            &a,
            &b,
            StylePersona::AmsterdamAcid,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec.archetype, TransitionArchetype::FilterEchoDissolve);
        assert!(matches!(dec.bars, 4 | 8 | 16 | 32 | 64));
        assert!(!dec.allow_overlap_melody);
    }

    #[test]
    fn routes_berlin_hypnotic_low_vocal_pair_to_architectural_blend() {
        let a = club_summary(132.0, 8, CamelotMode::A);
        let b = club_summary(133.0, 9, CamelotMode::A);
        let dec = route_transition(
            &a,
            &b,
            StylePersona::BerlinHypnotic,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec.archetype, TransitionArchetype::LongArchitecturalBlend);
        assert_eq!(dec.bars, 32);
    }

    #[test]
    fn routes_dual_vocal_tracks_to_hard_cut_slam() {
        let mut a = club_summary(130.0, 8, CamelotMode::A);
        let mut b = club_summary(131.0, 8, CamelotMode::A);
        a.vocal_density = 0.55;
        b.vocal_density = 0.48;
        let dec = route_transition(
            &a,
            &b,
            StylePersona::DeepMelodic,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec.archetype, TransitionArchetype::HardCutSlam);
        assert!(matches!(dec.bars, 4 | 8));
    }

    #[test]
    fn routes_broken_electro_pair_to_snare_lock() {
        let mut a = club_summary(130.0, 6, CamelotMode::A);
        let mut b = club_summary(131.5, 7, CamelotMode::A);
        a.four_on_floor_score = 0.30;
        b.four_on_floor_score = 0.35;
        let dec = route_transition(
            &a,
            &b,
            StylePersona::BrokenElectro,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec.archetype, TransitionArchetype::SnareLockShortBlend);
    }

    #[test]
    fn routes_tight_warm_club_pair_to_phrase_bass_swap_and_extreme_rumble_to_beat1_slam() {
        let mut a = club_summary(130.0, 7, CamelotMode::A);
        let mut b = club_summary(133.0, 6, CamelotMode::B);
        a.sub_rumble_ratio = 0.72;
        b.sub_rumble_ratio = 0.65;
        let dec = route_transition(
            &a,
            &b,
            StylePersona::AmsterdamAcid,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec.archetype, TransitionArchetype::PhraseBassSwap);

        a.sub_rumble_ratio = 0.84;
        b.sub_rumble_ratio = 0.82;
        let dec_rumble = route_transition(
            &a,
            &b,
            StylePersona::AmsterdamAcid,
            &DjRules::default(),
            true,
            false,
        );
        assert_eq!(dec_rumble.archetype, TransitionArchetype::BinaryBeat1Slam);
    }
}
