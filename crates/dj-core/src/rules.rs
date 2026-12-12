use std::fs;
use std::path::Path;

/// Controls whether the curator downloads original tracks (to be remixed live by our Smart Kick Engine),
/// pre-remixed club cuts, or a hybrid mix of both.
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

/// Configurable DJ style, phrasing, smart-kick remix, continuity, and surprise rules loaded from `rules.md`.
///
/// Designed to be human-editable in Markdown and hot-reloaded while the orchestrator runs live.
#[derive(Debug, Clone, PartialEq)]
pub struct DjRules {
    /// Maximum natural varispeed pitch shift allowed on vocal tracks (percent, `0.0..=3.0`).
    pub max_vocal_pitch_shift_pct: f32,
    /// Sidechain ducking applied to the isolated vocal stem (`0.0..=0.05`, default `0.0`).
    pub vocal_sidechain_amount: f32,
    /// Bypass resonant DJ filter sweeps on the isolated vocal stem so voices stay pure & uncolored.
    pub vocal_filter_bypass: bool,
    /// Lock each deck's playback speed & dub-echo tempo while its vocals are audible.
    pub vocal_glide_lock: bool,
    /// Natural studio vocal top-end air lowpass cutoff in Hz (`11_000..=16_000`).
    pub vocal_air_hz: f32,

    /// Whether to download clean original songs (remixed live!) vs pre-remixed club tracks.
    pub source_mode: SourceMode,
    /// Enable full-time intelligent 909 kick, Berlin sub-rumble, offbeat hats & sidechain ducking.
    pub smart_kick_engine: bool,
    /// Overall live techno kick/groove drive over original songs (`0.0..=1.0`).
    pub live_kick_drive: f32,
    /// Tuned rolling Berlin techno sub-rumble intensity underneath the 909 kick (`0.0..=0.85`).
    pub techno_rumble_amount: f32,
    /// Rhythmic sidechain ducking on bass & gentle melody around each kick (`0.0..=0.65`).
    pub sidechain_ducking: f32,
    /// Auto-carve amount on the original song's `<140Hz` sub when our 909 kick is active (`0.0..=0.92`).
    pub auto_sub_carve: f32,
    /// Pull kicks before a track's Drop for tension so the Drop lands with maximum club weight.
    pub pre_drop_kick_cut: bool,

    /// Normal maximum cruise duration (seconds) before beginning the next overlapping transition.
    pub max_play_secs: f64,
    /// Shorter maximum cruise duration (seconds) for lyrics/vocal-heavy tracks.
    pub lyrics_heavy_max_secs: f64,
    /// Vocal density threshold (`0.0..=1.0`) above which a track switches early.
    pub vocal_density_threshold: f32,

    /// Never lower volume or switch mid-chorus — let an active chorus finish cleanly!
    pub let_chorus_complete: bool,
    /// Max extra seconds to hold while an active chorus completes.
    pub chorus_hold_max_secs: f64,
    /// Avoid starting a seamless switch while lyrics/words are actively singing.
    pub avoid_switching_on_words: bool,
    /// Max extra seconds to wait for a clean instrumental breath after a chorus.
    pub vocal_hold_max_secs: f64,
    /// Loop the track's cleanest instrumental tune/groove bar instead of chopping vocals.
    pub loop_clean_instrumental_tune: bool,

    /// Skip silent or slow vocal intros and pick up cleanly at the pre-drop groove bar.
    pub skip_slow_intros: bool,
    /// Align incoming track start so its Drop lands right on the downbeat Bass Swap.
    pub align_incoming_drop_to_bass_swap: bool,
    /// Bars before the incoming track's Drop to start teasing it in the background.
    pub pre_drop_tease_bars: u32,

    /// Total overlapping bars for seamless KI/KI + FL blends.
    pub transition_bars: u32,
    /// FL-Studio style beat/kick loop length in beats (`4.0` = 1 bar, `8.0` = 2 bars).
    pub fl_loop_beats: f64,
    /// 909 techno percussion bed intensity during FL breaks (`0.0..=1.0`).
    pub techno_bed_intensity: f32,
    /// Subtle key-locked hypnotic pad bridging seams (`0.0..=0.35`).
    pub harmonic_drone_glue: f32,
    /// Floor and ceiling for the club BPM window.
    pub min_bpm: f32,
    pub max_bpm: f32,

    /// Order sets along smooth ascending/clustered BPM arcs instead of random zig-zags.
    pub tempo_cluster_ordering: bool,
    /// Preferred maximum BPM jump between consecutive songs before applying a strong penalty.
    pub max_bpm_jump_preferred: f32,

