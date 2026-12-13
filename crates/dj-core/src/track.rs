use std::fmt;

/// Unique identifier for a track in a library or crate.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackId(pub String);

impl TrackId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TrackId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Camelot wheel mode: `A` (minor) or `B` (major).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CamelotMode {
    A,
    B,
}

impl fmt::Display for CamelotMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::A => f.write_str("A"),
            Self::B => f.write_str("B"),
        }
    }
}

/// Musical key represented on the 12-position Camelot wheel (e.g. `8A`, `9B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CamelotKey {
    /// Wheel number from 1 to 12.
    pub number: u8,
    pub mode: CamelotMode,
}

impl CamelotKey {
    /// Creates a Camelot key if `number` is in `1..=12`.
    pub fn new(number: u8, mode: CamelotMode) -> Option<Self> {
        if (1..=12).contains(&number) {
            Some(Self { number, mode })
        } else {
            None
        }
    }

    /// Signed circular wheel movement from `self` to `other` in `-5..=6`.
    ///
    /// Positive values move clockwise (energy lift, e.g. `+1` fifth or `+2` whole-tone boost);
    /// negative values move counter-clockwise (decompression/cooldown, e.g. `-1`).
    pub fn signed_wheel_delta(self, other: Self) -> i8 {
        let a = i16::from(self.number);
        let b = i16::from(other.number);
        let mut d = (b - a).rem_euclid(12);
        if d > 6 {
            d -= 12;
        }
        d as i8
    }

    /// Returns a symmetric harmonic compatibility score in `0.0..=1.0`.
    ///
    /// - Same key: `1.0`
    /// - Adjacent wheel position (+/-1, same mode) or relative major/minor (same number): `0.9`
    /// - Energy boost (+2 same mode) or diagonal (+/-1 opposite mode): `0.65`
    /// - Everything else decays with circular distance.
    pub fn compatibility_with(self, other: Self) -> f32 {
        let diff = circular_wheel_distance(self.number, other.number);
        let same_mode = self.mode == other.mode;

        match (diff, same_mode) {
            (0, true) => 1.0,
            (0, false) => 0.9,
            (1, true) => 0.9,
            (1, false) => 0.65,
            (2, true) => 0.65,
            (2, false) => 0.4,
            _ => 0.15,
        }
    }

    /// Directional harmonic compatibility weighted by harmonic rigidity (`0.0..=1.0`).
    ///
    /// - During ascending set phases (`ascending == true`), clockwise `+1` / `+2` lifts receive a
    ///   subtle musical progression bonus.
    /// - During release/valley phases (`ascending == false`), `-1` and relative `A <-> B`
    ///   modulations are favored.
    /// - When `harmonic_rigidity` is low (percussive / minimal techno tools), key-distance
    ///   penalties soften cleanly so groove-focused transitions are never blocked falsely.
    pub fn directional_compatibility(
        self,
        other: Self,
        ascending: bool,
        harmonic_rigidity: f32,
    ) -> f32 {
        let base = self.compatibility_with(other);
        let delta = self.signed_wheel_delta(other);
        let same_mode = self.mode == other.mode;

        let dir_bonus = if ascending {
            match (delta, same_mode) {
                (1, true) => 0.06,
                (2, true) => 0.10,
                (0, false) if self.mode == CamelotMode::A => 0.04,
                _ => 0.0,
            }
        } else {
            match (delta, same_mode) {
                (-1, true) => 0.06,
                (0, false) => 0.05,
                (-2, true) => 0.04,
                _ => 0.0,
            }
        };

        let directional = (base + dir_bonus).clamp(0.0, 1.0);
        // Percussive/atonal tracks (rigidity -> 0) relax harmonic penalty toward neutral 0.78.
        let rig = harmonic_rigidity.clamp(0.0, 1.0);
        let relaxed_floor = 0.78;
        (relaxed_floor + (directional - relaxed_floor) * (0.35 + 0.65 * rig)).clamp(0.0, 1.0)
    }
}

impl fmt::Display for CamelotKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.number, self.mode)
    }
}

fn circular_wheel_distance(a: u8, b: u8) -> u8 {
    let raw = a.abs_diff(b);
    raw.min(12 - raw)
}

/// Semantic role of a cue point inside a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueKind {
    Intro,
    Drop,
    Breakdown,
    MixOut,
    HotCue(u8),
}

/// A named position in seconds within a track.
#[derive(Debug, Clone, PartialEq)]
pub struct CuePoint {
    pub label: String,
    pub kind: CueKind,
    pub position_secs: f64,
}

