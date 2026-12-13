<div align="center">

# `DJ-ORCHESTRATOR`

**Autonomous 4-Stem Underground Club DJ & Zero-Token 24/7 Radio Engine in Rust**

[![Live Radio](https://img.shields.io/badge/LISTEN_LIVE-Venom_Visualizer-b8ff2c?style=for-the-badge&labelColor=07080b)](https://yell0wfl4sh.github.io/dj-orchestrator/)
[![CI](https://img.shields.io/github/actions/workflow/status/yell0wfl4sh/dj-orchestrator/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=07080b)](https://github.com/yell0wfl4sh/dj-orchestrator/actions/workflows/ci.yml)
[![Zero Tokens](https://img.shields.io/badge/RUNTIME-0_LLM_TOKENS-00f0ff?style=for-the-badge&labelColor=07080b)](deploy/README.md)
[![License: MIT](https://img.shields.io/badge/LICENSE-MIT-ff2e97?style=for-the-badge&labelColor=07080b)](LICENSE)

<br />

### [▶ OPEN LIVE RADIO & SYMBIOTE VISUALIZER](https://yell0wfl4sh.github.io/dj-orchestrator/)

<sub>Click anywhere on the living multicolor symbiote to awaken audio — zero API keys, zero GPU needed to broadcast 24/7.</sub>

</div>

---

## Architecture at a Glance

```mermaid
flowchart LR
    A["Local Crate & Mood Curator"] --> B["Demucs 4-Stem + MIR Grid"]
    B --> C["dj-core Router (ClubArc · Camelot · 6 Archetypes)"]
    C --> D["dj-audio 44.1 kHz Engine (LR4 · Sub Mutex · Mono Sub)"]
    D --> E["Live Speakers + Booth UI"]
    D --> F["24/7 Radio /stream + RTMP"]
    F --> G["WebGL Venom Visualizer"]
```

---

## 5 International Moods

| Mood | Tempo | Sound |
| :--- | :---: | :--- |
| **`amsterdam-acid`** *(default)* | `136–148` | Warehouse acid, 90s trance euphoria & peak-time 303 |
| **`berlin-hypnotic`** | `126–136` | Deep hypnotic warehouse techno & 32-bar architectural blends |
| **`groove-techno`** | `136–144` | Percussive hardgroove & locked rolling techno |
| **`deep-melodic`** | `118–130` | Warm melodic house & late-night progressive narratives |
| **`broken-electro`** | `124–138` | Analog electro, breakbeat techno & UK bass |

## 6 Deterministic Transition Archetypes

| Archetype | Bars | Trigger |
| :--- | :---: | :--- |
| **Phrase Bass Swap** | `16` | Tight tempo & harmonic club pairs — instantaneous Beat-1 sub handoff |
| **Architectural Blend** | `32` | Hypnotic / minimal low-vocal pairs — extended equal-power sculpt |
| **Beat-1 Drop Slam** | `8–16` | High-energy lifts or heavy sub-rumble transitions |
| **Snare-Lock Blend** | `8–16` | Broken-beat & electro tracks — `<220 Hz` carve into Beat-1 lock |
| **Filter Echo Dissolve** | `8–16` | Wide BPM jumps or harmonic clashes — dark `3.5 kHz`-damped dub echo |
| **Hard Cut Slam** | `4–8` | Dual-vocal guard or instant Beat-1 contrast cut |

---

## Quickstart

```bash
# Live speaker booth + 60fps Web UI (http://127.0.0.1:7777)
cargo run --release -p dj-cli -- live --mood amsterdam-acid --open

# 24/7 zero-token headless radio + /stream + Venom visualizer
cargo run --release -p dj-cli -- radio --local-dir ./crate --bind 0.0.0.0 --port 7777 --public-readonly

# High-speed offline club mix render
cargo run --release -p dj-cli -- render --local-dir ./crate --mood berlin-hypnotic --out sets/mix.wav
```

---

## Docs & References

- **[docs/reference.txt](docs/reference.txt)** — Complete DSP specs, workspace map, CLI flags, keyboard shortcuts & test commands
- **[docs/architecture.md](docs/architecture.md)** — Deep signal-flow & crate architecture
- **[rules.md](rules.md)** — Live hot-reloaded mixing rules (`~2s` reload while streaming)
- **[deploy/README.md](deploy/README.md)** — Zero-cost 24/7 Linux `systemd` hosting, batch GPU stem prep & YouTube/Twitch RTMP push
