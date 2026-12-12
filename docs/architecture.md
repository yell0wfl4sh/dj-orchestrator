# Architecture

`dj-orchestrator` uses a layered Rust workspace separating music intelligence, real-time audio DSP, mood curation, and hardware/software backends.

## Signal & Control Flow

```text
  Mood Profile / Local Folder
        │  (RollingDownloaderHandle keeps next 5 songs buffered & analyzed)
        ▼
  TrackAnalysis (BPM, Downbeat, CamelotKey, Cues, RMS Auto-Gain)
        │
        ▼
  HarmonicEnergySelector (Camelot + BPM + EnergyCurve)
        │
        ▼
  AutoDjEngine (Master Beat Clock + 4-Phase KI/KI & FL Choreography)
   ├── Deck A: Cubic Resampler -> FL BeatLoopSlice -> 4-Band LR4 Isolator -> DJ Filter -> Dub Delay
   ├── Deck B: Cubic Resampler -> FL BeatLoopSlice -> 4-Band LR4 Isolator -> DJ Filter -> Dub Delay
   └── TechnoDrumBed: Phase-locked 909 Kick + Offbeat Hat + 16th Shaker
        │
        ▼
  MasterLimiter (Soft Saturator + Brickwall -0.5 dBFS Limiter)
        │
        ├──> LiveAudioOutput (cpal -> Speakers / Headphones)
        └──> WAV Export (hound -> sets/*.wav)
```

## Crates

- **`dj-core`**: Zero-dependency domain model (`TrackMetadata`, `CamelotKey`, `Deck`, `TransitionPlan`, `HarmonicEnergySelector`, `ControlBackend`).
- **`dj-audio`**: Real-time stereo 44.1 kHz audio engine with `symphonia` decoding, Goertzel chromagram key estimation, autocorrelation BPM + downbeat detection, 4-band Linkwitz-Riley (24 dB/oct) frequency isolators, FL-style zero-click beat loop slicer, 909 drum reinforcement bed, and `cpal` live playback.
- **`dj-curator`**: Mood taxonomy tuned for Hindi/Indian + regional/techno sets and a background `yt-dlp` worker that maintains a rolling 5-song lookahead queue in `./audio/queue/<mood>/` (gitignored).
- **`dj-adapters`**: `StdoutAdapter`, `MidiAdapter` (stub for `midir`), and `OscAdapter` (stub for `rosc`).
- **`dj-cli`**: Live DJ booth terminal HUD, offline renderer, file analyzer, and synthesized audio mix demo.
