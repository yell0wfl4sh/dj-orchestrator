# Architecture

`dj-orchestrator` uses a layered Rust workspace separating deterministic club decision intelligence, real-time 44.1 kHz audio DSP, international mood curation, and control backends.

## Signal & Control Flow

```text
  International Mood Profile / Local Crate
        │  (RollingDownloaderHandle keeps next 5 full-length club tracks analyzed & buffered)
        ▼
  TrackAnalysis (70–185 BPM, bar_times, CamelotKey, sub/mid dB, <120Hz mono, 4x4 score, K-weighted gain)
        │
        ▼
  dj-core Decision Brain
   ├── ClubArc EnergyCurve + Directional Camelot (rigidity-gated) + Vocal-Cooldown Selector
   └── route_transition() -> Binary-bar TransitionArchetype (PhraseBassSwap / LongArchitecturalBlend /
                             BinaryBeat1Slam / SnareLockShortBlend / FilterEchoDissolve / HardCutSlam)
        │
        ▼
  AutoDjEngine (Beat-Locked Master Clock + Single-Owner Sub-Bass Mutex)
   ├── Deck A: Cubic Resampler -> 10ms Clickless Stem HPF -> 100/400/3k LR4 Isolator (+ All-Pass Vocal Bypass) -> DJ Filter -> Dark 3.5kHz Dub Delay
   ├── Deck B: Cubic Resampler -> 10ms Clickless Stem HPF -> 100/400/3k LR4 Isolator (+ All-Pass Vocal Bypass) -> DJ Filter -> Dark 3.5kHz Dub Delay
   └── Master Bus: Dynamic 220Hz Mud Scoop -> Elliptical <120Hz Sub Mono-Maker -> VCA Glue Bus -> Soft-Knee -0.5 dBFS Limiter
        │
        ├──> LiveAudioOutput (cpal ring-buffered -> Speakers / Headphones)
        └──> WAV Export (hound -> sets/*.wav)
```

## Crates

- **`dj-core`**: Zero-dependency decision engine (`TrackMetadata`, directional `CamelotKey`, `EnergyCurve::ClubArc`, `StylePersona`, `DjRules`, `route_transition`, `TransitionArchetype`, `HarmonicEnergySelector`, `ControlBackend`).
- **`dj-audio`**: Real-time stereo 44.1 kHz DSP engine with `symphonia` decoding, wide-range BPM & zero-drift `bar_times` analysis, phase-compensated `100/400/3000 Hz` LR4 isolators, elliptical `<120 Hz` sub-bass mono-maker, dynamic `220 Hz` low-mid mud scoop, dark `3.5 kHz` feedback-damped dub delay, `10 ms` clickless stem HPF crossfades, PolyBLEP club demo synth, and `cpal` live output.
- **`dj-curator`**: International club mood taxonomy (`amsterdam-acid`, `berlin-hypnotic`, `groove-techno`, `deep-melodic`, `broken-electro`) and hygiene-filtered background `yt-dlp` worker (`150–660s`, rejecting full sets/podcasts/8D/making-of clips).
- **`dj-adapters`**: `StdoutAdapter`, `MidiAdapter`, and `OscAdapter` control backends.
- **`dj-cli`**: Live DJ booth terminal HUD, 60fps reactive Web UI with 4-stem timeline viewer, offline WAV renderer, audio analyzer, and band-limited synth demo.
