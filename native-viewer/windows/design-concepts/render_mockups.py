#!/usr/bin/env python3
"""Render TailRemote Studio static HTML/SVG design concepts to exact 1280x800 PNGs.

Uses already-installed system Chrome or Microsoft Edge headless (zero third-party Python packages).
Verifies exact 1280x800 PNG header dimensions and non-trivial file size for every output.
"""

from pathlib import Path
import shutil
import struct
import subprocess
import sys

CONCEPTS_DIR = Path(__file__).resolve().parent
HTML_DIR = CONCEPTS_DIR / "html"
RENDERS_DIR = CONCEPTS_DIR / "renders"

PAGES = [
    "direction-a-home",
    "direction-a-session",
    "direction-a-preflight",
    "direction-a-invite",
    "direction-a-settings",
    "direction-b-home",
    "direction-b-session",
    "direction-c-home",
    "direction-c-session",
]


def find_browser() -> str:
    candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ]
    for c in candidates:
        if Path(c).is_file():
            return c
    for name in ("chrome", "msedge", "chromium"):
        found = shutil.which(name)
        if found:
            return found
    raise RuntimeError("No pre-installed Chrome or Edge binary found.")


def read_png_size(png_path: Path) -> tuple[int, int]:
    data = png_path.read_bytes()
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"Not a valid PNG: {png_path}")
    w, h = struct.unpack(">II", data[16:24])
    return w, h


def main() -> int:
    browser = find_browser()
    RENDERS_DIR.mkdir(parents=True, exist_ok=True)
    print(f"Using pre-installed browser: {browser}")

    for slug in PAGES:
        html_path = HTML_DIR / f"{slug}.html"
        png_path = RENDERS_DIR / f"{slug}.png"
        if not html_path.is_file():
            raise FileNotFoundError(f"Missing HTML concept: {html_path}")

        url = html_path.as_uri()
        cmd = [
            browser,
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--force-device-scale-factor=1",
            "--window-size=1280,800",
            f"--screenshot={png_path}",
            url,
        ]
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
        if res.returncode != 0 or not png_path.is_file():
            raise RuntimeError(f"Failed rendering {slug}: rc={res.returncode} stderr={res.stderr}")

        w, h = read_png_size(png_path)
        size = png_path.stat().st_size
        if (w, h) != (1280, 800) or size < 4096:
            raise RuntimeError(f"Unexpected output for {slug}: {w}x{h}, {size} bytes")
        print(f"  OK {png_path.name:30s} {w}x{h}  ({size:,} bytes)")

    return 0


if __name__ == "__main__":
    sys.exit(main())
