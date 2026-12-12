# DJ Orchestrator — Style, Vocal Purity & Mixing Rules (`rules.md`)

Edit this file anytime — the live DJ orchestrator **watches and hot-reloads `rules.md` automatically** (every ~2 seconds) without restarting playback.

## DJ Persona & Style Philosophy
- **Lineage:** KI/KI-inspired hypnotic club techno blended with **original studio Indian music** (Hindi, Punjabi, Tamil, Telugu, Sufi, and timeless Bollywood classics).
- **Vocal Purity First (NON-NEGOTIABLE):** Original Indian singers (Asha Bhosle, Arijit Singh, Sunidhi Chauhan, Sukhwinder Singh, Dhanush, Shilpa Rao) are the soul of the mix. Vocals MUST stay studio-clean, warm, airy, natural-pitched, and 100% free of warble, pumping, chipmunking, or robotic filter modulation:
  - **Constant playback rate (zero wow & flutter):** Every deck plays at a rock-steady studio rate — NEVER rubber-band a song's playback speed beat-to-beat. Instead, the live 909 drum grid follows the song's groove.
  - **Zero vocal pitch-glides:** Lock each deck's playback speed and echo tempo while its vocals are audible. Any BPM shift happens strictly inside a short vocal-free drum bridge.
  - **Zero vocal sidechain pumping:** Sidechain ducking carves `bass` and gently breathes `other` instrumentation ONLY — the isolated `vocals` stem stays steady and un-pumped (`vocal_sidechain_amount: 0.0`).
  - **Zero resonant filter sweeps on vocals:** Resonant DJ high-pass/low-pass sweeps shape instruments (`drums`, `bass`, `other`) ONLY; vocals bypass the resonant filter (`vocal_filter_bypass: true`) so voices never turn nasal or hollow.
  - **Natural pitch tolerance:** Cap varispeed pitch shift to `<= 2.0%` (`max_vocal_pitch_shift_pct: 2.0`, <= 0.34 semitones). Tracks far outside the club BPM window play at their natural `1.000x` tempo and bridge cleanly via vocal-free percussion.
- **Live 4-Stem Remix Integration:** Separate studio tracks into `drums`, `bass`, `vocals`, and `other` stems, carve the sub `<105 Hz` pocket cleanly, lock a tight warm TR-909 kick + mono Berlin sub-rumble + crisp percussion into the track's own groove, and preserve generous mastering headroom so the limiter never pumps the voice.
- **Let the Chorus Finish & Never Cut Mid-Word:** Hold at 100% volume until an active chorus completes naturally. Enter incoming songs on clean phrase boundaries (instrumental intro/groove bars or Bar 1 of a fresh phrase) — never drop the needle mid-syllable.
- **Tempo-Clustered Club Flow:** Order sets along smooth ascending/clustered BPM arcs (e.g., `118 -> 118 -> 125 -> 126 BPM`) instead of random whiplash tempo cliffs. Keep transitions tight, musical, and loudness-consistent — never abandon the dancefloor in a long empty synthetic drum loop.

## Configurable Rules

