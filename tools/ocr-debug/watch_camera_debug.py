#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Watch data/camera-debug/ and print one plain line per new /camera-debug run.

    python3 watch_camera_debug.py            # forever, only runs saved after start
    python3 watch_camera_debug.py --once     # summarise the existing files and exit

Example line:
    15:22 iPad back camera: Good: 1280x720, focus ok, light ok, steady, 30 fps

Read-only. Prints settings and verdicts only: never images, names, document
numbers, MRZ text, camera labels or user agents.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import sys
import time
from pathlib import Path

DEFAULT_DIR = Path(__file__).resolve().parent / "data" / "camera-debug"


def _device(d: dict) -> str:
    if d.get("device_kind"):
        return str(d["device_kind"])
    pd = d.get("platform_detection") or {}
    ua = str(pd.get("userAgent") or d.get("userAgent") or d.get("user_agent_header") or "")
    if pd.get("isIPad") or d.get("isIPad"):
        return "iPad"
    for key, name in (("iPhone", "iPhone"), ("Android", "Android"), ("Macintosh", "Mac"), ("Windows", "Windows")):
        if key in ua:
            return name
    return "device"


def _facing(d: dict) -> str:
    if d.get("facing") in ("back", "front"):
        return d["facing"]
    fm = ((d.get("requested_constraints") or {}).get("video") or {}).get("facingMode")
    if isinstance(fm, dict):
        fm = fm.get("exact") or fm.get("ideal")
    fm = fm or (d.get("settings") or {}).get("facingMode")
    return {"user": "front", "environment": "back"}.get(fm, "unknown")


def _resolution(d: dict) -> str | None:
    s = d.get("settings") or {}
    if s.get("width") and s.get("height"):
        return f"{s['width']}x{s['height']}"
    m = d.get("measurements") or {}
    if m.get("width") and m.get("height"):
        return f"{m['width']}x{m['height']}"
    v = d.get("video") or {}
    if v.get("w") and v.get("h"):
        return f"{v['w']}x{v['h']}"
    row = (d.get("summary") or {}).get(d.get("preset_id") or "") or {}
    if row.get("w") and row.get("h"):
        return f"{row['w']}x{row['h']}"
    return None


def _time(d: dict, fallback: float) -> str:
    for key in ("received_at", "captured_at"):
        try:
            t = dt.datetime.fromisoformat(str(d[key]).replace("Z", "+00:00"))
            if t.tzinfo:
                t = t.astimezone()
            return t.strftime("%H:%M")
        except (KeyError, ValueError):
            continue
    return dt.datetime.fromtimestamp(fallback).strftime("%H:%M")


def _legacy(d: dict, facing: str) -> tuple[str, list[str]]:
    """Files without a verdict (old page, snapshots): judge reframing like the page does."""
    z = d.get("zoom_stats") or {}
    err = d.get("error")
    if err and not (d.get("settings") or {}).get("width"):
        return "Won't work", [f"camera failed ({str(err).split(':', 1)[0]})"]
    ev, md, n = z.get("reframing_events"), z.get("max_scale_deviation"), z.get("samples") or 0
    if ev is None or md is None or n <= 3:
        return "no verdict", ["reframing not measured"]
    if ev == 0 and md < 0.03:
        return "Good", ["Center Stage off" if facing == "front" else "steady"]
    if facing == "back":   # content moving on the back camera = the passport in the hand, not the camera
        return "Good", ["steady (hand movement only)"]
    apple = _device(d) in ("iPad", "iPhone", "Mac")
    tag = f"reframing x{ev} (max {md * 100:.1f}%)" + (", Center Stage on?" if apple else ", head movement or auto-framing")
    if apple and not (ev <= 1 and md < 0.08):
        return "Won't work", [tag]
    return "Might struggle", [tag]


def summarize(d: dict, mtime: float = 0.0) -> str:
    facing = _facing(d)
    res = _resolution(d)
    if d.get("verdict") and isinstance(d.get("checks"), list):
        verdict = str(d["verdict"])
        tags = [str(c.get("short")) for c in d["checks"]
                if isinstance(c, dict) and c.get("short") and c.get("id") != "resolution"
                and not (c.get("id") == "camera" and c.get("verdict") == "good")]
        extra = ""
    else:
        verdict, tags = _legacy(d, facing)
        kind = d.get("kind") or "old page"
        extra = f" [{kind}, preset {d.get('preset_id') or '?'}]"
    parts = ([res] if res else []) + tags
    side = f"{facing} camera" if facing != "unknown" else "camera (side unknown)"
    return f"{_time(d, mtime)} {_device(d)} {side}: {verdict}: {', '.join(parts) or 'no data'}{extra}"


def _emit(line: str) -> None:
    print(line, flush=True)


def scan(folder: Path, seen: set[str], since: float | None) -> None:
    if not folder.is_dir():
        return
    for p in sorted(folder.glob("*.json")):
        if p.name in seen:
            continue
        try:
            mtime = p.stat().st_mtime
        except FileNotFoundError:
            continue
        if since is not None and mtime < since:
            seen.add(p.name)
            continue
        try:
            d = json.loads(p.read_text())
        except (json.JSONDecodeError, UnicodeDecodeError):
            if time.time() - mtime < 10:   # probably still being written: retry next poll
                continue
            seen.add(p.name)
            _emit(f"{dt.datetime.fromtimestamp(mtime):%H:%M} camera run {p.stem}: unreadable file")
            continue
        except OSError:
            continue
        seen.add(p.name)
        try:
            line = summarize(d, mtime) if isinstance(d, dict) else f"{p.stem}: not a camera run"
        except Exception as e:  # never die on one odd file
            line = f"{dt.datetime.fromtimestamp(mtime):%H:%M} camera run {p.stem}: could not summarise ({type(e).__name__})"
        _emit(line)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--dir", type=Path, default=DEFAULT_DIR, help="folder to watch (default: data/camera-debug)")
    ap.add_argument("--once", action="store_true", help="summarise the files already there and exit")
    ap.add_argument("--interval", type=float, default=2.5, help="seconds between polls (default 2.5)")
    a = ap.parse_args(argv)
    seen: set[str] = set()
    if a.once:
        scan(a.dir, seen, None)
        return 0
    start = time.time()
    try:
        while True:
            scan(a.dir, seen, start)
            time.sleep(a.interval)
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
