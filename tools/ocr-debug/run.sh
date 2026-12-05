#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
# Creates a local venv (once) and starts the OCR debug server.
# Works on macOS (Apple Silicon) and Linux. Extra args go to app.py,
# e.g. ./run.sh --host-ip 192.168.1.23
set -euo pipefail
cd "$(dirname "$0")"
PY="${PYTHON:-python3}"
if [ ! -x .venv/bin/python ]; then
  "$PY" -m venv .venv
  .venv/bin/python -m pip install --upgrade pip >/dev/null
fi
if [ ! -f .venv/.req-stamp ] || [ requirements.txt -nt .venv/.req-stamp ]; then
  .venv/bin/python -m pip install -r requirements.txt
  # rapidocr pulls in opencv-python (GUI build, needs libGL on Linux); keep only headless.
  if .venv/bin/python -m pip show opencv-python >/dev/null 2>&1; then
    .venv/bin/python -m pip uninstall -y opencv-python opencv-python-headless
    .venv/bin/python -m pip install --no-deps opencv-python-headless
  fi
  touch .venv/.req-stamp
fi
exec .venv/bin/python app.py "$@"
