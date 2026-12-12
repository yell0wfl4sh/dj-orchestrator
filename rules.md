# DJ Orchestrator — Style & Mixing Rules (`rules.md`)

Edit this file anytime — the live DJ orchestrator **watches and hot-reloads `rules.md` automatically** (every ~2 seconds) without restarting playback.

## DJ Persona & Style Philosophy
- **Lineage:** KI/KI hypnotic high-energy trance/acid-techno blended with Indian music (primarily Hindi, with occasional Punjabi, Tamil, Sufi, and underground techno surprises).
- **Never play a full song end-to-end:** Club energy dies when a 4–6 minute song drags through long verses. Enter near the groove/drop, ride the peak weight, and start blending out cleanly before momentum dips.
- **Lyrics-heavy discipline:** Hindi songs carry strong vocals. When a track is lyrics-heavy, cut the cruise window shorter right after the hook/drop and carve out outgoing mids so two vocalists never clash.
- **Pick & Drop with weight:** Skip dead intros. Align the incoming track so its **Drop** slams right onto the downbeat **Bass Swap**.
- **Invisible seamless continuity:** Always keep an underlying sonic thread running in the background (filtered beat/kick loop + subtle key-locked harmonic pad + 909 pulse) and prioritize tracks with matching harmonic/chroma color so transitions feel like one continuous evolving track rather than a switch.
- **Occasional Wordplay / Surprise Pivot:** Every few tracks, use a vocal-hook echo freeze (or shared lyrical word) to take a thrilling surprise turn into an unexpected track or different vibe.

## Configurable Rules

```rules
# === 1. Pacing & Lyrics-Heavy Discipline ===
# Normal maximum seconds to cruise a track before starting the next overlap.
max_play_secs: 78
# Shorter maximum seconds when a track is detected as lyrics/vocal-heavy.
lyrics_heavy_max_secs: 46
# Vocal-to-kick density threshold (0.0 - 1.0) above which a track is treated as lyrics-heavy.
vocal_density_threshold: 0.44

# === 2. Pick & Drop Weight ===
# Skip slow/empty intros and jump cleanly to the pre-drop groove phrase.
skip_slow_intros: true
# Align incoming track entry so its Drop lands right on the downbeat Bass Swap!
align_incoming_drop_to_bass_swap: true
# Bars before Drop to start teasing the incoming track in the background (typically 8 or 12).
pre_drop_tease_bars: 12

# === 3. Seamless Thread & FL Beat-Break Mixing ===
# Total overlapping bars for seamless transitions (16 = tight club, 24 = hypnotic KI/KI journey).
transition_bars: 16
# FL-Studio beat/kick loop length in beats during the transition break (4 = 1 bar, 8 = 2 bars).
fl_loop_beats: 4
# Driving 909 kick/hat percussion bed level during breaks & transitions (0.0 - 1.0).
techno_bed_intensity: 0.42
# Subtle key-locked hypnotic pad/drone bridging the background between tracks (0.0 - 0.6).
harmonic_drone_glue: 0.22
# Target BPM window for the club floor.
min_bpm: 124
max_bpm: 142

# === 4. Intelligent Next-Track Continuity ===
# Weighting for seamless track selection (chroma = underlying tune/chord texture).
weight_harmonic: 0.35
weight_chroma_continuity: 0.30
weight_bpm: 0.25
weight_energy: 0.10

# === 5. Wordplay & Surprise Factor ===
# Probability (0.0 - 1.0) of executing a vocal-echo surprise pivot instead of a seamless blend.
wordplay_surprise_chance: 0.24
# Minimum seamless mixes between two surprise pivots so surprises stay impactful.
min_tracks_between_surprises: 3
# Length in bars of a vocal-hook echo surprise pivot (typically 8 bars).
wordplay_pivot_bars: 8
# Trigger words in track titles/hooks that invite a playful word-based switch.
wordplay_pivot_words: raat, dil, ishq, nasha, mast, jaan, pyar, bass, dance, night, fire, chaiyya, challo, kala, malang, sufi, tere, mera, yaar
```
