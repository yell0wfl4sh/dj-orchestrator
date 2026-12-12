# DJ Orchestrator — Style & Mixing Rules (`rules.md`)

Edit this file anytime — the live DJ orchestrator **watches and hot-reloads `rules.md` automatically** (every ~2 seconds) without restarting playback.

## DJ Persona & Style Philosophy
- **Lineage:** KI/KI hypnotic high-energy trance/acid-techno blended with Indian music (primarily Hindi, with occasional Punjabi, Tamil, Sufi, and underground techno surprises).
- **Never play a full song end-to-end:** Club energy dies when a 4–6 minute song drags through long verses. Enter near the groove/drop, ride the peak weight, and switch cleanly while energy is high.
- **Lyrics-heavy discipline:** Hindi songs carry strong vocals. When a track is lyrics-heavy, use a tighter club play window — **but NEVER cut mid-word or turn down volume in the middle of a chorus!**
- **Let the chorus finish:** If a chorus is currently playing when the exit window arrives, hold at **100% volume** and let the chorus complete naturally before starting the switch.
- **Avoid switching on words (unless doing Wordplay):** Switching in the middle of active lyrics always sounds awkward. Wait for an instrumental breath / groove bar before entering a seamless switch. Only switch on words intentionally during a `WordplaySurprise` vocal-echo pivot.
- **Read the music, loop the tune, pick the drop:** Read the track's bar-by-bar structure to find its **cleanest instrumental tune/beat loop** (zero chopped vocals), loop that groove underneath, and land the incoming track's heaviest **Drop** right on the downbeat **Bass Swap**.
- **Invisible seamless continuity:** Match tracks by harmonic Camelot key + 12-bin chroma tonal texture while weaving a subtle key-locked harmonic pad + FL tune loop + 909 pulse underneath so the floor never feels an abrupt switch.

## Configurable Rules

```rules
# === 1. Pacing & Lyrics-Heavy Discipline ===
# Normal maximum seconds to cruise a track before looking for a clean exit.
max_play_secs: 78
# Shorter maximum seconds when a track is detected as lyrics/vocal-heavy.
lyrics_heavy_max_secs: 46
# Vocal-to-kick density threshold (0.0 - 1.0) above which a track is treated as lyrics-heavy.
vocal_density_threshold: 0.44

# === 2. Chorus Respect & No-Word-Cut Guard ===
# NEVER turn down volume or switch mid-chorus — if a chorus is active, let it complete!
let_chorus_complete: true
# Maximum extra seconds to hold while waiting for an active chorus to finish cleanly.
chorus_hold_max_secs: 36
# Avoid switching while lyrics/words are actively singing (except during intentional Wordplay pivots).
avoid_switching_on_words: true
# Maximum extra seconds to wait for a clean instrumental breath after a chorus finishes.
vocal_hold_max_secs: 18
# Read the track structure and loop its cleanest instrumental tune/beat bar (never chop vocals!).
loop_clean_instrumental_tune: true

# === 3. Pick & Drop Weight ===
# Skip slow/empty intros and jump cleanly to the pre-drop groove phrase.
skip_slow_intros: true
# Align incoming track entry so its Drop lands right on the downbeat Bass Swap!
align_incoming_drop_to_bass_swap: true
# Bars before Drop to start teasing the incoming track in the background (typically 8 or 12).
pre_drop_tease_bars: 12

# === 4. Seamless Thread & FL Tune-Loop Mixing ===
# Total overlapping bars for seamless transitions (16 = tight club, 24 = hypnotic KI/KI journey).
transition_bars: 16
# FL-Studio beat/tune loop length in beats during the transition break (4 = 1 bar, 8 = 2 bars).
fl_loop_beats: 8
# Driving 909 kick/hat percussion bed level during breaks & transitions (0.0 - 1.0).
techno_bed_intensity: 0.42
# Subtle key-locked hypnotic pad/drone bridging the background between tracks (0.0 - 0.6).
harmonic_drone_glue: 0.22
# Target BPM window for the club floor.
min_bpm: 124
max_bpm: 142

# === 5. Intelligent Next-Track Continuity ===
# Weighting for seamless track selection (chroma = underlying tune/chord texture).
weight_harmonic: 0.35
weight_chroma_continuity: 0.30
weight_bpm: 0.25
weight_energy: 0.10

# === 6. Wordplay & Surprise Factor (ONLY time switching on words is intentional!) ===
# Probability (0.0 - 1.0) of executing a vocal-echo surprise pivot instead of a seamless blend.
wordplay_surprise_chance: 0.22
# Minimum seamless mixes between two surprise pivots so surprises stay impactful.
min_tracks_between_surprises: 3
# Length in bars of a vocal-hook echo surprise pivot (typically 8 bars).
wordplay_pivot_bars: 8
# Trigger words in track titles/hooks that invite a playful word-based switch.
wordplay_pivot_words: raat, dil, ishq, nasha, mast, jaan, pyar, bass, dance, night, fire, chaiyya, challo, kala, malang, sufi, tere, mera, yaar
```
