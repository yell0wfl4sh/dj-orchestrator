# Architecture

`dj-orchestrator` is structured around a **ports-and-adapters (hexagonal)** design so that DJ intelligence and deck control evolve independently.

## Data Flow

```text
  Crate / Library (TrackMetadata, CamelotKey, BPM, CuePoints)
                        │
                        ▼
        ┌───────────────────────────────┐
        │   TrackSelector / AI Planner  │  <-- EnergyCurve & Set Context
        └───────────────┬───────────────┘
                        │ ScoredCandidate
                        ▼
        ┌───────────────────────────────┐
        │        DjOrchestrator         │  <-- Deck A/B/C/D State Machine
        └───────────────┬───────────────┘
                        │ ControlCommand
                        ▼
        ┌───────────────────────────────┐
        │        ControlBackend         │
        ├───────────┬───────────┬───────┤
        │  Stdout   │   MIDI    │  OSC  │  (+ Audio Engine / DAW Bridge)
        └───────────┴───────────┴───────┘
```

## Core Crates

### `dj-core`
Pure Rust with zero external dependencies. Safe to compile anywhere (CLI, embedded controller, WASM, or desktop app).

- **`TrackSelector` trait (`planner.rs`)**: Implement this to plug in heuristic rules, vector-embedding similarity, or an LLM-driven AI DJ co-pilot.
- **`ControlBackend` trait (`control.rs`)**: Receives normalized `ControlCommand` events (`LoadTrack`, `Seek`, `SetTempo`, `SetEq`, `SetFader`, `SetCrossfader`, `TriggerTransition`, `Play`, `Pause`).
- **`DjOrchestrator` (`orchestrator.rs`)**: Tracks active/standby decks, played history, energy progression, and emits auditable `OrchestratorEvent` logs alongside backend commands.

### `dj-adapters`
Concrete implementations of `ControlBackend`:

| Adapter | Status | Planned Crate(s) | Use Case |
| --- | --- | --- | --- |
| `StdoutAdapter` | Implemented | `std` | Dry-run set simulation & debugging |
| `MidiAdapter` | Stub | `midir` | Hardware controllers, Mixxx, Traktor, Rekordbox |
| `OscAdapter` | Stub | `rosc` | Ableton Live, TouchOSC, Resolume / DMX lighting |
| Audio Engine | Planned | `cpal`, `symphonia` | Standalone headless audio mixing & DSP |

### `dj-cli`
Thin binary wrapper for running simulations, testing crates/playlists, and launching live orchestration sessions.
