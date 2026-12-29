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
    ("direction-a-home", 1280, 800),
    ("direction-a-session", 1280, 800),
    ("direction-a-preflight", 1280, 800),
    ("direction-a-invite", 1280, 800),
    ("direction-a-settings", 1280, 800),
    ("direction-b-home", 1280, 800),
    ("direction-b-session", 1280, 800),
    ("direction-c-home", 1280, 800),
    ("direction-c-session", 1280, 800),
    ("direction-b-ext-session-cameras", 1280, 800),
    ("direction-b-ext-fullscreen-pip", 1280, 800),
    ("direction-b-ext-fullscreen-clean", 1280, 800),
    ("direction-b-ext-compact-1024x768", 1024, 768),
    ("direction-b-ext-share-picker", 1280, 800),
    ("direction-b-ext-preflight", 1280, 800),
    ("direction-b-ext-settings-audio", 1280, 800),
    ("direction-b-ext-settings-video", 1280, 800),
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

    only_prefix = sys.argv[1] if len(sys.argv) > 1 else ""
    for slug, exp_w, exp_h in PAGES:
        if only_prefix and not slug.startswith(only_prefix):
            continue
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
            f"--window-size={exp_w},{exp_h}",
            f"--screenshot={png_path}",
            url,
        ]
        res = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
        if res.returncode != 0 or not png_path.is_file():
            raise RuntimeError(f"Failed rendering {slug}: rc={res.returncode} stderr={res.stderr}")

        w, h = read_png_size(png_path)
        size = png_path.stat().st_size
        if (w, h) != (exp_w, exp_h) or size < 4096:
            raise RuntimeError(f"Unexpected output for {slug}: {w}x{h} (expected {exp_w}x{exp_h}), {size} bytes")
        print(f"  OK {png_path.name:38s} {w}x{h}  ({size:,} bytes)")

    return 0


if __name__ == "__main__":
    sys.exit(main())
