use dj_audio::mixer::MixStyleConfig;
use dj_core::planner::EnergyCurve;
use dj_core::rules::{SourceMode, StylePersona};

/// Built-in international underground electronic & club mood presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoodPreset {
    /// High-energy Amsterdam warehouse acid, 90s rave trance & driving 134–148 BPM cuts.
    AmsterdamAcid,
    /// Deep Berlin hypnotic warehouse techno with extended architectural blends (126–136 BPM).
    BerlinHypnotic,
    /// Relentless percussive hardgroove & rolling vinyl club techno (136–144 BPM).
    GrooveTechno,
    /// Warm melodic house, deep progressive & emotional late-night club stories (118–130 BPM).
    DeepMelodic,
    /// Raw electro, breakbeat techno, UK bass & analog synth-wave (124–138 BPM).
    BrokenElectro,
    /// Any custom free-form international electronic mood description entered by the DJ.
    Custom(String),
}

/// Resolved mood profile driving both the audio mixing style and rolling 5-song query curation.
#[derive(Debug, Clone)]
pub struct MoodProfile {
    pub preset: MoodPreset,
    pub persona: StylePersona,
    pub source_mode: SourceMode,
    pub slug: String,
    pub cache_folder: String,
    pub description: String,
    pub mix_style: MixStyleConfig,
    pub energy_curve: EnergyCurve,
    pub queries: Vec<String>,
}

impl MoodProfile {
    pub fn from_input(input: &str) -> Self {
        Self::from_input_with_source(input, SourceMode::Originals)
    }

    pub fn from_input_with_source(input: &str, source_mode: SourceMode) -> Self {
        let normalized = input.trim().to_lowercase();
        let preset = match normalized.as_str() {
            "" | "amsterdam-acid" | "acid" | "rave" | "trance" | "warehouse-acid" | "peak" => {
                MoodPreset::AmsterdamAcid
            }
            "berlin-hypnotic" | "berlin" | "hypnotic" | "techno" | "warehouse" | "dark"
            | "minimal" => MoodPreset::BerlinHypnotic,
            "groove-techno" | "groove" | "hardgroove" | "rolling" | "tribal" => {
                MoodPreset::GrooveTechno
            }
            "deep-melodic" | "melodic" | "deep" | "house" | "progressive" | "sunset" | "chill" => {
                MoodPreset::DeepMelodic
            }
            "broken-electro" | "electro" | "breaks" | "broken" | "uk-bass" | "breakbeat" => {
                MoodPreset::BrokenElectro
            }
            other => MoodPreset::Custom(other.to_string()),
        };

        Self::for_preset(preset, source_mode)
    }

