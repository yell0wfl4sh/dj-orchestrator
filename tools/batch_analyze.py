#!/usr/bin/env python3
"""
Batch 4-stem separator & analyzer for preparing a 24/7 dj-orchestrator radio crate.

Run once on a GPU machine (e.g., local NVIDIA GPU) to populate `audio/stems/<hash>/`
with 4 separated stems and v5 `analysis.json`, then sync the crate and `audio/stems/`
to any always-on CPU-only server for zero-token 24/7 radio playback.
"""

import argparse
import sys
import time
from pathlib import Path

from stem_analyzer import process_track

AUDIO_EXTS = {".mp3", ".wav", ".flac", ".ogg", ".m4a", ".aac"}


def collect_audio_files(root: Path) -> list[Path]:
    files = [
        p
        for p in root.rglob("*")
        if p.is_file() and p.suffix.lower() in AUDIO_EXTS
    ]
    files.sort()
    return files


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Batch-analyze a local electronic crate for 24/7 dj-orchestrator radio"
    )
    parser.add_argument("crate_dir", type=Path, help="Folder of audio files (flat or mood subfolders)")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path("audio") / "stems",
        help="Destination directory for cached stems & analysis.json (default: audio/stems)",
    )
    parser.add_argument("--force", action="store_true", help="Re-run Demucs even if v5 cache exists")
    parser.add_argument(
        "--reanalyze",
        action="store_true",
        help="Reuse cached stem WAVs and only recompute beatgrid/cues/telemetry",
    )
    args = parser.parse_args()

    if not args.crate_dir.exists():
        print(f"ERROR: crate directory not found: {args.crate_dir}", file=sys.stderr)
        sys.exit(1)

    files = collect_audio_files(args.crate_dir)
    if not files:
        print(f"No supported audio files found under {args.crate_dir}", file=sys.stderr)
        sys.exit(1)

    print(f"Batch-analyzing {len(files)} tracks into {args.out_dir} ...")
    t0 = time.monotonic()
    ok = 0
    failed = 0
    for idx, path in enumerate(files, start=1):
        t_track = time.monotonic()
        try:
            stem_dir = process_track(
                path, args.out_dir, force=args.force, reanalyze_only=args.reanalyze
            )
            dt = time.monotonic() - t_track
            print(f"[{idx}/{len(files)}] OK ({dt:.1f}s) {path.name} -> {stem_dir.name}")
            ok += 1
        except Exception as exc:
            print(f"[{idx}/{len(files)}] FAILED {path.name}: {exc}", file=sys.stderr)
            failed += 1

    total = time.monotonic() - t0
    print(f"Done in {total:.1f}s ({ok} succeeded, {failed} failed).")
    if failed > 0 and ok == 0:
        sys.exit(1)


if __name__ == "__main__":
    main()