impl CuePoint {
    pub fn new(label: impl Into<String>, kind: CueKind, position_secs: f64) -> Self {
        Self {
            label: label.into(),
            kind,
            position_secs,
        }
    }
}

/// Core metadata used by planners and the orchestrator to cue and mix tracks.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackMetadata {
    pub id: TrackId,
    pub title: String,
    pub artist: String,
    pub bpm: f32,
    pub key: CamelotKey,
    /// Normalized track energy in `0.0..=1.0`.
    pub energy: f32,
    pub duration_secs: f64,
    pub uri: String,
    pub cues: Vec<CuePoint>,
}

impl TrackMetadata {
    /// Finds the first cue point matching a given [`CueKind`].
    pub fn first_cue(&self, kind: CueKind) -> Option<&CuePoint> {
        self.cues.iter().find(|cue| cue.kind == kind)
    }

    /// Computes BPM compatibility in `0.0..=1.0`, accounting for half/double-time matches.
    ///
    /// Uses a smooth piecewise + exponential tail so wide tempo cliffs always score
    /// substantially worse than beatmatchable club jumps (`<= 4%`).
    pub fn bpm_compatibility(&self, target_bpm: f32) -> f32 {
        if self.bpm <= 0.0 || target_bpm <= 0.0 {
            return 0.0;
        }

        let candidates = [self.bpm, self.bpm * 2.0, self.bpm * 0.5];
        let min_pct_diff = candidates
            .into_iter()
            .map(|candidate| ((candidate - target_bpm).abs() / target_bpm).min(1.0))
            .fold(1.0_f32, f32::min);

        let score = if min_pct_diff <= 0.035 {
            // 0..3.5%: tight natural beatmatch zone (1.00 .. 0.88)
            1.0 - (min_pct_diff / 0.035) * 0.12
        } else if min_pct_diff <= 0.08 {
            // 3.5..8%: moderate tempo shift zone (0.88 .. 0.48)
            0.88 - ((min_pct_diff - 0.035) / 0.045) * 0.40
        } else {
            // >8%: steep exponential decay so large tempo jumps require explicit dissolve bridges
            0.48 * (-((min_pct_diff - 0.08) / 0.09)).exp()
        };
        score.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camelot_wheel_wraps_from_12_to_1() {
        let twelve_a = CamelotKey::new(12, CamelotMode::A).unwrap();
        let one_a = CamelotKey::new(1, CamelotMode::A).unwrap();
        assert!((twelve_a.compatibility_with(one_a) - 0.9).abs() < f32::EPSILON);
        assert_eq!(twelve_a.signed_wheel_delta(one_a), 1);
        assert_eq!(one_a.signed_wheel_delta(twelve_a), -1);
    }

    #[test]
    fn directional_camelot_rewards_ascending_lifts_and_softens_percussive_tools() {
        let eight_a = CamelotKey::new(8, CamelotMode::A).unwrap();
        let ten_a = CamelotKey::new(10, CamelotMode::A).unwrap();
        let two_b = CamelotKey::new(2, CamelotMode::B).unwrap();

        let lift_up = eight_a.directional_compatibility(ten_a, true, 0.9);
        let lift_down = eight_a.directional_compatibility(ten_a, false, 0.9);
        assert!(
            lift_up > lift_down,
            "ascending +2 should outscore descending +2"
        );

        let clash_melodic = eight_a.directional_compatibility(two_b, true, 0.95);
        let clash_percussive = eight_a.directional_compatibility(two_b, true, 0.05);
        assert!(
            clash_percussive > clash_melodic + 0.25,
            "percussive tracks should tolerate key distance better than lush melodic tracks"
        );
    }

    #[test]
    fn camelot_rejects_out_of_range_numbers() {
        assert!(CamelotKey::new(0, CamelotMode::A).is_none());
        assert!(CamelotKey::new(13, CamelotMode::B).is_none());
    }

    #[test]
    fn bpm_compatibility_handles_double_time() {
        let track = TrackMetadata {
            id: TrackId::new("t1"),
            title: "Half-Time Roller".to_string(),
            artist: "Test".to_string(),
            bpm: 64.0,
            key: CamelotKey::new(8, CamelotMode::A).unwrap(),
            energy: 0.7,
            duration_secs: 240.0,
            uri: "file:///tracks/t1.wav".to_string(),
            cues: Vec::new(),
        };

        assert!((track.bpm_compatibility(128.0) - 1.0).abs() < 0.001);
    }
}
