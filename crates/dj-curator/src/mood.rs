use dj_audio::mixer::MixStyleConfig;
use dj_core::planner::EnergyCurve;

/// Built-in mood presets tuned around Hindi/Indian music + KI/KI-inspired techno & trance mixing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoodPreset {
    /// Hypnotic Bollywood + driving techno/trance blends (KI/KI x Desi club energy).
    TechnoBollywood,
    /// Dark 3 AM warehouse acid-techno + moody Hindi/Sufi underground cuts.
    LateNightAcid,
    /// Soaring 90s KI/KI euphoric trance + emotional Hindi vocal anthems.
    EuphoricTrance,
    /// Meditative Qawwali & Sufi vocals over relentless hypnotic techno grooves.
    SufiHypnotic,
    /// Peak-time Hindi + Punjabi + Tamil kuthu rave energy.
    DesiRave,
    /// Warm melodic Hindi indie & downtempo/deep-house Indian grooves.
    ChillSunset,
    /// Any custom free-form mood description entered by the DJ.
    Custom(String),
}

/// Resolved mood profile driving both the audio mixing style and rolling 5-song query curation.
#[derive(Debug, Clone)]
pub struct MoodProfile {
    pub preset: MoodPreset,
    pub slug: String,
    pub description: String,
    pub mix_style: MixStyleConfig,
    pub energy_curve: EnergyCurve,
    pub queries: Vec<String>,
}

impl MoodProfile {
    pub fn from_input(input: &str) -> Self {
        let normalized = input.trim().to_lowercase();
        let preset = match normalized.as_str() {
            "" | "techno-bollywood" | "kiki-desi" | "bollywood-techno" | "techno" | "party" => {
                MoodPreset::TechnoBollywood
            }
            "late-night-acid" | "acid" | "dark" | "warehouse" | "midnight" => {
                MoodPreset::LateNightAcid
            }
            "euphoric-trance" | "trance" | "kiki" | "euphoric" | "uplifting" => {
                MoodPreset::EuphoricTrance
            }
            "sufi-hypnotic" | "sufi" | "qawwali" | "hypnotic" | "spiritual" => {
                MoodPreset::SufiHypnotic
            }
            "desi-rave" | "rave" | "banger" | "peak" | "punjabi" => MoodPreset::DesiRave,
            "chill-sunset" | "chill" | "sunset" | "melodic" | "lofi" => MoodPreset::ChillSunset,
            other => MoodPreset::Custom(other.to_string()),
        };

        Self::for_preset(preset)
    }

