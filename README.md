# dj-orchestrator

A real-time **AI Club DJ, 4-Stem Mixing Engine & 24/7 Zero-Token Radio Server** written in Rust — engineered for **international underground electronic music** (Amsterdam acid, Berlin hypnotic techno, hardgroove, deep melodic house, and broken-beat electro) with **Demucs GPU 4-stem separation (`drums`, `bass`, `vocals`, `other`)**, zero-drift transient-locked beatgrids, a **deterministic transition router** in `dj-core`, **hot-reloaded `rules.md`**, a 60fps reactive Web UI with **4-Stem Arrangement Viewer**, a **multi-loop headless 24/7 radio broadcaster (`/stream` + optional RTMP)**, and an attached static **Club Radio Website** (`site/` → GitHub Pages).

> **Live Radio Website (GitHub Pages):** [https://yell0wfl4sh.github.io/dj-orchestrator/](https://yell0wfl4sh.github.io/dj-orchestrator/)  
> Zero LLM calls or API tokens at runtime — self-host 24/7 on any low-power Linux box (`~5% CPU`, `~250 MB RAM`) and attach your node URL or deploy directly to YouTube Live / Twitch RTMP.

## Club Signal Hygiene & Mixing Engine

All mixing instincts live cleanly in [rules.md](rules.md) and **hot-reload live every ~2 seconds** while audio streams:

- **Mastered Low-End Preservation:** Club records keep their native studio kick and sub-bass untouched by default (`smart_kick_engine: false`). When two decks overlap, a strict **single-owner Sub-Bass Mutex (`<100 Hz`)** prevents double-kick mud while a master **elliptical `<120 Hz` sub-bass mono-maker** locks phase coherence (`low_mono_corr >= 0.98`).
- **Phase-Compensated 4-Band LR4 Isolator (`100 / 400 / 3000 Hz`):** Cascaded 2nd-order all-pass phase compensation guarantees flat unity summing and zero comb filtering when isolated vocals bypass resonant DJ filters.
- **Dynamic `220 Hz` Overlap Mud Carve:** Automatically scoops `-3.0 dB` at `220 Hz` during dual-deck blends and releases cleanly while cruising.
- **Strict Binary Hypermeter (`4 / 8 / 16 / 32 / 64` bars):** Every transition locks to binary club phrasing anchored to real tracked downbeats (`bar_times` binary search — zero mid-track drift).
- **Deterministic Acoustic Transition Router (`dj-core`):**
  - **`PHRASE BASS SWAP` (`16` bars):** Equal-power phrase blend with an instantaneous Beat-1 single-owner sub swap.
  - **`ARCHITECTURAL BLEND` (`32` bars):** Extended equal-power hypnotic blend with low-mid sculpting for minimal/warehouse techno.
  - **`BEAT-1 DROP SLAM` (`8–16` bars):** High-passed tease and tight tension breath into a full-band Beat-1 arrival.
  - **`SNARE-LOCK BLEND` (`8–16` bars):** Isolates `<220 Hz` on incoming broken-beat/electro cuts before a clean Beat-1 handoff.
  - **`FILTER ECHO DISSOLVE` (`8–16` bars):** Resonant HPF + warm `3.5 kHz`-damped dub delay dissolve for wide tempo jumps or harmonic clashes without loudness cavities.
  - **`HARD CUT SLAM` (`4–8` bars):** Crisp Beat-1 cut preventing dual-vocal clashes or injecting rapid floor contrast.
- **Multi-Scale Club Energy Arcs & Directional Harmony:** Crates order along tempo-clustered `ClubArc` macro/meso energy curves with harmonic-rigidity-gated directional Camelot scoring, chroma continuity, and vocal-cooldown spacing.

## Built-In International Club Moods

- **`amsterdam-acid`** *(default)* — Amsterdam warehouse acid, 90s trance euphoria & peak-time 136–148 BPM club cuts
- **`berlin-hypnotic`** — Deep Berlin hypnotic warehouse techno & modular 32-bar architectural blends (126–136 BPM)
- **`groove-techno`** — Relentless percussive hardgroove & locked rolling techno (136–144 BPM)
- **`deep-melodic`** — Warm melodic house, progressive underground & late-night club narratives (118–130 BPM)
- **`broken-electro`** — Raw analog electro, breakbeat techno & UK bass snare-locked club cuts (124–138 BPM)

## Workspace Layout

```text
dj-orchestrator/
├── Cargo.toml                  # Cargo workspace root
├── crates/
│   ├── dj-core/                # Zero-dependency decision brain: directional Camelot, ClubArc, transition router & rules
│   ├── dj-audio/               # Real-time 44.1 kHz DSP & dual-deck club mixing engine:
│   │   └── src/
│   │       ├── analysis.rs     # Wide-range BPM (70–185), zero-drift bar_times, club telemetry & unified K-weighted gain
│   │       ├── stems.rs        # Demucs 4-stem loader, transient-locked BeatGrid & arrangement sections
│   │       ├── dsp.rs          # Phase-compensated 100/400/3k LR4 isolator, <120Hz sub mono-maker, 220Hz mud scoop, dub delay, VCA glue & limiter
│   │       ├── slicer.rs       # Zero-click beat loop slicer & key/tempo-tuned optional auxiliary 909 drum layer
│   │       ├── deck_player.rs  # 4-stem deck with 10 ms clickless HPF crossfades & all-pass vocal bypass
│   │       ├── mixer.rs        # Dual-deck AutoDjEngine wired directly to dj-core's transition router
│   │       └── io.rs           # Symphonia decoder (MP3/WAV/FLAC/OGG/M4A), PolyBLEP club demo synth, cpal live output, WAV export
│   ├── dj-curator/             # International club mood taxonomy & hygiene-filtered rolling yt-dlp curator
│   ├── dj-adapters/            # MIDI / OSC / Stdout control backends
│   └── dj-cli/                 # `dj-orchestrator` live booth CLI, headless 24/7 `radio` broadcaster, Web UI & offline renderer
├── site/                       # Attached Club Radio Website (GitHub Pages + served live at `/` & `/radio`)
├── deploy/                     # Zero-token 24/7 Linux `systemd` service, launcher script & self-hosting guide
├── tools/
│   ├── stem_analyzer.py        # GPU Demucs (`htdemucs`) 4-stem separator, kick+snare beat tracker & Foote novelty cue analyzer
│   └── batch_analyze.py        # One-command GPU batch analyzer for pre-building a 24/7 radio crate
├── rules.md                    # Hot-reloaded club mixing rules
├── docs/architecture.md        # Signal flow & architecture notes
└── .github/workflows/
    ├── ci.yml                  # GitHub Actions CI (fmt, clippy, test)
    └── pages.yml               # GitHub Pages auto-deploy for `site/`
```

## Quickstart

### Live Auto-DJ Mode + 60fps Booth UI (`http://127.0.0.1:7777`)

Requires `yt-dlp` and `ffmpeg` on `PATH` for rolling mood curation:

```powershell
# Launch live speaker mixing + Web UI:
cargo run --release -p dj-cli -- live --mood amsterdam-acid --lookahead 5 --open

# Keyboard shortcuts inside the Web UI:
#   L     Toggle expanded 4-Stem Arrangement Viewer
#   Z     Toggle Zen mode (ambient full-screen reactive visuals)
#   F     Fullscreen
#   M     Mix Now (trigger beat-locked phrase transition on next downbeat)
#   S     Quick Cut (trigger Beat-1 contrast cut)
#   Space Pause / Resume
#   Click DRM / BAS / VOC / MEL on either deck to mute/unmute individual stems live

# Explore moods or pass any custom international club prompt:
cargo run --release -p dj-cli -- moods
cargo run --release -p dj-cli -- live --mood berlin-hypnotic --open
cargo run --release -p dj-cli -- live --mood groove-techno --record sets/groove_live.wav --open
cargo run --release -p dj-cli -- live --mood "detroit 3am electro" --open
```

### Mix a Local Folder of Tracks (Offline or Live)

```powershell
# Live speakers:
cargo run --release -p dj-cli -- live --local-dir C:\path\to\club-crate --mood amsterdam-acid

# High-speed offline WAV render:
cargo run --release -p dj-cli -- render --local-dir C:\path\to\club-crate --mood berlin-hypnotic --out sets/my_mix.wav --duration 300
```

### 24/7 Zero-Token Multi-Loop Radio Mode (`/stream` + Attached Website)

Run a continuous headless underground club radio station with nested multi-mood show blocks, anti-repeat crate cooldowns, an embedded 192 kbps MP3 `/stream`, live SSE telemetry, and optional 24/7 YouTube Live / Twitch RTMP push — **zero LLM tokens, zero GPU required at runtime**:

```powershell
# Instant zero-asset radio test (continuous synthesized PolyBLEP club tracks):
cargo run --release -p dj-cli -- radio --synth-demo --port 7777

# 24/7 local crate radio with multi-loop mood rotation (open http://127.0.0.1:7777):
cargo run --release -p dj-cli -- radio --local-dir C:\path\to\crate --bind 0.0.0.0 --port 7777 --public-readonly

# Custom show-block schedule + optional 24/7 YouTube Live / Twitch RTMP push:
cargo run --release -p dj-cli -- radio --local-dir C:\path\to\crate --schedule "deep-melodic:45,groove-techno:45,amsterdam-acid:60,berlin-hypnotic:60,broken-electro:30" --rtmp-url rtmp://a.rtmp.youtube.com/live2/YOUR_KEY
```

See [deploy/README.md](deploy/README.md) for headless Linux (`--no-default-features`), `systemd` 24/7 hosting, GPU batch stem preparation (`tools/batch_analyze.py`), and connecting your node to the GitHub Pages website.

### Zero-Download Synthesized Club Demo (Band-Limited PolyBLEP Acid-Techno)

```powershell
cargo run --release -p dj-cli -- synth-mix --out sets/club_demo.wav --duration 68
```

### Analyze Any Audio File

```powershell
cargo run -p dj-cli -- analyze path/to/track.mp3
```

## Tests & Checks

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

MIT — see [LICENSE](LICENSE).
