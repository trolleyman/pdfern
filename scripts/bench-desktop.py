#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["jeepney"]
# ///
"""Runs `pdfrond --bench` on the graphics card in a private, invisible GNOME session, and prints how long the frames took.

    scripts/bench-desktop.py <pdfrond> <file.pdf>
"""
import subprocess, sys
from desktop import Desktop, isolate


def main():
    desktop = Desktop("1500x1000")
    try:
        return subprocess.run([*sys.argv[1:], "--bench"], env=desktop.env, stderr=desktop.log, timeout=60).returncode
    finally:
        desktop.close()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    isolate()
    sys.exit(main())