    /// Selection weights for invisible seamless flow.
    pub weight_harmonic: f32,
    pub weight_chroma_continuity: f32,
    pub weight_bpm: f32,
    pub weight_energy: f32,

    /// Probability (`0.0..=1.0`) of executing a Wordplay / Vocal-Echo Surprise Pivot.
    pub wordplay_surprise_chance: f32,
    /// Minimum seamless transitions before another surprise pivot fires.
    pub min_tracks_between_surprises: usize,
    /// Length in bars of a Wordplay Vocal-Echo Surprise Pivot.
    pub wordplay_pivot_bars: u32,
    /// Hook words in titles that invite a wordplay surprise jump.
    pub wordplay_pivot_words: Vec<String>,
}

impl Default for DjRules {
    fn default() -> Self {
        Self {
            max_vocal_pitch_shift_pct: 2.0,
            vocal_sidechain_amount: 0.0,
            vocal_filter_bypass: true,
            vocal_glide_lock: true,
            vocal_air_hz: 13_500.0,
            source_mode: SourceMode::Originals,
            smart_kick_engine: true,
            live_kick_drive: 0.62,
            techno_rumble_amount: 0.34,
            sidechain_ducking: 0.24,
            auto_sub_carve: 0.68,
            pre_drop_kick_cut: true,
            max_play_secs: 68.0,
            lyrics_heavy_max_secs: 44.0,
            vocal_density_threshold: 0.46,
            let_chorus_complete: true,
            chorus_hold_max_secs: 36.0,
            avoid_switching_on_words: true,
            vocal_hold_max_secs: 20.0,
            loop_clean_instrumental_tune: true,
            skip_slow_intros: true,
            align_incoming_drop_to_bass_swap: true,
            pre_drop_tease_bars: 8,
            transition_bars: 16,
            fl_loop_beats: 8.0,
            techno_bed_intensity: 0.62,
            harmonic_drone_glue: 0.10,
            min_bpm: 116.0,
            max_bpm: 136.0,
            tempo_cluster_ordering: true,
            max_bpm_jump_preferred: 10.0,
            weight_harmonic: 0.25,
            weight_chroma_continuity: 0.20,
            weight_bpm: 0.45,
            weight_energy: 0.10,
            wordplay_surprise_chance: 0.18,
            min_tracks_between_surprises: 3,
            wordplay_pivot_bars: 8,
            wordplay_pivot_words: vec![
                "raat", "dil", "ishq", "nasha", "mast", "jaan", "pyar", "bass", "dance", "night",
                "fire", "chaiyya", "challo", "kala", "malang", "sufi", "tere", "mera", "yaar",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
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

        // First pass checks whether a dedicated ```rules code block exists.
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
            // Strip inline comments after `#`
            let val = raw_val.split('#').next().unwrap_or("").trim();
            if val.is_empty() {
                continue;
            }

            match key.as_str() {
                "max_vocal_pitch_shift_pct" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_vocal_pitch_shift_pct = v.clamp(0.0, 3.0);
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
                "source_mode" => match val.to_ascii_lowercase().as_str() {
                    "originals" | "original" | "raw" => rules.source_mode = SourceMode::Originals,
                    "remixes" | "remix" | "club" => rules.source_mode = SourceMode::Remixes,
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
                        rules.max_play_secs = v.clamp(20.0, 360.0);
                    }
                }
                "lyrics_heavy_max_secs" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.lyrics_heavy_max_secs = v.clamp(16.0, 240.0);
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
                        rules.pre_drop_tease_bars = v.clamp(4, 24);
                    }
                }
                "transition_bars" => {
                    if let Ok(v) = val.parse::<u32>() {
                        rules.transition_bars = v.clamp(8, 32);
                    }
                }
                "fl_loop_beats" => {
                    if let Ok(v) = val.parse::<f64>() {
                        rules.fl_loop_beats = v.clamp(2.0, 16.0);
                    }
                }
                "techno_bed_intensity" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.techno_bed_intensity = v.clamp(0.0, 1.0);
                    }
                }
                "harmonic_drone_glue" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.harmonic_drone_glue = v.clamp(0.0, 0.35);
                    }
                }
                "tempo_cluster_ordering" => {
                    if let Some(b) = parse_bool(val) {
                        rules.tempo_cluster_ordering = b;
                    }
                }
                "max_bpm_jump_preferred" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_bpm_jump_preferred = v.clamp(2.0, 40.0);
                    }
                }
                "min_bpm" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.min_bpm = v.clamp(85.0, 160.0);
                    }
                }
                "max_bpm" => {
                    if let Ok(v) = val.parse::<f32>() {
                        rules.max_bpm = v.clamp(95.0, 175.0);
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
                "wordplay_surprise_chance" => {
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
                        rules.wordplay_pivot_bars = v.clamp(4, 16);
                    }
                }
                "wordplay_pivot_words" => {
                    let words: Vec<String> = val
                        .trim_matches(|c| c == '[' || c == ']')
                        .split(',')
                        .map(|w| w.trim().trim_matches('"').trim_matches('\'').to_lowercase())
                        .filter(|w| !w.is_empty())
                        .collect();
                    if !words.is_empty() {
                        rules.wordplay_pivot_words = words;
                    }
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
    /// automatically tightening the window for lyrics-heavy songs.
    pub fn cruise_budget_secs(&self, vocal_density: f32) -> (f64, bool) {
        let is_lyrics_heavy = vocal_density >= self.vocal_density_threshold;
        if is_lyrics_heavy {
            // Smoothly tighten further if extremely vocal-dense.
            let excess = ((vocal_density - self.vocal_density_threshold)
                / (1.0 - self.vocal_density_threshold).max(0.1))
            .clamp(0.0, 1.0);
            let secs = self.lyrics_heavy_max_secs * (1.0 - 0.18 * f64::from(excess));
            (secs.max(24.0), true)
        } else {
            (self.max_play_secs, false)
        }
    }

    /// Checks whether two track titles share a configured wordplay pivot word.
    pub fn shared_wordplay_hook(&self, title_a: &str, title_b: &str) -> Option<String> {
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

        // Also catch any meaningful shared non-generic word (>= 4 chars) between the two titles!
        const STOPWORDS: &[&str] = &[
            "remix", "club", "audio", "official", "video", "song", "full", "hindi", "techno",
            "house", "track", "music", "version", "mix", "from", "feat", "with", "prod", "edit",
        ];
        for w in &a_words {
            if w.len() >= 4 && !STOPWORDS.contains(w) && b_words.contains(w) {
                return Some((*w).to_string());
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
    fn parses_markdown_rules_block() {
        let md = r#"
# Custom DJ Rules

```rules
max_play_secs: 65
lyrics_heavy_max_secs: 38
vocal_density_threshold: 0.40
align_incoming_drop_to_bass_swap: true
harmonic_drone_glue: 0.30
wordplay_surprise_chance: 0.35
wordplay_pivot_words: raat, ishq, nasha
```
"#;
        let rules = DjRules::from_markdown(md);
        assert!((rules.max_play_secs - 65.0).abs() < f64::EPSILON);
        assert!((rules.lyrics_heavy_max_secs - 38.0).abs() < f64::EPSILON);
        assert!((rules.harmonic_drone_glue - 0.30).abs() < 1e-6);
        assert_eq!(rules.wordplay_pivot_words, vec!["raat", "ishq", "nasha"]);

        let (budget, heavy) = rules.cruise_budget_secs(0.65);
        assert!(heavy);
        assert!(budget <= 38.0);
    }

    #[test]
    fn detects_shared_wordplay_hooks() {
        let rules = DjRules::default();
        let hook = rules.shared_wordplay_hook("Aaj Ki Raat Club Remix", "Raat Baaki Techno Flip");
        assert_eq!(hook.as_deref(), Some("raat"));
    }

    #[test]
    fn enforces_vocal_purity_safety_clamps() {
        let md = r#"
```rules
max_vocal_pitch_shift_pct: 9.5
vocal_sidechain_amount: 0.45
vocal_filter_bypass: true
vocal_glide_lock: true
vocal_air_hz: 14000
tempo_cluster_ordering: true
max_bpm_jump_preferred: 8.5
```
"#;
        let rules = DjRules::from_markdown(md);
        assert!((rules.max_vocal_pitch_shift_pct - 3.0).abs() < 1e-6);
        assert!((rules.vocal_sidechain_amount - 0.05).abs() < 1e-6);
        assert!(rules.vocal_filter_bypass);
        assert!(rules.vocal_glide_lock);
        assert!((rules.vocal_air_hz - 14_000.0).abs() < 1e-3);
        assert!(rules.tempo_cluster_ordering);
        assert!((rules.max_bpm_jump_preferred - 8.5).abs() < 1e-6);
    }
}