    pub fn for_preset(preset: MoodPreset, source_mode: SourceMode) -> Self {
        let (slug, persona, description, mix_style, energy_curve, original_queries, remix_queries) =
            match &preset {
                MoodPreset::AmsterdamAcid => (
                    "amsterdam-acid".to_string(),
                    StylePersona::AmsterdamAcid,
                    "Amsterdam warehouse acid, 90s trance euphoria & peak-time 136–148 BPM club cuts"
                        .to_string(),
                    MixStyleConfig::amsterdam_acid(),
                    EnergyCurve::ClubArc {
                        start: 0.56,
                        peak: 0.94,
                        end: 0.72,
                        wave_amp: 0.08,
                        cycles: 2.0,
                    },
                    vec![
                        "KI/KI 5 mins of acid official audio".into(),
                        "Marlon Hoffstadt It's That Time extended mix".into(),
                        "DJ Heartstring Met Her At The Love Parade original mix".into(),
                        "Narciss Action Potential original mix".into(),
                        "Age Of Love The Age Of Love Jam and Spoon Watch Out For Stella Mix".into(),
                        "Energy 52 Cafe del Mar Three N One Remix".into(),
                        "Underworld Born Slippy Nuxx original mix".into(),
                        "CJ Bolland Camargue original mix".into(),
                        "I Hate Models Daydream original mix".into(),
                        "999999999 Rave 4 Love original mix".into(),
                        "Bicep Glue original mix".into(),
                        "Emmanuel Top Acid Phase original mix".into(),
                    ],
                    vec![
                        "KI/KI acid trance club mix official audio".into(),
                        "90s acid trance extended club mix 142 bpm".into(),
                        "SPFDJ warehouse acid techno remix audio".into(),
                        "Eurotrance warehouse club edit 144 bpm audio".into(),
                        "303 acid rave extended mix 140 bpm audio".into(),
                        "Amsterdam underground acid techno club mix audio".into(),
                    ],
                ),
                MoodPreset::BerlinHypnotic => (
                    "berlin-hypnotic".to_string(),
                    StylePersona::BerlinHypnotic,
                    "Deep Berlin hypnotic warehouse techno & modular rolling dub (126–136 BPM)"
                        .to_string(),
                    MixStyleConfig::berlin_hypnotic(),
                    EnergyCurve::ClubArc {
                        start: 0.50,
                        peak: 0.86,
                        end: 0.58,
                        wave_amp: 0.06,
                        cycles: 2.5,
                    },
                    vec![
                        "Ben Klock Subzero original mix".into(),
                        "Rodhad Blind From The Inside original mix".into(),
                        "DVS1 Black Russian original mix".into(),
                        "Marcel Dettmann Corebox original mix".into(),
                        "Jeff Mills The Bells original mix".into(),
                        "Speedy J Pullover original mix".into(),
                        "Richie Hawtin Minus Orange original mix".into(),
                        "Rrose Waterfall original mix".into(),
                        "Oscar Mulero Horses original mix".into(),
                        "Luke Slater Love original mix".into(),
                        "Rene Wise Hiding original mix".into(),
                        "Floorplan Never Grow Old original mix".into(),
                    ],
                    vec![
                        "Berlin hypnotic techno 132 bpm extended mix audio".into(),
                        "Deep dub techno 130 bpm club mix audio".into(),
                        "Minimal warehouse techno 133 bpm remix audio".into(),
                        "Modular rolling techno extended mix audio".into(),
                        "Ostgut Ton style hypnotic techno club mix audio".into(),
                        "Tresor Berlin underground techno extended mix audio".into(),
                    ],
                ),
                MoodPreset::GrooveTechno => (
                    "groove-techno".to_string(),
                    StylePersona::GrooveTechno,
                    "Relentless percussive hardgroove & locked vinyl club techno (136–144 BPM)"
                        .to_string(),
                    MixStyleConfig::groove_techno(),
                    EnergyCurve::ClubArc {
                        start: 0.62,
                        peak: 0.92,
                        end: 0.70,
                        wave_amp: 0.05,
                        cycles: 2.0,
                    },
                    vec![
                        "D.Dan Post Kyiv original mix".into(),
                        "Chlar Mutual Rhythm original mix".into(),
                        "Alarico Subliminal original mix".into(),
                        "Setaoc Mass True Lies original mix".into(),
                        "Stef Mendesidis Senzo original mix".into(),
                        "Truncate Concentrate original mix".into(),
                        "Matrixxman Protocol original mix".into(),
                        "Yan Cook Acid Rain original mix".into(),
                        "Ben Sims Manipulated original mix".into(),
                        "Mark Broom Stag original mix".into(),
                        "Vil Cravo original mix".into(),
                        "Robert Hood Minimal Nation original mix".into(),
                    ],
                    vec![
                        "Hardgroove techno 140 bpm extended club mix audio".into(),
                        "Tribal groove techno 142 bpm club edit audio".into(),
                        "Rolling percussive techno 138 bpm remix audio".into(),
                        "90s funky hardgroove techno club mix audio".into(),
                        "Warehouse groove techno extended mix audio".into(),
                        "Fast hypnotic groove techno 141 bpm audio".into(),
                    ],
                ),
                MoodPreset::DeepMelodic => (
                    "deep-melodic".to_string(),
                    StylePersona::DeepMelodic,
                    "Warm melodic house, progressive underground & late-night club narratives (118–130 BPM)"
                        .to_string(),
                    MixStyleConfig::deep_melodic(),
                    EnergyCurve::ClubArc {
                        start: 0.38,
                        peak: 0.78,
                        end: 0.45,
                        wave_amp: 0.09,
                        cycles: 2.0,
                    },
                    vec![
                        "Ame Rej original mix".into(),
                        "Laurent Garnier The Man With The Red Face original mix".into(),
                        "Four Tet Lush original mix".into(),
                        "Bicep Apricots original mix".into(),
                        "Floating Points Vocoder club mix".into(),
                        "Moderat A New Error original mix".into(),
                        "Overmono So U Kno original mix".into(),
                        "DJ Koze Pick Up extended mix".into(),
                        "Rival Consoles Articulation original mix".into(),
                        "Dixon Innervisions melodic house extended mix".into(),
                        "Young Marco What You Say original mix".into(),
                        "Caribou Sun original mix".into(),
                    ],
                    vec![
                        "Melodic deep house 124 bpm extended club mix audio".into(),
                        "Innervisions melodic techno remix 123 bpm audio".into(),
                        "Balearic progressive club mix 122 bpm audio".into(),
                        "Leftfield emotional house extended mix audio".into(),
                        "Underground melodic house club remix audio".into(),
                        "Sunset progressive house 125 bpm extended mix audio".into(),
                    ],
                ),
                MoodPreset::BrokenElectro => (
                    "broken-electro".to_string(),
                    StylePersona::BrokenElectro,
                    "Raw analog electro, breakbeat techno & UK bass club weapons (124–138 BPM)"
                        .to_string(),
                    MixStyleConfig::broken_electro(),
                    EnergyCurve::ClubArc {
                        start: 0.52,
                        peak: 0.88,
                        end: 0.60,
                        wave_amp: 0.10,
                        cycles: 2.5,
                    },
                    vec![
                        "Helena Hauff Sworn To Secrecy original mix".into(),
                        "DJ Stingray 313 Purge original mix".into(),
                        "Jensen Interceptor Hydroplane original mix".into(),
                        "Drexciya Bubble Metropolis original mix".into(),
                        "Skee Mask Flyby Vfr original mix".into(),
                        "Objekt Theme From Q original mix".into(),
                        "Pearson Sound Alien Mode original mix".into(),
                        "Anthony Rother Little Computer People original mix".into(),
                        "Special Request Stairfoot Lane Bunker original mix".into(),
                        "Mall Grab Liverpool Street In The Rain original mix".into(),
                        "Batu Marius original mix".into(),
                        "Kraftwerk Numbers original audio".into(),
                    ],
                    vec![
                        "Detroit electro 132 bpm extended club mix audio".into(),
                        "Broken beat techno 130 bpm club remix audio".into(),
                        "UK bass electro 134 bpm extended mix audio".into(),
                        "Analog acid electro 128 bpm club mix audio".into(),
                        "Breakbeat warehouse club edit 134 bpm audio".into(),
                        "Leftfield electro techno extended mix audio".into(),
                    ],
                ),
                MoodPreset::Custom(custom) => (
                    sanitize_slug(custom),
                    StylePersona::AmsterdamAcid,
                    format!("Custom international club mood '{custom}'"),
                    MixStyleConfig::amsterdam_acid(),
                    EnergyCurve::ClubArc {
                        start: 0.50,
                        peak: 0.88,
                        end: 0.62,
                        wave_amp: 0.08,
                        cycles: 2.0,
                    },
                    vec![
                        format!("{custom} original mix official audio"),
                        format!("{custom} extended club mix audio"),
                        format!("{custom} underground electronic original mix"),
                        format!("{custom} techno house club mix audio"),
                        format!("{custom} analog synth club track audio"),
                        format!("{custom} warehouse electronic extended mix"),
                    ],
                    vec![
                        format!("{custom} club remix extended audio"),
                        format!("{custom} techno remix 136 bpm audio"),
                        format!("{custom} house dub mix audio"),
                        format!("{custom} underground club edit audio"),
                        format!("{custom} warehouse remix audio"),
                    ],
                ),
            };

        let queries = match source_mode {
            SourceMode::Originals => original_queries,
            SourceMode::Remixes => remix_queries,
            SourceMode::Hybrid => {
                let mut combined = Vec::new();
                let max_len = original_queries.len().max(remix_queries.len());
                for i in 0..max_len {
                    if let Some(q) = original_queries.get(i) {
                        combined.push(q.clone());
                    }
                    if i % 2 == 1 {
                        if let Some(q) = remix_queries.get(i / 2) {
                            combined.push(q.clone());
                        }
                    }
                }
                combined
            }
        };

        let cache_folder = format!("{slug}-{}", source_mode.as_str());
        Self {
            preset,
            persona,
            source_mode,
            slug,
            cache_folder,
            description,
            mix_style,
            energy_curve,
            queries,
        }
    }

