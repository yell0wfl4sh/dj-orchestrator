use std::fmt;
use std::fs;
use std::path::Path;

/// Controls whether the curator searches for original club/album releases, extended club remixes,
/// or a blend of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMode {
    Originals,
    Remixes,
    Hybrid,
}

impl SourceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Originals => "originals",
            Self::Remixes => "remixes",
            Self::Hybrid => "hybrid",
        }
    }
}

/// Underground club mixing persona controlling tempo window, overlap phrasing, and transition routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StylePersona {
    /// High-energy acid, warehouse rave & trance-inflected club sets (136–148 BPM).
    AmsterdamAcid,
    /// Deep hypnotic warehouse techno with extended 32-bar architectural blends (126–136 BPM).
    BerlinHypnotic,
    /// Relentless percussive rolling groove & hardgroove club flow (136–144 BPM).
    GrooveTechno,
    /// Warm melodic house, deep progressive & emotional storytelling sets (118–130 BPM).
    DeepMelodic,
    /// Electro, breakbeat techno & UK bass favoring snare-locked short blends (124–138 BPM).
    BrokenElectro,
}

impl StylePersona {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AmsterdamAcid => "amsterdam-acid",
            Self::BerlinHypnotic => "berlin-hypnotic",
            Self::GrooveTechno => "groove-techno",
            Self::DeepMelodic => "deep-melodic",
            Self::BrokenElectro => "broken-electro",
        }
    }

    pub fn from_str_lossy(input: &str) -> Self {
        match input.trim().to_ascii_lowercase().as_str() {
            "berlin-hypnotic" | "berlin" | "hypnotic" | "warehouse" | "minimal" => {
                Self::BerlinHypnotic
            }
            "groove-techno" | "groove" | "hardgroove" | "rolling" => Self::GrooveTechno,
            "deep-melodic" | "melodic" | "deep" | "house" | "progressive" => Self::DeepMelodic,
            "broken-electro" | "electro" | "breaks" | "broken" | "uk-bass" => Self::BrokenElectro,
            _ => Self::AmsterdamAcid,
        }
    }

    /// Default BPM window `(min, max)` for this persona.
    pub fn bpm_window(self) -> (f32, f32) {
        match self {
            Self::AmsterdamAcid => (134.0, 148.0),
            Self::BerlinHypnotic => (126.0, 136.0),
            Self::GrooveTechno => (136.0, 144.0),
            Self::DeepMelodic => (118.0, 130.0),
            Self::BrokenElectro => (124.0, 138.0),
        }
    }

    /// Preferred default binary transition length in bars (`8`, `16`, or `32`).
    pub fn default_overlap_bars(self) -> u32 {
        match self {
            Self::AmsterdamAcid => 16,
            Self::BerlinHypnotic => 32,
            Self::GrooveTechno => 16,
            Self::DeepMelodic => 16,
            Self::BrokenElectro => 8,
        }
    }
}

impl fmt::Display for StylePersona {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Snaps any bar count strictly to a binary club hypermeter boundary (`{4, 8, 16, 32, 64}`).
pub fn snap_to_binary_bars(bars: u32) -> u32 {
    const ALLOWED: [u32; 5] = [4, 8, 16, 32, 64];
    let mut best = 16u32;
    let mut best_dist = u32::MAX;
    for candidate in ALLOWED {
        let dist = bars.abs_diff(candidate);
        if dist < best_dist {
            best_dist = dist;
            best = candidate;
        }
    }
    best
}

/// Configurable DJ style, phrasing, low-end hygiene, continuity, and transition rules loaded from `rules.md`.
///
/// Designed to be human-editable in Markdown and hot-reloaded while the orchestrator runs live.
#[derive(Debug, Clone, PartialEq)]
pub struct DjRules {
    /// Active international club mixing persona.
    pub style_persona: StylePersona,

    /// Maximum natural varispeed pitch shift allowed during tempo lock (percent, `0.0..=6.0`).
    pub max_vocal_pitch_shift_pct: f32,
    /// Sidechain ducking applied to the isolated vocal stem (`0.0..=0.05`, default `0.0`).
    pub vocal_sidechain_amount: f32,
    /// Bypass resonant DJ filter sweeps on the isolated vocal stem with phase compensation.
    pub vocal_filter_bypass: bool,
    /// Lock each deck's playback speed & dub-echo tempo while vocals are prominent.
    pub vocal_glide_lock: bool,
    /// Natural studio vocal top-end air lowpass cutoff in Hz (`11_000..=16_000`).
    pub vocal_air_hz: f32,

