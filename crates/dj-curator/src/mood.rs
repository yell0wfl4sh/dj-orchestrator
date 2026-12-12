use dj_audio::mixer::MixStyleConfig;
use dj_core::planner::EnergyCurve;
use dj_core::rules::SourceMode;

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

        Self::for_preset(preset, source_mode)
    }

    pub fn for_preset(preset: MoodPreset, source_mode: SourceMode) -> Self {
        let (slug, description, mix_style, energy_curve, original_queries, remix_queries) =
            match &preset {
                MoodPreset::TechnoBollywood => (
                    "techno-bollywood".to_string(),
                    "Original Hindi & regional Indian classics remixed LIVE with KI/KI 909 kicks & Berlin rumble".to_string(),
                    MixStyleConfig::kiki_desi_techno(),
                    EnergyCurve::WarmUp {
                        start: 0.55,
                        peak: 0.94,
                    },
                    vec![
                        "Chaiyya Chaiyya Dil Se Sukhwinder Singh original audio".into(),
                        "Aaj Ki Raat Stree 2 Madhubanti Bagchi official audio".into(),
                        "Dum Maaro Dum Asha Bhosle R D Burman original audio".into(),
                        "Ghungroo War Arijit Singh Shilpa Rao original audio".into(),
                        "Muqabla Humse Hai Muqabala A R Rahman original audio".into(),
                        "Kala Chashma Baar Baar Dekho Amar Arshi original audio".into(),
                        "Chammak Challo Ra One Akon Vishal Shekhar original audio".into(),
                        "Malang Title Track Ved Sharma original audio".into(),
                        "Badtameez Dil Benny Dayal Pritam original audio".into(),
                        "Mundian To Bach Ke Panjabi MC original audio".into(),
                        "Rowdy Baby Maari 2 Dhanush Yuvan Shankar Raja original audio".into(),
                        "Sheila Ki Jawani Sunidhi Chauhan original audio".into(),
                    ],
                    vec![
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
                    ],
                ),
                MoodPreset::LateNightAcid => (
                    "late-night-acid".to_string(),
                    "Dark 3 AM moody Hindi & underground Indian originals driven by acid-techno kicks".to_string(),
                    MixStyleConfig::hypnotic_extended(),
                    EnergyCurve::PeakAndRelease {
                        start: 0.65,
                        peak: 0.96,
                        end: 0.70,
                    },
                    vec![
                        "Jiya Jale Dil Se Lata Mangeshkar A R Rahman original audio".into(),
                        "Lifafa Jaago original audio".into(),
                        "Dhan Te Nan Kaminey Vishal Bhardwaj original audio".into(),
                        "Pardesi Dev D Amit Trivedi original audio".into(),
                        "Nucleya Laung Gawacha original audio".into(),
                        "Bhaag D K Bose Delhi Belly Ram Sampath original audio".into(),
                        "Aarambh Hai Prachand Gulaal Piyush Mishra original audio".into(),
                        "Bhool Bhulaiyaa Title Track Neeraj Shridhar original audio".into(),
                        "Sadda Haq Rockstar Mohit Chauhan A R Rahman original audio".into(),
                        "Emotional Attyachar Dev D Amit Trivedi original audio".into(),
                    ],
                    vec![
                        "Lifafa Jaago electronic hindi audio".into(),
                        "Jiya Jale electronic techno remix hindi audio".into(),
                        "Dhan Te Nan remix electronic hindi audio".into(),
                        "Nucleya Laung Gawacha audio".into(),
                        "Khoya Khoya Chand remix electronic hindi audio".into(),
                        "Bhool Bhulaiyaa techno remix hindi audio".into(),
                        "Pardesi Dev D remix electronic hindi audio".into(),
                        "hypnotic acid techno 138 bpm driving kick audio".into(),
                    ],
                ),
                MoodPreset::EuphoricTrance => (
                    "euphoric-trance".to_string(),
                    "Soaring emotional Hindi vocal originals lifted onto hypnotic 90s KI/KI trance kicks".to_string(),
                    MixStyleConfig::hypnotic_extended(),
                    EnergyCurve::WarmUp {
                        start: 0.50,
                        peak: 0.95,
                    },
                    vec![
                        "Tere Bina Guru A R Rahman Chinmayi original audio".into(),
                        "Dil Se Re A R Rahman original audio".into(),
                        "Masakali Delhi 6 Mohit Chauhan A R Rahman original audio".into(),
                        "Sooraj Dooba Hain Arijit Singh original audio".into(),
                        "Ilahi Yeh Jawaani Hai Deewani Arijit Singh original audio".into(),
                        "Kun Faya Kun Rockstar A R Rahman original audio".into(),
                        "Subhanallah Sreeram Shilpa Rao Pritam original audio".into(),
                        "Rang De Basanti Title Track Daler Mehndi A R Rahman original audio".into(),
                        "Tum Se Hi Jab We Met Mohit Chauhan original audio".into(),
                        "O Re Piya Rahat Fateh Ali Khan original audio".into(),
                    ],
                    vec![
                        "Tere Bina Guru remix electronic hindi audio".into(),
                        "Kun Faya Kun electronic melodic remix hindi audio".into(),
                        "Masakali remix club hindi audio".into(),
                        "Sooraj Dooba Hain club remix hindi audio".into(),
                        "Ilahi remix electronic hindi audio".into(),
                        "euphoric 90s trance 138 bpm anthem audio".into(),
                    ],
                ),
                MoodPreset::SufiHypnotic => (
                    "sufi-hypnotic".to_string(),
                    "Original Qawwali & Sufi vocals woven live over relentless Berlin techno percussion".to_string(),
                    MixStyleConfig::hypnotic_extended(),
                    EnergyCurve::Steady { target: 0.72 },
                    vec![
                        "Dama Dam Mast Qalandar Nooran Sisters original audio".into(),
                        "Afreen Afreen Rahat Fateh Ali Khan Coke Studio original audio".into(),
                        "Chaap Tilak Abida Parveen Rahat Fateh Ali Khan Coke Studio audio".into(),
                        "Patakha Guddi Highway Nooran Sisters A R Rahman original audio".into(),
                        "Khwaja Mere Khwaja Jodhaa Akbar A R Rahman original audio".into(),
                        "Jugni Arif Lohar Meesha Shafi Coke Studio original audio".into(),
                        "Tajdar e Haram Atif Aslam Coke Studio original audio".into(),
                        "Tere Bin Nahi Lagda Nusrat Fateh Ali Khan original audio".into(),
                        "Nadaan Parindey Rockstar Mohit Chauhan A R Rahman original audio".into(),
                    ],
                    vec![
                        "Dama Dam Mast Qalandar electronic remix audio".into(),
                        "Afreen Afreen electronic remix hindi audio".into(),
                        "Chaap Tilak electronic remix sufi audio".into(),
                        "Nooran Sisters Patakha Guddi electronic remix audio".into(),
                        "Khwaja Mere Khwaja deep house remix audio".into(),
                        "hypnotic tribal techno percussion 132 bpm audio".into(),
                    ],
                ),
                MoodPreset::DesiRave => (
                    "desi-rave".to_string(),
                    "High-octane original Hindi, Punjabi & Tamil bangers turbo-charged with live 909 kicks".to_string(),
                    MixStyleConfig::kiki_desi_techno(),
                    EnergyCurve::Steady { target: 0.92 },
                    vec![
                        "Naatu Naatu RRR Rahul Sipligunj Kaala Bhairava original audio".into(),
                        "Kar Gayi Chull Kapoor and Sons Badshah Fazilpuria original audio".into(),
                        "Brown Munde AP Dhillon Gurinder Gill original audio".into(),
                        "Lungi Dance Yo Yo Honey Singh original audio".into(),
                        "Oo Antava Pushpa Indravathi Chauhan Devi Sri Prasad original audio".into(),
                        "Amplifier Imran Khan original audio".into(),
                        "Kajra Re Bunty Aur Babli Alisha Chinai Shankar Mahadevan original audio".into(),
                        "Dilliwaali Girlfriend Arijit Singh Sunidhi Chauhan original audio".into(),
                        "London Thumakda Queen Amit Trivedi original audio".into(),
                    ],
                    vec![
                        "Sheila Ki Jawani club remix hindi audio".into(),
                        "Kar Gayi Chull club remix hindi audio".into(),
                        "Brown Munde club remix punjabi audio".into(),
                        "Naatu Naatu club remix audio".into(),
                        "Lungi Dance club remix hindi audio".into(),
                        "Oo Antava club remix audio".into(),
                    ],
                ),
                MoodPreset::ChillSunset => (
                    "chill-sunset".to_string(),
                    "Warm original Hindi indie & Indian electronica over gentle melodic grooves".to_string(),
                    MixStyleConfig::chill_groove(),
                    EnergyCurve::PeakAndRelease {
                        start: 0.35,
                        peak: 0.65,
                        end: 0.40,
                    },
                    vec![
                        "Ritviz Udd Gaye official audio".into(),
                        "Ritviz Liggi official audio".into(),
                        "Ritviz Sage official audio".into(),
                        "Prateek Kuhad Kasoor official audio".into(),
                        "Lifafa Nikamma official audio".into(),
                        "Iktara Wake Up Sid Kavita Seth Amit Trivedi original audio".into(),
                        "Pashmina Fitoor Amit Trivedi original audio".into(),
                        "Saibo Shor in the City Shreya Ghoshal Tochi Raina original audio".into(),
                        "Raabta Agent Vinod Arijit Singh Pritam original audio".into(),
                    ],
                    vec![
                        "Ritviz Udd Gaye audio".into(),
                        "Ritviz Liggi audio".into(),
                        "Iktara deep house remix hindi audio".into(),
                        "Pashmina Fitoor electronic remix hindi audio".into(),
                        "Saibo melodic house remix hindi audio".into(),
                    ],
                ),
                MoodPreset::Custom(custom) => (
                    sanitize_slug(custom),
                    format!(
                        "Custom mood '{custom}' — original Hindi & Indian tracks remixed LIVE"
                    ),
                    MixStyleConfig::kiki_desi_techno(),
                    EnergyCurve::WarmUp {
                        start: 0.50,
                        peak: 0.88,
                    },
                    vec![
                        format!("{custom} hindi song original official audio"),
                        format!("{custom} bollywood song original audio"),
                        format!("{custom} indian indie song original audio"),
                        format!("{custom} punjabi song original audio"),
                        format!("{custom} sufi song original audio"),
                        format!("{custom} tamil song original audio"),
                        format!("{custom} A R Rahman original audio"),
                        format!("{custom} Amit Trivedi original audio"),
                    ],
                    vec![
                        format!("{custom} hindi remix electronic audio"),
                        format!("{custom} bollywood techno remix audio"),
                        format!("{custom} hindi club mix audio"),
                        format!("{custom} punjabi bass remix audio"),
                        format!("{custom} techno trance 136 bpm audio"),
                    ],
                ),
            };

        let queries = match source_mode {
            SourceMode::Originals => original_queries,
            SourceMode::Remixes => remix_queries,
            SourceMode::Hybrid => {
                // Interleave 2 originals for every 1 remix/techno cut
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
                "techno-bollywood",
                "Original Hindi & regional classics remixed live with KI/KI 909 kicks & rumble (default)",
            ),
            (
                "late-night-acid",
                "Dark 3 AM moody Hindi & underground Indian tracks over acid-techno kicks",
            ),
            (
                "euphoric-trance",
                "Soaring Hindi vocal anthems lifted onto hypnotic 90s KI/KI trance kicks",
            ),
            (
                "sufi-hypnotic",
                "Original Qawwali & Sufi vocals woven over relentless Berlin techno percussion",
            ),
            (
                "desi-rave",
                "Peak-time original Hindi, Punjabi & Tamil bangers turbo-charged with live kicks",
            ),
            (
                "chill-sunset",
                "Warm original Hindi indie, Ritviz & melodic grooves",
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
        assert_eq!(kiki.source_mode, SourceMode::Originals);
        assert_eq!(kiki.cache_folder, "techno-bollywood-originals");
        assert!(kiki.queries.len() >= 10);
        assert!(kiki.queries[0].contains("original"));

        let custom = MoodProfile::from_input("Monsoon Midnight Mumbai!");
        assert_eq!(custom.slug, "monsoon-midnight-mumbai");
        assert!(custom.queries.len() >= 5);
    }
}
