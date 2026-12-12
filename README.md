# dj-orchestrator

A real-time **AI DJ & KI/KI-inspired techno beat-mixing engine** written in Rust — built to mix **Indian / Hindi (and occasional regional & underground techno)** tracks with **editable, hot-reloaded `rules.md`**, lyrics-heavy early switching, drop-aligned Pick & Drop phrasing, continuous harmonic-thread seamless blends, occasional Wordplay / Vocal-Echo Surprise Pivots, a 60fps hypnotic Web UI, and a rolling 5-song mood downloader.

## Customizable DJ Rulebook (`rules.md`)

All DJ style & pacing instincts live cleanly in [rules.md](rules.md) and **hot-reload live every ~2 seconds** while music plays:
- **Never play whole 5-minute songs:** Caps cruise time (`max_play_secs`) and automatically switches even earlier (`lyrics_heavy_max_secs`) when DSP `vocal_density` detects a lyrics-heavy Hindi track.
- **Pick & Drop with weight:** Skips slow intros (`skip_slow_intros`) and calculates incoming entry so the incoming track's **Drop** slams right onto the downbeat **Bass Swap** (`align_incoming_drop_to_bass_swap`).
- **Invisible seamless continuity:** Matches tracks using **12-bin Chroma fingerprint similarity + Camelot key + BPM**, while weaving a subtle sidechain-pumping key-locked **Harmonic Bridge Pad** + FL beat/kick loop + 909 pulse underneath the transition so it sounds like one evolving track.
- **Occasional Wordplay / Vocal-Echo Surprise Pivot:** Uses shared lyric/title hook words or timed wildcard pivots (`wordplay_surprise_chance`) to spotlight outgoing vocals into a rhythmic dub-echo freeze, then SLAM unexpectedly into a surprise track's Drop!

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
│   │       ├── dsp.rs          # 4-band LR4 (24 dB/oct) isolator, resonant DJ filter, dub delay, limiter
│   │       ├── slicer.rs       # FL-style beat-locked kick/groove loop slicer + 909 techno drum bed
│   │       ├── deck_player.rs  # Cubic pitch-sync resampler & per-deck FX chain
│   │       ├── mixer.rs        # Dual-deck AutoDjEngine with 4-phase KI/KI transition choreography
│   │       └── io.rs           # Symphonia decoder (MP3/WAV/FLAC/OGG/M4A), cpal live output, WAV export
│   ├── dj-curator/             # Mood profiles (Hindi/Indian + techno) & rolling 5-song yt-dlp downloader
│   ├── dj-adapters/            # MIDI / OSC / Stdout control backends
│   └── dj-cli/                 # `dj-orchestrator` live booth CLI & offline mix renderer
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
#   Z     Toggle Zen mode (ambient full-screen hypnotic visuals)
#   F     Fullscreen
#   M     Mix Now (trigger 16-bar KI/KI + FL overlap on next bar downbeat)
#   Space Pause / Resume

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
