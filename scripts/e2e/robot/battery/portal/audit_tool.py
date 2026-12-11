# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Call the ballot stream's sequent-core tool (battery/ballot/README.md).

The request and the answer stay in a private directory: an audit answer
contains the revealed plaintext of a challenged ballot.
"""

import json
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
NAME = "battery_audit_ballot"


def binary():
    candidates = [
        os.environ.get("STEP_BALLOT_AUDIT_BIN"),
        os.environ.get("STEP_E2E_BIN_DIR") and str(Path(os.environ["STEP_E2E_BIN_DIR"]) / NAME),
        str(ROOT / ".cache/battery-target/debug/examples" / NAME),
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return candidate
    raise AssertionError(
        f"The {NAME} tool is missing; set STEP_BALLOT_AUDIT_BIN or install it in STEP_E2E_BIN_DIR"
    )


def run(command, request, directory):
    """Run one command and return its `result`; refusals by the product are results too."""
    directory = Path(directory)
    request_path = directory / f"{command}-request.json"
    answer_path = directory / f"{command}-answer.json"
    request_path.write_text(json.dumps(request))
    answer_path.unlink(missing_ok=True)
    process = subprocess.run(
        [binary(), command, "--in", str(request_path), "--out", str(answer_path)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        timeout=300,
        check=False,
    )
    if process.returncode == 2 or not answer_path.is_file():
        raise AssertionError(
            f"{NAME} {command} could not run (exit {process.returncode}): {process.stderr[-500:]}"
        )
    answer = json.loads(answer_path.read_text())
    if process.returncode != 0 or not answer.get("ok"):
        raise AssertionError(f"{NAME} {command} failed: {str(answer.get('error'))[:500]}")
    return answer["result"]