    pub fn for_preset(preset: MoodPreset) -> Self {
        match preset {
            MoodPreset::TechnoBollywood => Self {
                preset: MoodPreset::TechnoBollywood,
                slug: "techno-bollywood".to_string(),
                description: "KI/KI-inspired high-energy techno & trance blended with iconic Hindi & occasional regional club cuts".to_string(),
                mix_style: MixStyleConfig::kiki_desi_techno(),
                energy_curve: EnergyCurve::WarmUp {
                    start: 0.55,
                    peak: 0.94,
                },
                queries: vec![
                    "Chaiyya Chaiyya techno remix audio".into(),
                    "Dum Maaro Dum remix electronic hindi audio".into(),
                    "Nucleya Bass Rani hindi electronic audio".into(),
                    "Ghungroo remix club mix hindi audio".into(),
                    "Muqabla remix electronic hindi audio".into(),
                    "Chammak Challo club remix hindi audio".into(),
                    "Malang title track remix hindi electronic audio".into(),
                    "Kala Chashma club mix hindi audio".into(),
                    "Aaj Ki Raat club remix hindi audio".into(),
                    "Mundian To Bach Ke Punjabi electronic remix audio".into(),
                    "Rowdy Baby tamil remix club audio".into(),
                    "90s acid trance hypnotic 138 bpm club track audio".into(),
                ],
            },
            MoodPreset::LateNightAcid => Self {
                preset: MoodPreset::LateNightAcid,
                slug: "late-night-acid".to_string(),
                description: "Dark 3 AM Berlin/Amsterdam acid techno fused with moody Hindi & underground Indian electronica".to_string(),
                mix_style: MixStyleConfig::hypnotic_extended(),
                energy_curve: EnergyCurve::PeakAndRelease {
                    start: 0.65,
                    peak: 0.96,
                    end: 0.70,
                },
                queries: vec![
                    "Lifafa Jaago electronic hindi audio".into(),
                    "Jiya Jale electronic techno remix hindi audio".into(),
                    "Dhan Te Nan remix electronic hindi audio".into(),
                    "Nucleya Laung Gawacha audio".into(),
                    "Khoya Khoya Chand remix electronic hindi audio".into(),
                    "Bhool Bhulaiyaa techno remix hindi audio".into(),
                    "Pardesi Dev D remix electronic hindi audio".into(),
                    "hypnotic acid techno 138 bpm driving kick audio".into(),
                    "Bhaag D K Bose club remix hindi audio".into(),
                    "Aarambh Hai Prachand techno remix hindi audio".into(),
                ],
            },
            MoodPreset::EuphoricTrance => Self {
                preset: MoodPreset::EuphoricTrance,
                slug: "euphoric-trance".to_string(),
                description: "Uplifting KI/KI 90s trance energy paired with soaring emotional Hindi vocals".to_string(),
                mix_style: MixStyleConfig::hypnotic_extended(),
                energy_curve: EnergyCurve::WarmUp {
                    start: 0.50,
                    peak: 0.95,
                },
                queries: vec![
                    "Tere Bina Guru remix electronic hindi audio".into(),
                    "Kun Faya Kun electronic melodic remix hindi audio".into(),
                    "Masakali remix club hindi audio".into(),
                    "Sooraj Dooba Hain club remix hindi audio".into(),
                    "Ilahi remix electronic hindi audio".into(),
                    "Subhanallah remix club hindi audio".into(),
                    "euphoric 90s trance 138 bpm anthem audio".into(),
                    "Tum Hi Ho trance remix hindi audio".into(),
                    "Rang De Basanti club remix hindi audio".into(),
                    "Badtameez Dil club remix hindi audio".into(),
                ],
            },
            MoodPreset::SufiHypnotic => Self {
                preset: MoodPreset::SufiHypnotic,
                slug: "sufi-hypnotic".to_string(),
                description: "Hypnotic Qawwali & Sufi vocals woven into rolling techno percussion".to_string(),
                mix_style: MixStyleConfig::hypnotic_extended(),
                energy_curve: EnergyCurve::Steady { target: 0.72 },
                queries: vec![
                    "Dama Dam Mast Qalandar electronic remix audio".into(),
                    "Afreen Afreen electronic remix hindi audio".into(),
                    "Chaap Tilak electronic remix sufi audio".into(),
                    "Nooran Sisters Patakha Guddi electronic remix audio".into(),
                    "Khwaja Mere Khwaja deep house remix audio".into(),
                    "Jugni electronic remix punjabi sufi audio".into(),
                    "hypnotic tribal techno percussion 132 bpm audio".into(),
                    "Tere Bin Nahi Lagda electronic remix audio".into(),
                    "Chhap Tilak Sab Cheeni techno house remix audio".into(),
                    "Bhar Do Jholi electronic remix audio".into(),
                ],
            },
            MoodPreset::DesiRave => Self {
                preset: MoodPreset::DesiRave,
                slug: "desi-rave".to_string(),
                description: "High-octane peak-time Hindi, Punjabi & Tamil rave bangers with relentless kick loops".to_string(),
                mix_style: MixStyleConfig::kiki_desi_techno(),
                energy_curve: EnergyCurve::Steady { target: 0.92 },
                queries: vec![
                    "Sheila Ki Jawani club remix hindi audio".into(),
                    "Kar Gayi Chull club remix hindi audio".into(),
                    "Brown Munde club remix punjabi audio".into(),
                    "Naatu Naatu club remix audio".into(),
                    "Lungi Dance club remix hindi audio".into(),
                    "Oo Antava club remix audio".into(),
                    "Amplifier Imran Khan club remix punjabi audio".into(),
                    "Kajra Re club remix hindi audio".into(),
                    "hard groove techno 140 bpm club weapon audio".into(),
                    "Dilliwaali Girlfriend club remix hindi audio".into(),
                ],
            },
            MoodPreset::ChillSunset => Self {
                preset: MoodPreset::ChillSunset,
                slug: "chill-sunset".to_string(),
                description: "Warm sunset melodic Hindi indie, Ritviz & deep-house Indian grooves".to_string(),
                mix_style: MixStyleConfig::chill_groove(),
                energy_curve: EnergyCurve::PeakAndRelease {
                    start: 0.35,
                    peak: 0.65,
                    end: 0.40,
                },
                queries: vec![
                    "Ritviz Udd Gaye audio".into(),
                    "Ritviz Liggi audio".into(),
                    "Ritviz Sage audio".into(),
                    "Prateek Kuhad Kasoor electronic remix audio".into(),
                    "Lifafa Nikamma audio".into(),
                    "Iktara deep house remix hindi audio".into(),
                    "Pashmina Fitoor electronic remix hindi audio".into(),
                    "Saibo melodic house remix hindi audio".into(),
                    "Raabta deep house remix hindi audio".into(),
                    "melodic organic house 122 bpm sitar groove audio".into(),
                ],
            },
            MoodPreset::Custom(custom) => {
                let slug = sanitize_slug(&custom);
                let queries = vec![
                    format!("{custom} hindi remix electronic audio"),
                    format!("{custom} bollywood techno remix audio"),
                    format!("{custom} hindi club mix audio"),
                    format!("{custom} indian electronic song audio"),
                    format!("{custom} punjabi bass remix audio"),
                    format!("{custom} sufi electronic remix audio"),
                    format!("{custom} bollywood house mix audio"),
                    format!("{custom} hindi dance track audio"),
                    format!("{custom} tamil remix club audio"),
                    format!("{custom} techno trance 136 bpm audio"),
                ];
                Self {
                    preset: MoodPreset::Custom(custom.clone()),
                    slug,
                    description: format!(
                        "Custom mood '{custom}' blending Hindi, regional Indian & techno grooves"
                    ),
                    mix_style: MixStyleConfig::kiki_desi_techno(),
                    energy_curve: EnergyCurve::WarmUp {
                        start: 0.50,
                        peak: 0.88,
                    },
                    queries,
                }
            }
        }
    }

