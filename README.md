# dj-orchestrator

A modular **Music / AI DJ orchestrator** written in Rust.

`dj-orchestrator` separates DJ set intelligence (track selection, Camelot harmonic matching, energy curves, deck state, and transition planning) from hardware/software I/O (MIDI, OSC, audio engines, or DJ apps like Mixxx, Rekordbox, Traktor, and Ableton Live).

## Workspace Layout

```text
dj-orchestrator/
├── Cargo.toml                 # Cargo workspace root
├── crates/
│   ├── dj-core/               # Pure Rust domain model & orchestration engine (zero deps)
│   │   └── src/
│   │       ├── track.rs       # TrackMetadata, CuePoint, CamelotKey, BPM scoring
│   │       ├── deck.rs        # Deck, DeckId, DeckState, EqState
│   │       ├── transition.rs  # TransitionStyle, TransitionPlan & validation
│   │       ├── planner.rs     # EnergyCurve, TrackSelector trait, HarmonicEnergySelector
│   │       ├── control.rs     # ControlCommand, ControlBackend trait, MockControlBackend
│   │       └── orchestrator.rs# DjOrchestrator state machine & lifecycle
│   ├── dj-adapters/           # Hardware & protocol backends (Stdout, MIDI/OSC stubs)
│   └── dj-cli/                # CLI binary (`dj-orchestrator`) & dry-run simulator
├── docs/
│   └── architecture.md        # Architecture, extension points & planned crates
└── .github/workflows/ci.yml   # Rust fmt, clippy & test CI workflow
```

## Quickstart

### 1. Install Rust (if not installed)

```powershell
winget install Rustlang.Rustup
```

### 2. Run Tests & Demo Set

```powershell
cargo test --workspace
cargo run -p dj-cli -- demo
```

## Publish as a Public GitHub Repository

### Option A: Using GitHub CLI (`gh`)

```powershell
winget install GitHub.cli
gh auth login
gh repo create dj-orchestrator --public --source=. --remote=origin --push
```

### Option B: Manual Remote

1. Create a new **public** repository named `dj-orchestrator` on GitHub (without initializing a README or `.gitignore`).
2. Add the remote and push:

```powershell
git remote add origin https://github.com/<your-username>/dj-orchestrator.git
git push -u origin main
```

## Roadmap

- [ ] Real-time beat-clock & phrase scheduler (`tokio` / high-precision timer)
- [ ] MIDI controller & DJ software bridge (`midir`)
- [ ] OSC transport for Mixxx / Ableton / lighting sync (`rosc`)
- [ ] Audio metadata & beatgrid ingestion (Rekordbox XML, Mixxx SQLite, `symphonia` / `lofty`)
- [ ] AI / LLM set-planner implementation of `TrackSelector` (crowd vibe, genre arc, vocal clash avoidance)
- [ ] Stem separation & transition automation curves

## License

MIT — see [LICENSE](LICENSE).
