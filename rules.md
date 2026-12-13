# DJ Orchestrator — Club Mixing & Signal Hygiene Rules (`rules.md`)

Edit this file anytime — the live DJ orchestrator **watches and hot-reloads `rules.md` automatically** (every ~2 seconds) without restarting playback.

## Mixing Philosophy
- **Respect Mastered Club Low-End:** Underground electronic records are already engineered for club sound systems. Keep mastered drums and sub-bass untouched by default (`smart_kick_engine: false`) and enforce strict **single-owner Sub-Bass Mutex** (`<100 Hz`) so two kicks never collide during a blend.
- **Elliptical Sub-Bass Mono & Low-Mid Clarity:** Sum `<120 Hz` strictly to mono on the master bus (`sub_mono_cutoff_hz: 120`) for tight phase-coherent club sub punch, and apply a gentle `220 Hz` mud dip (`transition_mud_dip_db: -3.0`) whenever two decks overlap.
- **Binary Phrase Hypermeter:** Lock transitions strictly to binary club phrasing (`4`, `8`, `16`, `32`, or `64` bars) anchored to real downbeats — never cut across odd bar counts or mid-phrase.
- **Zero Loudness Craters & Clean Vocal Boundaries:** Keep continuous groove energy across every transition (no empty synthetic drum cavities). When tracks contain vocals, let active vocal phrases complete cleanly, bypass resonant filters with phase-compensated routing, and avoid dual-vocal overlaps.
- **Multi-Scale Set Architecture:** Order crates along tempo-clustered club arcs combining macro warm-up → peak → release tension with directional Camelot harmony and chroma continuity.

## Configurable Rules

```rules
# === 1. Club Persona & Tempo Window ===
# Built-in personas: amsterdam-acid, berlin-hypnotic, groove-techno, deep-melodic, broken-electro
style_persona: amsterdam-acid
# Preferred club floor BPM window.
min_bpm: 124
max_bpm: 148
# Order sets along smooth tempo-clustered & multi-scale energy arcs.
tempo_cluster_ordering: true
# Preferred maximum BPM jump between consecutive tracks before penalizing.
max_bpm_jump_preferred: 6.0

# === 2. Master Low-End Hygiene & Vocal Routing ===
# Elliptical master sub-bass mono-maker cutoff in Hz (0 = off, 120 = club standard).
sub_mono_cutoff_hz: 120
# Dynamic 220 Hz low-mid scoop (dB, -6.0 to 0.0) applied smoothly while two decks overlap.
transition_mud_dip_db: -3.0
# Maximum natural pitch shift allowed when beatmatching (percent, 0.0 - 6.0).
max_vocal_pitch_shift_pct: 3.0
# Sidechain ducking applied to isolated vocals (0.0 = steady voice, max 0.05).
vocal_sidechain_amount: 0.0
# Bypass resonant DJ filters on isolated vocals using all-pass phase compensation.
vocal_filter_bypass: true
# Lock deck playback speed & echo tempo while vocals are active.
vocal_glide_lock: true
# Natural studio vocal top-end air lowpass cutoff in Hz (11000 - 16000).
vocal_air_hz: 14000

# === 3. Source Mode & Optional Auxiliary Drum Layer ===
# Track curation preference: originals (studio/original club mixes), remixes (extended edits), or hybrid.
source_mode: originals
# Auxiliary 909 kick/rumble reinforcement (false = keep mastered club records 100% intact!).
smart_kick_engine: false
live_kick_drive: 0.0
techno_rumble_amount: 0.0
sidechain_ducking: 0.0
auto_sub_carve: 0.65
pre_drop_kick_cut: false

# === 4. Pacing & Phrase Respect ===
# Normal maximum seconds to let a track breathe before queuing the next transition.
max_play_secs: 150
# Shorter maximum seconds when a track is vocal-heavy.
lyrics_heavy_max_secs: 115
# Vocal prominence threshold (0.0 - 1.0) triggering vocal pacing & cooldown guards.
vocal_density_threshold: 0.45
# Hold active vocal choruses until completion before exiting.
let_chorus_complete: true
chorus_hold_max_secs: 32
# Avoid cutting across active vocal syllables.
avoid_switching_on_words: true
vocal_hold_max_secs: 18
# Loop clean vocal-free rhythmic bars when extending outgoing groove tails.
loop_clean_instrumental_tune: true

# === 5. Cueing & Binary Transition Phrasing ===
# Skip silent or beatless intros and start cleanly on the opening rhythmic groove.
skip_slow_intros: true
# Align incoming track entry so its drop or phrase impact lands on the downbeat Bass Swap.
align_incoming_drop_to_bass_swap: true
# Binary bars before the incoming drop to start teasing in (4, 8, or 16).
pre_drop_tease_bars: 8
# Default overlapping transition length in binary bars (4, 8, 16, 32, or 64).
transition_bars: 16
# Beat loop length in beats when holding an instrumental tail (4 or 8).
fl_loop_beats: 8
# Auxiliary percussion intensity during transitions (0.0 = pure two-deck club mixing).
techno_bed_intensity: 0.0

# === 6. Track Selection Continuity Weights ===
weight_bpm: 0.40
weight_harmonic: 0.25
weight_chroma_continuity: 0.20
weight_energy: 0.15

# === 7. Optional Contrast Quick-Cut ===
# Probability (0.0 - 1.0) of executing a Beat-1 contrast quick-cut (0.0 = smooth deterministic routing).
wordplay_surprise_chance: 0.0
min_tracks_between_surprises: 4
wordplay_pivot_bars: 8
```
