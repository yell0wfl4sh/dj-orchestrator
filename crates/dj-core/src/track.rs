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

    /// Returns a harmonic compatibility score in `0.0..=1.0`.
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
    /// Uses a smooth piecewise + exponential tail so wide tempo cliffs (e.g. 27 BPM) always score
    /// substantially worse than moderate jumps (e.g. 7 BPM), rather than flatlining at 0.0 early.
    pub fn bpm_compatibility(&self, target_bpm: f32) -> f32 {
        if self.bpm <= 0.0 || target_bpm <= 0.0 {
            return 0.0;
        }

        let candidates = [self.bpm, self.bpm * 2.0, self.bpm * 0.5];
        let min_pct_diff = candidates
            .into_iter()
            .map(|candidate| ((candidate - target_bpm).abs() / target_bpm).min(1.0))
            .fold(1.0_f32, f32::min);

        let score = if min_pct_diff <= 0.04 {
            // 0..4%: vocal-safe natural beatmatch zone (1.00 .. 0.85)
            1.0 - (min_pct_diff / 0.04) * 0.15
        } else if min_pct_diff <= 0.10 {
            // 4..10%: clean drum-bridge climb zone (0.85 .. 0.40)
            0.85 - ((min_pct_diff - 0.04) / 0.06) * 0.45
        } else {
            // >10%: steep exponential decay so 25-35% cliffs never tie with 10% climbs
            0.40 * (-((min_pct_diff - 0.10) / 0.10)).exp()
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
