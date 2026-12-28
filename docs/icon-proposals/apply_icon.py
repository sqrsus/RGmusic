#!/usr/bin/env python3
"""Apply a chosen icon proposal to RGmusic's three icon slots (with backup).

Usage (run from anywhere):
    python3 docs/icon-proposals/apply_icon.py --scheme spectrum

Requires --scheme in {spectrum, pulse-play, vinyl-note}. Existing files are
backed up to docs/icon-proposals/backup-original/ before overwriting.
"""
import argparse
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HERE = ROOT / "docs" / "icon-proposals"

TARGETS = {
    "icon.ico": ROOT / "crates/rgmusic-app/assets/icon.ico",
    "brand-logo.png": ROOT / "crates/rgmusic-app/assets/brand-logo.png",
    "tray_icon.png": ROOT / "crates/rgmusic-platform/assets/tray_icon.png",
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--scheme", required=True, choices=["spectrum", "pulse-play", "vinyl-note"])
    ap.add_argument("--no-backup", action="store_true")
    args = ap.parse_args()

    src_dir = HERE / args.scheme
    for name in TARGETS:
        if not (src_dir / name).is_file():
            raise SystemExit(f"missing source: {src_dir / name}")

    if not args.no_backup:
        bdir = HERE / "backup-original"
        bdir.mkdir(parents=True, exist_ok=True)
        for name, dst in TARGETS.items():
            bdst = bdir / name
            if not bdst.exists():
                shutil.copy2(dst, bdst)
                print(f"backed up {dst} -> {bdst}")

    for name, dst in TARGETS.items():
        shutil.copy2(src_dir / name, dst)
        print(f"replaced {dst} ({args.scheme})")


if __name__ == "__main__":
    main()
