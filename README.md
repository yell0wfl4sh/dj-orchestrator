# dj-orchestrator

A real-time **AI DJ, Live 4-Stem Techno Remix & FL-Studio Arrangement Engine** written in Rust — built to mix **original Indian / Hindi (and occasional regional & underground techno)** songs with **Demucs GPU 4-stem separation (`drums`, `bass`, `vocals`, `other`)**, transient-locked beat tracking, **editable hot-reloaded `rules.md`**, key-aware FL transitions (`HARMONIC MELODY BLEND` vs `DRUM-BRIDGE DROP` vs `ACAPELLA WORDPLAY`), a Smart Vocal-Boundary Unmute Gate, a 60fps hypnotic Web UI with expandable **FL-Studio 4-Stem Breakdown Viewer**, and a rolling 5-song mood downloader.

## Customizable DJ Rulebook (`rules.md`)

All DJ style, live remix & pacing instincts live cleanly in [rules.md](rules.md) and **hot-reload live every ~2 seconds** while music plays:
- **Live 4-Stem Techno Remixing of Originals (`source_mode: originals`):** Fetches original studio songs and remixes them live — steep 24 dB/oct `340 Hz` drums kick-cut + `105 Hz` bass sub-carve, punchy TR-909 kick + pre-LPF saturated mono Berlin sub-rumble (`<114 Hz`), tiered per-stem sidechain ducking, dedicated 3.2:1 vocal compressor + de-harsh EQ, shared studio room + 2.5:1 VCA mixbus glue compressor, and rubato/beatless intro respect (holds the 909 out until the groove lands!).
- **Never cut a chorus or switch mid-word:** Caps cruise time (`max_play_secs`, shorter `lyrics_heavy_max_secs` for lyrics-heavy songs), holds 100% volume until an active chorus finishes (`let_chorus_complete`), and uses a real-time **Smart Vocal-Boundary Unmute Gate** on incoming `vocals` stems so singers never enter mid-syllable.
- **Intelligent Key-Aware FL Transitions:**
  - **Compatible keys (`>= 65%` Camelot match & close BPM) -> `HARMONIC MELODY BLEND`:** Smooth overlapping melodies + vocal-free 4-stem FL loops + dark Berlin bridge pad -> Bar 12 breathless kick cut -> Bar 13 sub-boom Drop Slam.
  - **Clashing keys (`< 65%`) or wide BPM gap -> `DRUM-BRIDGE DROP`:** Zero melodic dissonance — dub-echoes outgoing vocals/melody out first -> executes a vocal-free tempo glide inside a hypnotic Berlin drum bridge + dark tension pad locked to the incoming track's key -> sweeps incoming hook + unbroken pre-drop vocal pickup -> Bar 12 breathless cut -> Bar 13 chest-hitting sub-boom Drop Slam!
  - **Occasional `ACAPELLA WORDPLAY`:** Isolates outgoing studio vocals into rhythmic dotted-eighth dub echo before dropping unexpectedly into a hook-linked track.

## How the Mixing Engine Works

Inspired by hypnotic Berlin/Amsterdam techno & trance DJs (like **KI/KI**) and FL Studio beat-slicing workflows, transitions overlap for **16–24 bars** in four beat-locked stages:

1. **Phase 1 — Tease in Background (Bars 1–6):** Incoming track locks sample-accurately to Beat 1 and glides in tempo toward the master clock. Its **Sub/Kick band (`< 140 Hz`) is killed** while its Hindi vocals/melody and highs bloom through a resonant high-pass sweep.
2. **Phase 2 — FL Beat Break & Kick Loop (Bars 7–10):** Outgoing deck captures a **click-free 1-bar / 2-bar beat-locked loop**, isolating its kicks and percussion while carving out mid-range vocals so the incoming track's vocals/melody take center stage. A phase-locked **909 techno kick/hat percussion bed** reinforces the pulse so dancefloor energy never dips.
3. **Phase 3 — Tension Build & Downbeat Bass Swap (Bars 11–12):** Outgoing loop halves into a tight FL build roll with tempo-synced dotted-eighth dub echo, then on the **exact Bar 13 downbeat** the bass swaps instantaneously (`Outgoing Sub -> 0`, `Incoming Sub -> 1.0`). Zero muddy double kicks.
4. **Phase 4 — Ghost Echo Ride-Out (Bars 13–16):** Outgoing percussion & dub-delay tail sweep up through a resonant high-pass filter and dissolve cleanly under the incoming groove.

