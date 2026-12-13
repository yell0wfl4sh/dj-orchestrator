# Zero-Token 24/7 Radio Self-Hosting Guide

`dj-orchestrator radio` runs **zero LLM calls** and **zero GPU inference** at broadcast time. It mixes pre-analyzed local tracks (or continuous PolyBLEP club synth loops) in pure Rust and streams 192 kbps MP3 over HTTP (`/stream`) plus optional 24/7 RTMP to YouTube Live / Twitch.

Typical runtime footprint on a low-power Linux box:
- **CPU:** ~4–10% of a single modern x86/ARM core (including `ffmpeg` MP3 encoding)
- **RAM:** ~150–400 MB (lazy 2-track stem window), or ~80–140 MB with `--stereo-only`
- **Token cost:** `$0 / month`

---

## 1. Build Headless on Any Linux Server

Headless Linux servers do not need ALSA or a soundcard when built with `--no-default-features`:

```bash
sudo apt-get update && sudo apt-get install -y ffmpeg
cargo build --release -p dj-cli --no-default-features
```

---

## 2. Optional One-Time GPU Stem Preparation

To run full 4-stem separation on a large crate without needing a GPU on your always-on radio server, pre-analyze tracks once on your GPU workstation and sync them over:

```bash
# On your GPU machine
python tools/batch_analyze.py ./my-crate --out-dir audio/stems

# Sync audio crate + pre-separated stems to your radio server
rsync -avz ./my-crate/ user@server:/opt/dj-orchestrator/audio/radio-crate/
rsync -avz ./audio/stems/ user@server:/opt/dj-orchestrator/audio/stems/
```

Organize `./my-crate/` either flat or in mood subfolders (`deep-melodic/`, `groove-techno/`, `amsterdam-acid/`, `berlin-hypnotic/`, `broken-electro/`) so each multi-loop show block pulls matching tracks automatically.

---

## 3. Run 24/7 via `systemd`

```bash
chmod +x deploy/start-radio.sh
sudo cp deploy/dj-radio.service /etc/systemd/system/dj-radio.service
# Edit paths / env vars in /etc/systemd/system/dj-radio.service if needed
sudo systemctl daemon-reload
sudo systemctl enable --now dj-radio
sudo journalctl -u dj-radio -f
```

Endpoints exposed on port `7777`:
- `/` and `/radio` — Embedded club radio player & live telemetry UI
- `/stream` — Continuous 192 kbps MP3 HTTP stream (browser, VLC, mobile players)
- `/api/radio` — JSON station status, active block, listener count
- `/api/events` — 20 Hz Server-Sent Events stream for deck/beat/transition HUD
- `/booth` — Full DJ booth control console (read-only unless `Authorization: Bearer <DJ_RADIO_ADMIN_TOKEN>`)

---

## 4. Attach to the GitHub Pages Website

The `site/` folder deploys automatically to GitHub Pages via `.github/workflows/pages.yml`.

To make the static GitHub Pages website tune into your live radio node automatically:
1. Expose your node over HTTPS (e.g. Cloudflare Tunnel: `cloudflared tunnel --url http://127.0.0.1:7777` or a named Cloudflare Tunnel / Caddy reverse proxy on a custom subdomain).
2. Set `"streamBaseUrl": "https://radio.yourdomain.com"` in `site/config.json` and push to `main`.
3. For private listening (e.g. over Tailscale), leave `streamBaseUrl` empty and paste `http://<your-host>:7777` into the website's **Connect Node** bar (or open `?node=http://<your-host>:7777`).
