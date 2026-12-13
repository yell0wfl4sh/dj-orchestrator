#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${DJ_RADIO_BIN:-$REPO_DIR/target/release/dj-orchestrator}"
CRATE_DIR="${RADIO_CRATE_DIR:-$REPO_DIR/audio/radio-crate}"
BIND_ADDR="${RADIO_BIND:-0.0.0.0}"
PORT="${RADIO_PORT:-7777}"
BITRATE="${RADIO_BITRATE:-192}"
STATION="${RADIO_STATION:-DJ-ORCHESTRATOR // 24/7 CLUB RADIO}"
SCHEDULE="${RADIO_SCHEDULE:-deep-melodic:45,groove-techno:45,amsterdam-acid:60,berlin-hypnotic:60,broken-electro:30}"

cd "$REPO_DIR"

ARGS=(
  radio
  --bind "$BIND_ADDR"
  --port "$PORT"
  --bitrate "$BITRATE"
  --station "$STATION"
  --schedule "$SCHEDULE"
  --public-readonly
)

if [[ -d "$CRATE_DIR" ]] && [[ -n "$(find "$CRATE_DIR" -maxdepth 2 -type f \( -iname '*.mp3' -o -iname '*.wav' -o -iname '*.flac' -o -iname '*.ogg' -o -iname '*.m4a' -o -iname '*.aac' \) -print -quit)" ]]; then
  ARGS+=(--local-dir "$CRATE_DIR")
else
  echo "[start-radio] Crate '$CRATE_DIR' is empty or missing; starting in --synth-demo mode."
  ARGS+=(--synth-demo)
fi

if [[ "${RADIO_STEREO_ONLY:-0}" == "1" ]]; then
  ARGS+=(--stereo-only)
fi

if [[ -n "${DJ_RADIO_RTMP_URL:-}" ]]; then
  ARGS+=(--rtmp-url "$DJ_RADIO_RTMP_URL")
fi

if [[ -n "${RADIO_VISUAL:-}" ]]; then
  ARGS+=(--visual "$RADIO_VISUAL")
fi

exec "$BIN" "${ARGS[@]}"
