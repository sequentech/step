# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""watch_camera_debug: one plain line per run, old and new page formats (synthetic values only)."""
import json
import os
import time

import watch_camera_debug as w

NEW = {
    "page": "camera-debug", "received_at": "2026-12-05T15:22:10", "kind": "check", "facing": "back", "device_kind": "iPad",
    "settings": {"width": 1280, "height": 720, "facingMode": "environment"}, "label": "Back Camera",
    "userAgent": "Mozilla/5.0 (iPad)", "verdict": "Good", "verdict_code": "good",
    "checks": [{"id": "camera", "verdict": "good", "short": "back camera ok"},
               {"id": "resolution", "verdict": "good", "short": "1280×720"},
               {"id": "focus", "verdict": "good", "short": "focus ok"},
               {"id": "reframing", "verdict": "good", "short": "steady"}],
}
OLD = {
    "page": "camera-debug", "received_at": "2026-12-05T15:07:18", "preset_id": "hires-43",
    "requested_constraints": {"video": {"facingMode": "user"}}, "platform_detection": {"isIPad": True},
    "settings": {}, "video": {"w": 0, "h": 0},
    "zoom_stats": {"samples": 67, "reframing_events": 3, "max_scale_deviation": 0.1381},
    "summary": {"hires-43": {"w": 2052, "h": 2736}},
}


def test_new_format_line():
    line = w.summarize(NEW)
    assert line == "15:22 iPad back camera: Good: 1280x720, focus ok, steady"
    assert "Back Camera" not in line and "Mozilla" not in line


def test_old_format_line():
    line = w.summarize(OLD)
    assert line.startswith("15:07 iPad front camera: Won't work: 2052x2736, reframing x3")
    assert "Center Stage" in line


def test_watch_only_prints_new_files(tmp_path, capsys):
    old = tmp_path / "a.json"
    old.write_text(json.dumps(OLD))
    os.utime(old, (time.time() - 60, time.time() - 60))
    seen = set()
    w.scan(tmp_path, seen, since=time.time() - 5)
    assert capsys.readouterr().out == ""
    (tmp_path / "b.json").write_text(json.dumps(NEW))
    w.scan(tmp_path, seen, since=time.time() - 5)
    w.scan(tmp_path, seen, since=time.time() - 5)
    assert capsys.readouterr().out.count("\n") == 1


def test_back_hand_movement_is_steady():
    d = {**OLD, "requested_constraints": {"video": {"facingMode": {"ideal": "environment"}}}}
    assert w.summarize(d).startswith("15:07 iPad back camera: Good: 2052x2736, steady (hand movement only)")