## Workspace Layout

```text
dj-orchestrator/
├── Cargo.toml                  # Cargo workspace root
├── crates/
│   ├── dj-core/                # Pure Rust domain model, Camelot harmonic scoring & planner (zero deps)
│   ├── dj-audio/               # Real-time DSP & mixing engine:
│   │   └── src/
│   │       ├── analysis.rs     # BPM, downbeat phase, Camelot key, cues & auto-gain loudness
│   │       ├── stems.rs        # Demucs 4-stem loader, transient-locked BeatGrid & FL arrangement sections
│   │       ├── dsp.rs          # 4-band LR4 isolator, resonant DJ filter, dub delay, VCA glue bus, limiter
│   │       ├── slicer.rs       # FL-style vocal-free loop slicer, 909 + saturated Berlin rumble, riser & drop boom
│   │       ├── deck_player.rs  # 4-stem deck, per-stem HPF/sidechain, vocal compressor & smart vocal unmute gate
│   │       ├── mixer.rs        # Dual-deck AutoDjEngine with key-aware FL transition choreography
│   │       └── io.rs           # Symphonia decoder (MP3/WAV/FLAC/OGG/M4A), cpal live output, WAV export
│   ├── dj-curator/             # Mood profiles (Hindi/Indian + techno) & rolling 5-song yt-dlp downloader
│   ├── dj-adapters/            # MIDI / OSC / Stdout control backends
│   └── dj-cli/                 # `dj-orchestrator` live booth CLI, FL-Studio Web UI & offline mix renderer
├── tools/
│   └── stem_analyzer.py        # Optional GPU Demucs (`htdemucs`) 4-stem separator & transient beat tracker
├── docs/architecture.md        # Signal flow & architecture notes
└── .github/workflows/ci.yml    # GitHub Actions CI (fmt, clippy, test)
```

## Quickstart

### Live Auto-DJ Mode + Hypnotic 60fps Booth UI (`http://127.0.0.1:7777`)

Requires `yt-dlp` and `ffmpeg` on `PATH` (WinGet installs are auto-discovered) for automatic mood-based downloading:

```powershell
# Launch live speaker mixing + hypnotic Web UI (opens in browser automatically with --open):
cargo run --release -p dj-cli -- live --mood techno-bollywood --lookahead 5 --open

# Keyboard shortcuts inside the Web UI:
#   L     Toggle expanded FL-Studio 4-Stem Arrangement Breakdown Viewer
#   Z     Toggle Zen mode (ambient full-screen hypnotic visuals)
#   F     Fullscreen
#   M     Mix Now (trigger 16-bar key-aware FL transition on next bar downbeat)
#   S     Surprise (trigger Acapella Wordplay vocal-echo pivot)
#   Space Pause / Resume
#   Click DRM / BAS / VOC / MEL on either deck to mute/unmute individual stems live!

# Try other built-in moods or switch moods live inside the browser UI:
cargo run --release -p dj-cli -- moods
cargo run --release -p dj-cli -- live --mood euphoric-trance --open
cargo run --release -p dj-cli -- live --mood sufi-hypnotic --record sets/sufi_live.wav --open
cargo run --release -p dj-cli -- live --mood "monsoon midnight mumbai techno" --open
```

### Mix Your Own Local Folder of Songs (Offline)

```powershell
# Live speakers:
cargo run --release -p dj-cli -- live --local-dir C:\path\to\hindi-tracks --mood techno-bollywood

# Fast offline WAV render:
cargo run --release -p dj-cli -- render --local-dir C:\path\to\hindi-tracks --out sets/my_mix.wav --duration 300
```

### Instant Zero-Download Audio Demo (Synthesized Indian Raga + Dhol + 909 Techno)

```powershell
cargo run --release -p dj-cli -- synth-mix --out sets/kiki_desi_demo.wav --duration 68
```

### Analyze Any Audio File

```powershell
cargo run -p dj-cli -- analyze path/to/song.mp3
```

## Tests & Checks

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

MIT — see [LICENSE](LICENSE).
