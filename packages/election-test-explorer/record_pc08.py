# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Record only the passing PC-08 ballot-body capture, not the Robot artifact tree."""

import argparse
import json
import re
import struct
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

CASE = "PC-08 At most two, confirm unfilled, confirmation on, audit in help, alphabetical: only the unfilled positions dialog"
KEYWORD = "the unmarked council ballot is captured for the explorer"
SOURCE = ("portal", "cast-dialogs.robot")
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
PNG_PATH = Path("browser/explorer-pc08/ballot-screen.png")
MAX_PNG = 2 * 1024 * 1024


def passed(node):
    status = node.find("status")
    return status is not None and status.get("status") == "PASS"


def approved_case(report):
    matches = [
        case for suite in report.iter("suite")
        if Path(suite.get("source", "")).parts[-2:] == SOURCE
        for case in suite.findall("test") if case.get("name") == CASE
    ]
    if len(matches) > 1:
        raise ValueError("Duplicate PC-08 result")
    if not matches or not passed(matches[0]):
        return False
    for keyword in matches[0].findall("kw"):
        # Older Robot output omits source_name, and the display name may have a BDD prefix.
        name = keyword.get("source_name", keyword.get("name", "")).lower().removeprefix("and ")
        if keyword.get("owner") == "PortalVoter" and name == KEYWORD and passed(keyword):
            return True
    return False


def read_png(path):
    if path.resolve() != path or not path.is_file():
        raise ValueError("Missing or invalid PC-08 ballot capture")
    info = path.stat()
    if info.st_nlink != 1 or info.st_size > MAX_PNG:
        raise ValueError("Missing or invalid PC-08 ballot capture")
    data = path.read_bytes()
    if not data.startswith(PNG_MAGIC) or len(data) > MAX_PNG:
        raise ValueError("Expected a Chromium PNG")
    offset = len(PNG_MAGIC)
    seen_data = False
    while offset + 12 <= len(data):
        size, kind = struct.unpack_from(">I4s", data, offset)
        end = offset + size + 12
        if end > len(data) or zlib.crc32(data[offset + 4 : end - 4]) != struct.unpack_from(">I", data, end - 4)[0]:
            break
        if offset == len(PNG_MAGIC) and kind == b"IHDR" and size == 13:
            width, height = struct.unpack_from(">II", data, offset + 8)
            # The fixed browser viewport is 1280x900. Expect the narrower product locator,
            # not a full-screen screenshot. The guarded capture is the privacy boundary.
            if not (120 <= width <= 1280 and 180 <= height < 900):
                break
        elif offset != len(PNG_MAGIC) and kind == b"IDAT" and size:
            seen_data = True
        elif kind == b"IEND" and size == 0 and seen_data and end == len(data):
            return data
        else:
            # Refuse metadata, appended content and animated images.
            break
        offset = end
    raise ValueError("Invalid or unsupported PC-08 ballot capture")


def record(root, out, sha):
    if re.fullmatch(r"[0-9a-f]{40}", sha, flags=re.I) is None:
        raise ValueError("Expected an exact build SHA")
    root = root.resolve()
    result = root / "output.xml"
    if not result.exists():
        return False
    if result.is_symlink() or not result.is_file() or result.stat().st_size > 32 * 1024 * 1024:
        raise ValueError("Invalid Robot output")
    if not approved_case(ET.parse(result).getroot()):
        return False
    png = read_png(root / PNG_PATH)
    manifest = {
        "schemaVersion": 1,
        "caseId": "pc08-voting-portal-ballot",
        "title": "PC-08: City council ballot and confirmation",
        "status": "passed",
        "buildSha": sha,
        "steps": [
            {"title": "Verify the published two-selection ballot", "status": "passed"},
            {"title": "Open the ballot in the Voting Portal and check the unmarked candidate list", "status": "passed"},
            {"title": "Check the unfilled positions dialog and tally the cast ballot once", "status": "passed"},
        ],
        "artifacts": [{"label": "Actual browser capture", "path": PNG_PATH.name, "kind": "png"}],
    }
    out.mkdir()
    (out / PNG_PATH.name).write_bytes(png)
    (out / "run.json").write_text(json.dumps(manifest), encoding="utf-8")
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("robot_browser_output", type=Path)
    parser.add_argument("new_case_dir", type=Path)
    parser.add_argument("build_sha")
    args = parser.parse_args()
    recorded = record(args.robot_browser_output, args.new_case_dir, args.build_sha)
    print("Recorded PC-08 ballot capture" if recorded else "No passed PC-08 ballot capture")
