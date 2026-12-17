#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
# Creates a local venv (once) and starts the OCR debug server.
# Works on macOS (Apple Silicon) and Linux. Extra args go to app.py,
# e.g. ./run.sh --host-ip 192.168.1.23
#   ./run.sh backtest   re-run every stored capture, anonymised summary in data/backtest/
#   ./run.sh test       run the tool and viz-ocr tests
#   ./run.sh rust-up    build + run the Rust viz-ocr service on 127.0.0.1:5080 (rust-down stops it)
# Python 3.10-3.12 recommended (PYTHON=/path/to/python3.12 ./run.sh to choose).
set -euo pipefail
cd "$(dirname "$0")"

# ./run.sh rust-up   : build packages/viz-ocr-service (native arch: arm64 on the Mac) and run it
#                      on 127.0.0.1:5080 (read-only root, tmpfs /tmp, no capabilities). Port
#                      publishing needs the default bridge network, so no --network none, but
#                      the port is bound to localhost only.
# ./run.sh rust-down : stop and remove it.
RUST_IMAGE=${RUST_IMAGE:-viz-ocr:ocr-debug}
RUST_NAME=${RUST_NAME:-viz-ocr-debug}
case "${1:-}" in
  rust-up)
    command -v docker >/dev/null || { echo "ERROR: docker not found (Docker Desktop / colima)" >&2; exit 1; }
    case "$(uname -m)" in arm64|aarch64) plat=linux/arm64 ;; *) plat=linux/amd64 ;; esac
    docker build --platform "$plat" -t "$RUST_IMAGE" ../../packages/viz-ocr-service
    docker rm -f "$RUST_NAME" >/dev/null 2>&1 || true
    docker run -d --name "$RUST_NAME" --platform "$plat" -p 127.0.0.1:5080:5080 \
      --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges \
      "$RUST_IMAGE" >/dev/null
    for _ in $(seq 1 60); do
      if curl -fsS http://127.0.0.1:5080/healthz >/dev/null 2>&1; then
        echo "viz-ocr (rust) up on http://127.0.0.1:5080 ($plat)"; exit 0
      fi
      sleep 1
    done
    echo "ERROR: viz-ocr did not become healthy; docker logs $RUST_NAME:" >&2
    docker logs --tail 50 "$RUST_NAME" >&2 || true
    exit 1 ;;
  rust-down)
    docker rm -f "$RUST_NAME"; exit 0 ;;
esac

pyver() { "$1" -c 'import sys; print("%d.%d" % sys.version_info[:2])' 2>/dev/null; }
supported() { case "$1" in 3.10|3.11|3.12) return 0 ;; *) return 1 ;; esac; }
newer() { "$1" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 13) else 1)' 2>/dev/null; }

pick_python() {
  local c v fallback=""
  local cands=()
  if [ -n "${PYTHON:-}" ]; then cands+=("$PYTHON"); fi
  for n in python3.12 python3.11 python3.10; do
    cands+=("$n" "/opt/homebrew/bin/$n" "/usr/local/bin/$n")
  done
  cands+=(python3 /opt/homebrew/bin/python3 /usr/local/bin/python3)
  for c in "${cands[@]}"; do
    command -v "$c" >/dev/null 2>&1 || continue
    v=$(pyver "$c") || continue
    if supported "$v"; then echo "$c"; return 0; fi
    if [ -n "${PYTHON:-}" ] && [ "$c" = "$PYTHON" ]; then
      echo "WARNING: PYTHON=$PYTHON is Python $v (3.10-3.12 recommended); trying it anyway" >&2
      echo "$c"; return 0
    fi
    if [ -z "$fallback" ] && newer "$c"; then fallback="$c"; fi
  done
  if [ -n "$fallback" ]; then
    echo "WARNING: no Python 3.10-3.12 found; using $fallback ($(pyver "$fallback")) with the rapidocr+onnxruntime fallback." >&2
    echo "         If the install fails: brew install python@3.12  (or PYTHON=/opt/homebrew/bin/python3.12 ./run.sh)" >&2
    echo "$fallback"; return 0
  fi
  echo "ERROR: need Python 3.10-3.12. Install one: brew install python@3.12" >&2
  echo "       then rerun, or point at it: PYTHON=/opt/homebrew/bin/python3.12 ./run.sh" >&2
  return 1
}

PY=$(pick_python)
WANT=$(pyver "$PY")
if [ -x .venv/bin/python ] && [ "$(pyver .venv/bin/python)" != "$WANT" ]; then
  echo "Recreating .venv for Python $WANT (was $(pyver .venv/bin/python || echo broken))"
  rm -rf .venv
fi
if [ ! -x .venv/bin/python ]; then
  echo "Creating .venv with $PY (Python $WANT)"
  rm -rf .venv
  "$PY" -m venv .venv
  .venv/bin/python -m pip install --upgrade pip >/dev/null
fi
if [ ! -f .venv/.req-stamp ] || [ requirements.txt -nt .venv/.req-stamp ]; then
  if ! .venv/bin/python -m pip install -r requirements.txt; then
    echo "ERROR: dependency install failed on Python $WANT. Use Python 3.10-3.12:" >&2
    echo "       brew install python@3.12 && rm -rf .venv && PYTHON=/opt/homebrew/bin/python3.12 ./run.sh" >&2
    exit 1
  fi
  # rapidocr-onnxruntime pulls in opencv-python (GUI build, needs libGL on Linux); keep only headless.
  if .venv/bin/python -m pip show opencv-python >/dev/null 2>&1; then
    .venv/bin/python -m pip uninstall -y opencv-python opencv-python-headless
    .venv/bin/python -m pip install --no-deps opencv-python-headless
  fi
  touch .venv/.req-stamp
fi
case "${1:-}" in
  # ./run.sh backtest [--ids ...] : re-run the pipeline over data/captures (anonymised summary)
  backtest) shift; exec .venv/bin/python backtest.py "$@" ;;
  # ./run.sh test : tool tests + packages/viz-ocr tests
  test) shift; exec .venv/bin/python -m pytest -q tests ../../packages/viz-ocr/tests "$@" ;;
esac
exec .venv/bin/python app.py "$@"