    /// Master elliptical sub-bass mono-maker cutoff in Hz (`0.0` = off, default `120.0 Hz`).
    pub sub_mono_cutoff_hz: f32,
    /// Low-mid mud scoop attenuation in dB at `220 Hz` during dual-deck overlaps (`-6.0..=0.0`).
    pub transition_mud_dip_db: f32,

    /// Whether to fetch original club releases, extended remixes, or a hybrid selection.
    pub source_mode: SourceMode,
    /// Optional auxiliary 909 drum reinforcement layer (OFF by default on mastered club tracks).
    pub smart_kick_engine: bool,
    /// Auxiliary 909 kick drive when `smart_kick_engine` is enabled (`0.0..=1.0`).
    pub live_kick_drive: f32,
    /// Auxiliary sub-rumble amount when `smart_kick_engine` is enabled (`0.0..=0.85`).
    pub techno_rumble_amount: f32,
    /// Rhythmic sidechain ducking around auxiliary kicks (`0.0..=0.65`).
    pub sidechain_ducking: f32,
    /// Auto-carve amount on `<120 Hz` sub when auxiliary kicks are active (`0.0..=0.92`).
    pub auto_sub_carve: f32,
    /// Pull auxiliary kicks before a drop for impact.
    pub pre_drop_kick_cut: bool,

    /// Normal maximum cruise duration (seconds) before beginning the next phrase-locked blend.
    pub max_play_secs: f64,
    /// Shorter maximum cruise duration (seconds) for vocal-heavy tracks.
    pub lyrics_heavy_max_secs: f64,
    /// Vocal density threshold (`0.0..=1.0`) above which a track uses vocal pacing & cooldown.
    pub vocal_density_threshold: f32,

    /// Hold active vocal choruses to completion before exiting.
    pub let_chorus_complete: bool,
    /// Max extra seconds to hold while an active chorus completes.
    pub chorus_hold_max_secs: f64,
    /// Avoid cutting across active vocal syllables.
    pub avoid_switching_on_words: bool,
    /// Max extra seconds to wait for a clean instrumental breath after a vocal phrase.
    pub vocal_hold_max_secs: f64,
    /// Loop a clean vocal-free rhythmic bar when holding outgoing groove tails.
    pub loop_clean_instrumental_tune: bool,

    /// Skip beatless or silent intros and cue cleanly at the opening groove phrase.
    pub skip_slow_intros: bool,
    /// Align incoming track entry so its drop or phrase impact lands on the downbeat Bass Swap.
    pub align_incoming_drop_to_bass_swap: bool,
    /// Binary bars before the incoming drop to tease in (`4`, `8`, `16`).
    pub pre_drop_tease_bars: u32,

    /// Total overlapping bars for phrase-locked transitions (snapped to `{4, 8, 16, 32, 64}`).
    pub transition_bars: u32,
    /// Beat loop length in beats (`4.0` = 1 bar, `8.0` = 2 bars).
    pub fl_loop_beats: f64,
    /// Auxiliary drum reinforcement intensity during transitions (`0.0` = untouched club masters).
    pub techno_bed_intensity: f32,
    /// Deprecated legacy pad field (kept at `0.0` for clean mastered club transitions).
    pub harmonic_drone_glue: f32,
    /// Floor and ceiling for the club BPM window.
    pub min_bpm: f32,
    pub max_bpm: f32,

    /// Order sets along smooth tempo-clustered & multi-scale energy arcs.
    pub tempo_cluster_ordering: bool,
    /// Preferred maximum BPM jump between consecutive tracks before penalizing.
    pub max_bpm_jump_preferred: f32,

    /// Selection weights for seamless club set continuity.
    pub weight_harmonic: f32,
    pub weight_chroma_continuity: f32,
    pub weight_bpm: f32,
    pub weight_energy: f32,