```rules
# === 1. Vocal Purity & Anti-Modulation Laws (NON-NEGOTIABLE) ===
# Maximum natural varispeed pitch shift allowed on vocal tracks (percent, 0.0 - 3.0).
# <= 2.0% (~0.34 semitones) keeps iconic Bollywood voices 100% natural with zero chipmunk/demon shift.
max_vocal_pitch_shift_pct: 2.0
# Sidechain ducking applied to the isolated vocal stem (0.0 = pure steady voice, hard max 0.05).
vocal_sidechain_amount: 0.0
# Bypass resonant DJ filter sweeps on the vocal stem so voices NEVER sound nasal, hollow, or warbly.
vocal_filter_bypass: true
# Lock deck playback speed & echo tempo while vocals are audible; glide BPM ONLY on vocal-free bridges.
vocal_glide_lock: true
# Natural studio vocal top-end air cutoff in Hz (11000 - 16000; preserves studio breath & sheen).
vocal_air_hz: 13500

# === 2. Source Mode & Live Smart Kick Remix Engine ===
# Song source: originals (clean studio Hindi/Indian songs remixed LIVE!), remixes, or hybrid.
source_mode: originals
# Enable intelligent 4-stem 909 kick + mono Berlin rumble + percussion + instrumental sidechain.
smart_kick_engine: true
# Live techno kick/groove drive over original songs (0.0 = raw song, 0.62 = balanced club, 1.0 = rave).
live_kick_drive: 0.62
# Tuned mono Berlin sub-rumble tucked cleanly underneath the 909 kick (0.0 - 0.85).
techno_rumble_amount: 0.34
# Rhythmic sidechain ducking on BASS & gentle OTHER instruments ONLY (vocals follow vocal_sidechain_amount).
sidechain_ducking: 0.24
# Auto-carve the original song's <140Hz sub band when the 909 kick is active to prevent bass mud (0.0 - 0.92).
auto_sub_carve: 0.68
# Pull the 909 kick cleanly before a track's Drop so the Drop hits with genuine club impact.
pre_drop_kick_cut: true

# === 3. Pacing & Lyrics-Heavy Discipline ===
# Normal maximum seconds to cruise a track before looking for a clean exit.
max_play_secs: 68
# Shorter maximum seconds when a track is detected as lyrics/vocal-heavy.
lyrics_heavy_max_secs: 44
# Vocal-to-mix density threshold (0.0 - 1.0) above which a track uses tighter club pacing.
vocal_density_threshold: 0.46

# === 4. Chorus Respect & No-Word-Cut Guard ===
# NEVER lower volume or switch mid-chorus — if a chorus is active, let it complete cleanly!
let_chorus_complete: true
# Maximum extra seconds to hold while waiting for an active chorus to finish cleanly.
chorus_hold_max_secs: 36
# Avoid starting a seamless switch while lyrics/words are actively singing (except intentional Wordplay).
avoid_switching_on_words: true
# Maximum extra seconds to wait for a clean instrumental breath after a chorus finishes.
vocal_hold_max_secs: 20
# Loop the track's cleanest vocal-free instrumental tune/groove bar during seamless blends.
loop_clean_instrumental_tune: true

# === 5. Pick & Drop Weight ===
# Skip slow/empty intros and jump cleanly to the phrase-aligned pre-drop groove.
skip_slow_intros: true
# Align incoming track entry so its Drop lands cleanly on the downbeat Bass Swap without cutting words.
align_incoming_drop_to_bass_swap: true
# Bars before Drop to start teasing the incoming track in the background (typically 8 or 12).
pre_drop_tease_bars: 8

# === 6. Tight Transitions & Club Tempo Window ===
# Total overlapping bars for seamless/drum-bridge transitions (16 = tight pro club flow).
transition_bars: 16
# FL-Studio vocal-free beat/tune loop length in beats during Phase 2 breaks (4 = 1 bar, 8 = 2 bars).
fl_loop_beats: 8
# Driving 909 percussion bed level during transitions (0.0 - 1.0).
techno_bed_intensity: 0.62
# Subtle warm sine harmonic pad glue underneath transitions (0.0 - 0.35; zero harsh sawtooth buzz).
harmonic_drone_glue: 0.10
# Preferred club floor BPM window (songs inside play at 1.000x native tempo; songs far outside stay native).
min_bpm: 116
max_bpm: 136

# === 7. Tempo-Clustered Setlist Flow & Track Selection ===
# Sort local & queued sets along smooth ascending/clustered BPM arcs (avoid wild 118 -> 90 -> 118 cliffs).
tempo_cluster_ordering: true
# Preferred maximum BPM jump between consecutive songs before applying a strong selection penalty.
max_bpm_jump_preferred: 10.0
# Weighting for next-track continuity (tempo proximity leads, balanced with Camelot key & chroma texture).
weight_bpm: 0.45
weight_harmonic: 0.25
weight_chroma_continuity: 0.20
weight_energy: 0.10

# === 8. Wordplay & Surprise Factor (ONLY time switching on words is intentional!) ===
# Probability (0.0 - 1.0) of executing a vocal-echo surprise pivot instead of a seamless blend.
wordplay_surprise_chance: 0.18
# Minimum seamless mixes between two surprise pivots so surprises stay impactful.
min_tracks_between_surprises: 3
# Length in bars of a vocal-hook echo surprise pivot (typically 8 bars).
wordplay_pivot_bars: 8
# Trigger words in track titles/hooks that invite a playful word-based switch.
wordplay_pivot_words: raat, dil, ishq, nasha, mast, jaan, pyar, bass, dance, night, fire, chaiyya, challo, kala, malang, sufi, tere, mera, yaar
```