    pub fn list_presets() -> &'static [(&'static str, &'static str)] {
        &[
            (
                "techno-bollywood",
                "KI/KI-inspired techno & trance blended with Hindi + regional club tracks (default)",
            ),
            (
                "late-night-acid",
                "Dark 3 AM warehouse acid-techno + moody Hindi/Indian electronica",
            ),
            (
                "euphoric-trance",
                "Uplifting 90s KI/KI trance + soaring Hindi vocal anthems",
            ),
            (
                "sufi-hypnotic",
                "Hypnotic Qawwali & Sufi vocals over driving techno kicks",
            ),
            (
                "desi-rave",
                "Peak-time Hindi + Punjabi + Tamil kuthu rave bangers",
            ),
            (
                "chill-sunset",
                "Warm melodic Hindi indie, Ritviz & deep-house Indian grooves",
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
    fn resolves_builtin_and_custom_moods() {
        let kiki = MoodProfile::from_input("techno-bollywood");
        assert_eq!(kiki.preset, MoodPreset::TechnoBollywood);
        assert!(kiki.queries.len() >= 10);

        let custom = MoodProfile::from_input("Monsoon Midnight Mumbai!");
        assert_eq!(custom.slug, "monsoon-midnight-mumbai");
        assert!(custom.queries.len() >= 5);
    }
}