    /// Optional probability (`0.0..=1.0`, default `0.0`) of triggering a contrast quick-cut slam.
    pub wordplay_surprise_chance: f32,
    /// Minimum seamless transitions before another contrast quick-cut fires.
    pub min_tracks_between_surprises: usize,
    /// Length in binary bars of a contrast quick-cut transition (`4` or `8`).
    pub wordplay_pivot_bars: u32,
    /// Optional explicit user-configured pivot words (empty by default; never triggers on generic filenames).
    pub wordplay_pivot_words: Vec<String>,
}

impl Default for DjRules {
    fn default() -> Self {
        Self {
            style_persona: StylePersona::AmsterdamAcid,
            max_vocal_pitch_shift_pct: 3.0,
            vocal_sidechain_amount: 0.0,
            vocal_filter_bypass: true,
            vocal_glide_lock: true,
            vocal_air_hz: 14_000.0,
            sub_mono_cutoff_hz: 120.0,
            transition_mud_dip_db: -3.0,
            source_mode: SourceMode::Originals,
            smart_kick_engine: false,
            live_kick_drive: 0.0,
            techno_rumble_amount: 0.0,
            sidechain_ducking: 0.0,
            auto_sub_carve: 0.65,
            pre_drop_kick_cut: false,
            max_play_secs: 150.0,
            lyrics_heavy_max_secs: 115.0,
            vocal_density_threshold: 0.45,
            let_chorus_complete: true,
            chorus_hold_max_secs: 32.0,
            avoid_switching_on_words: true,
            vocal_hold_max_secs: 18.0,
            loop_clean_instrumental_tune: true,
            skip_slow_intros: true,
            align_incoming_drop_to_bass_swap: true,
            pre_drop_tease_bars: 8,
            transition_bars: 16,
            fl_loop_beats: 8.0,
            techno_bed_intensity: 0.0,
            harmonic_drone_glue: 0.0,
            min_bpm: 124.0,
            max_bpm: 148.0,
            tempo_cluster_ordering: true,
            max_bpm_jump_preferred: 6.0,
            weight_harmonic: 0.25,
            weight_chroma_continuity: 0.20,
            weight_bpm: 0.40,
            weight_energy: 0.15,
            wordplay_surprise_chance: 0.0,
            min_tracks_between_surprises: 4,
            wordplay_pivot_bars: 8,
            wordplay_pivot_words: Vec::new(),
        }
    }
}

impl DjRules {
    /// Loads and parses a `rules.md` file from disk, falling back cleanly to defaults for any
    /// omitted keys.
    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        Ok(Self::from_markdown(&content))
    }

    /// Parses `key: value` rule directives from `rules.md` (either inside a ```rules block
    /// or anywhere in the Markdown document).
    pub fn from_markdown(markdown: &str) -> Self {
        let mut rules = Self::default();
        let mut inside_rules_fence = false;
        let mut saw_rules_fence = false;

        for line in markdown.lines() {
            if line.trim().eq_ignore_ascii_case("```rules") {
                saw_rules_fence = true;
                break;
            }
        }

        for raw_line in markdown.lines() {
            let trimmed = raw_line.trim();
            if saw_rules_fence {
                if trimmed.eq_ignore_ascii_case("```rules") {
                    inside_rules_fence = true;
                    continue;
                }
                if inside_rules_fence && trimmed.starts_with("```") {
                    inside_rules_fence = false;
                    continue;
                }
                if !inside_rules_fence {
                    continue;
                }
            }

            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }

            let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
                continue;
            };
            let key = raw_key.trim().to_ascii_lowercase();
            let val = raw_val.split('#').next().unwrap_or("").trim();
            if val.is_empty() {
                continue;
            }