    pub fn list_presets() -> &'static [(&'static str, &'static str)] {
        &[
            (
                "amsterdam-acid",
                "Amsterdam warehouse acid, 90s trance & peak-time 136–148 BPM club cuts (default)",
            ),
            (
                "berlin-hypnotic",
                "Deep Berlin hypnotic warehouse techno & modular 32-bar architectural blends",
            ),
            (
                "groove-techno",
                "Relentless percussive hardgroove & locked vinyl rolling techno (136–144 BPM)",
            ),
            (
                "deep-melodic",
                "Warm melodic house, progressive underground & late-night club stories",
            ),
            (
                "broken-electro",
                "Raw analog electro, breakbeat techno & UK bass snare-locked club cuts",
            ),
        ]
    }
}

fn sanitize_slug(input: &str) -> String {
    let mut slug = String::with_capacity(input.len());
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "custom-mood".to_string()
    } else {
        trimmed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_international_club_moods_and_custom_phrases() {
        let acid = MoodProfile::from_input("amsterdam-acid");
        assert_eq!(acid.preset, MoodPreset::AmsterdamAcid);
        assert_eq!(acid.persona, StylePersona::AmsterdamAcid);
        assert_eq!(acid.source_mode, SourceMode::Originals);
        assert_eq!(acid.cache_folder, "amsterdam-acid-originals");
        assert!(acid.queries.len() >= 10);

        let berlin = MoodProfile::from_input("berlin-hypnotic");
        assert_eq!(berlin.preset, MoodPreset::BerlinHypnotic);
        assert_eq!(berlin.mix_style.transition_bars, 32);

        let custom = MoodProfile::from_input("Detroit 3AM Modular!");
        assert_eq!(custom.slug, "detroit-3am-modular");
        assert!(custom.queries.len() >= 5);
    }
}