            match key.as_str() {
                "style_persona" | "persona" => {
                    rules.style_persona = StylePersona::from_str_lossy(val);
                }
                "max_vocal_pitch_shift_pct" | "max_pitch_shift_pct" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_vocal_pitch_shift_pct = v.clamp(0.0, 6.0);
                    }
                }
                "vocal_sidechain_amount" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.vocal_sidechain_amount = v.clamp(0.0, 0.05);
                    }
                }
                "vocal_filter_bypass" => {
                    if let Some(b) = parse_bool(val) {
                        rules.vocal_filter_bypass = b;
                    }
                }
                "vocal_glide_lock" => {
                    if let Some(b) = parse_bool(val) {
                        rules.vocal_glide_lock = b;
                    }
                }
                "vocal_air_hz" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.vocal_air_hz = v.clamp(11_000.0, 16_000.0);
                    }
                }
                "sub_mono_cutoff_hz" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.sub_mono_cutoff_hz = v.clamp(0.0, 180.0);
                    }
                }
                "transition_mud_dip_db" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.transition_mud_dip_db = v.clamp(-6.0, 0.0);
                    }
                }
                "source_mode" => match val.to_ascii_lowercase().as_str() {
                    "originals" | "original" | "raw" | "club" => {
                        rules.source_mode = SourceMode::Originals;
                    }
                    "remixes" | "remix" | "extended" => rules.source_mode = SourceMode::Remixes,
                    "hybrid" | "mixed" | "both" => rules.source_mode = SourceMode::Hybrid,
                    _ => {}
                },
                "smart_kick_engine" => {
                    if let Some(b) = parse_bool(val) {
                        rules.smart_kick_engine = b;
                    }
                }
                "live_kick_drive" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.live_kick_drive = v.clamp(0.0, 1.0);
                    }
                }
                "techno_rumble_amount" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.techno_rumble_amount = v.clamp(0.0, 0.85);
                    }
                }
                "sidechain_ducking" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.sidechain_ducking = v.clamp(0.0, 0.65);
                    }
                }
                "auto_sub_carve" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.auto_sub_carve = v.clamp(0.0, 0.92);
                    }
                }
                "pre_drop_kick_cut" => {
                    if let Some(b) = parse_bool(val) {
                        rules.pre_drop_kick_cut = b;
                    }
                }
                "max_play_secs" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.max_play_secs = v.clamp(24.0, 420.0);
                    }
                }
                "lyrics_heavy_max_secs" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.lyrics_heavy_max_secs = v.clamp(20.0, 300.0);
                    }
                }
                "vocal_density_threshold" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.vocal_density_threshold = v.clamp(0.15, 0.90);
                    }
                }
                "let_chorus_complete" => {
                    if let Some(b) = parse_bool(val) {
                        rules.let_chorus_complete = b;
                    }
                }
                "chorus_hold_max_secs" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.chorus_hold_max_secs = v.clamp(4.0, 90.0);
                    }
                }
                "avoid_switching_on_words" => {
                    if let Some(b) = parse_bool(val) {
                        rules.avoid_switching_on_words = b;
                    }
                }
                "vocal_hold_max_secs" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.vocal_hold_max_secs = v.clamp(2.0, 45.0);
                    }
                }
                "loop_clean_instrumental_tune" => {
                    if let Some(b) = parse_bool(val) {
                        rules.loop_clean_instrumental_tune = b;
                    }
                }
                "skip_slow_intros" => {
                    if let Some(b) = parse_bool(val) {
                        rules.skip_slow_intros = b;
                    }
                }
                "align_incoming_drop_to_bass_swap" => {
                    if let Some(b) = parse_bool(val) {
                        rules.align_incoming_drop_to_bass_swap = b;
                    }
                }
                "pre_drop_tease_bars" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.pre_drop_tease_bars = snap_to_binary_bars(v.clamp(4, 32));
                    }
                }
                "transition_bars" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.transition_bars = snap_to_binary_bars(v.clamp(4, 64));
                    }
                }
                "fl_loop_beats" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.fl_loop_beats = v.clamp(4.0, 16.0);
                    }
                }
                "techno_bed_intensity" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.techno_bed_intensity = v.clamp(0.0, 1.0);
                    }
                }
                "harmonic_drone_glue" => {
                    // Legacy field kept for backwards-compatible parsing; always zeroed for clean club output.
                    rules.harmonic_drone_glue = 0.0;
                }
                "tempo_cluster_ordering" => {
                    if let Some(b) = parse_bool(val) {
                        rules.tempo_cluster_ordering = b;
                    }
                }
                "max_bpm_jump_preferred" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_bpm_jump_preferred = v.clamp(2.0, 30.0);
                    }
                }
                "min_bpm" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.min_bpm = v.clamp(85.0, 165.0);
                    }
                }
                "max_bpm" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_bpm = v.clamp(95.0, 185.0);
                    }
                }
                "weight_harmonic" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.weight_harmonic = v.clamp(0.0, 1.0);
                    }
                }
                "weight_chroma_continuity" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.weight_chroma_continuity = v.clamp(0.0, 1.0);
                    }
                }
                "weight_bpm" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.weight_bpm = v.clamp(0.0, 1.0);
                    }
                }
                "weight_energy" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.weight_energy = v.clamp(0.0, 1.0);
                    }
                }
                "wordplay_surprise_chance" | "contrast_cut_chance" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.wordplay_surprise_chance = v.clamp(0.0, 1.0);
                    }
                }
                "min_tracks_between_surprises" => {
                    if let Ok(v) = val.parse::<usize>() {
                        rules.min_tracks_between_surprises = v.min(20);
                    }
                }
                "wordplay_pivot_bars" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.wordplay_pivot_bars = snap_to_binary_bars(v.clamp(4, 16));
                    }
                }
                "wordplay_pivot_words" => {
                    let words: Vec<String> = val
                        .trim_matches(|c| c == '[' || c == ']')
                        .split(',')
                        .map(|w| w.trim().trim_matches('"').trim_matches('\'').to_lowercase())
                        .filter(|w| !w.is_empty())
                        .collect();
                    rules.wordplay_pivot_words = words;
                }
                _ => {}
            }
        }

        if rules.max_bpm < rules.min_bpm {
            rules.max_bpm = rules.min_bpm + 12.0;
        }
        if rules.lyrics_heavy_max_secs > rules.max_play_secs {
            rules.lyrics_heavy_max_secs = rules.max_play_secs;
        }
        rules
    }

    /// Computes how many seconds a track should play before beginning the next overlap,
    /// tightening the window smoothly for vocal-dense tracks.
    pub fn cruise_budget_secs(&self, vocal_density: f32) -> (f64, bool) {
        let is_lyrics_heavy = vocal_density >= self.vocal_density_threshold;
        if is_lyrics_heavy {
            let excess = ((vocal_density - self.vocal_density_threshold)
                / (1.0 - self.vocal_density_threshold).max(0.1))
            .clamp(0.0, 1.0);
            let secs = self.lyrics_heavy_max_secs * (1.0 - 0.16 * f64::from(excess));
            (secs.max(32.0), true)
        } else {
            (self.max_play_secs, false)
        }
    }

    /// Matches ONLY explicitly configured pivot words (never fires on generic filename tokens).
    pub fn shared_wordplay_hook(&self, title_a: &str, title_b: &str) -> Option<String> {
        if self.wordplay_pivot_words.is_empty() {
            return None;
        }
        let a_low = title_a.to_lowercase();
        let b_low = title_b.to_lowercase();
        let a_words: Vec<&str> = a_low
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3)
            .collect();
        let b_words: Vec<&str> = b_low
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3)
            .collect();

        for hook in &self.wordplay_pivot_words {
            if a_words.iter().any(|w| w == hook) && b_words.iter().any(|w| w == hook) {
                return Some(hook.clone());
            }
        }
        None
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_transition_bars_to_strict_binary_hypermeter() {
        assert_eq!(snap_to_binary_bars(12), 8);
        assert_eq!(snap_to_binary_bars(14), 16);
        assert_eq!(snap_to_binary_bars(16), 16);
        assert_eq!(snap_to_binary_bars(24), 16);
        assert_eq!(snap_to_binary_bars(32), 32);
        assert_eq!(snap_to_binary_bars(64), 64);
    }

    #[test]
    fn parses_markdown_rules_block_and_enforces_defaults() {
        let md = r#"
# Club Mixing Rules

```rules
style_persona: berlin-hypnotic
max_play_secs: 180
lyrics_heavy_max_secs: 110
transition_bars: 32
sub_mono_cutoff_hz: 120
transition_mud_dip_db: -3.5
smart_kick_engine: false
```
"#;
        let rules = DjRules::from_markdown(md);
        assert_eq!(rules.style_persona, StylePersona::BerlinHypnotic);
        assert!((rules.max_play_secs - 180.0).abs() < f64::EPSILON);
        assert_eq!(rules.transition_bars, 32);
        assert!(!rules.smart_kick_engine);
        assert!((rules.sub_mono_cutoff_hz - 120.0).abs() < 1e-4);
        assert!((rules.transition_mud_dip_db + 3.5).abs() < 1e-4);

        let (budget, heavy) = rules.cruise_budget_secs(0.65);
        assert!(heavy);
        assert!(budget <= 110.0);
    }

    #[test]
    fn never_triggers_filename_substring_wordplay_by_default() {
        let rules = DjRules::default();
        assert!(rules
            .shared_wordplay_hook("Acid Tunnel (Original Mix)", "Warehouse Tunnel (Club Mix)")
            .is_none());
    }

    #[test]
    fn enforces_safety_clamps() {
        let md = r#"
```rules
max_vocal_pitch_shift_pct: 12.0
vocal_sidechain_amount: 0.45
transition_mud_dip_db: -18.0
transition_bars: 12
```
"#;
        let rules = DjRules::from_markdown(md);
        assert!((rules.max_vocal_pitch_shift_pct - 6.0).abs() < 1e-6);
        assert!((rules.vocal_sidechain_amount - 0.05).abs() < 1e-6);
        assert!((rules.transition_mud_dip_db + 6.0).abs() < 1e-6);
        assert_ne!(rules.transition_bars, 12);
    }
}
