<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->
# OCR debug tool

Phones capture a passport data page; the laptop runs the OCR pipeline and shows each stage.

**Requires Python 3.10–3.12** (`rapidocr-onnxruntime` has no wheels for 3.13+). On macOS:
`brew install python@3.12`. `run.sh` picks python3.12/3.11/3.10 (also from `/opt/homebrew/bin` and
`/usr/local/bin`). Set `PYTHON=/path/to/python3.12` to choose one yourself. On 3.13+ it falls back to `rapidocr` + `onnxruntime`, which is best effort.

```
cd tools/ocr-debug
./run.sh                       # one QR per network interface
./run.sh --host-ip 192.168.8.5 # a single QR for this IP
```

- Laptop: http://localhost:8080/ shows the QR codes and recent captures.
- Phone: scan the QR for its network, which opens `https://<ip>:8443/capture`. Accept the self-signed certificate: Chrome → Advanced → Proceed; Safari → Show Details → visit this website.
- The pipeline is `viz_ocr` (`packages/viz-ocr`, or `VIZ_OCR_PATH`), with the inline `pipeline_mvp.py` as the fallback.
- `config.yaml` is re-read on every request. Results pages can re-run a capture.
- Captures go to `data/captures/` (git-ignored). Use synthetic images only (`python synth.py out.jpg`).
- Tests: `.venv/bin/python -m unittest discover -s tests`.

## Ground truth and backtest

- On a capture's result page, confirm or correct each field under **Ground truth** and press
  **Save label** (written to `data/captures/<id>/label.json`; "none" = no middle name; untick a
  field to leave it unlabelled). `data/` is git-ignored.
- `./run.sh backtest` (or the **backtest** link on the home page) re-runs the current pipeline
  over every capture and compares with the capture-time result, the previous backtest and the
  labels. It writes `data/backtest/<timestamp>.json` and `.md`: anonymised (ids, device class,
  resolution, tiers, check-digit counts, per-field label match T/F), never field values. Exit
  status 1 when a labelled field that matched before no longer matches.
  Options: `--ids ID ...`, `--limit N`, `--baseline data/backtest/<file>.json`.
- `./run.sh test` runs `tests/` and `../../packages/viz-ocr/tests`.

## Rust service (production path, packages/viz-ocr-service)

- `./run.sh rust-up` builds the image (native arch, arm64 on the Mac) and runs it on
  `127.0.0.1:5080` (read-only root, tmpfs `/tmp`, no capabilities); `./run.sh rust-down` stops it.
- `pipeline: rust` in `config.yaml` (default) sends each capture to `rust_url` `/v1/read`, with
  the Python MRZ read as `expect` (as Keycloak passes Scanovate's MRZ). If the service is down the
  tool falls back to viz_ocr with a note; choosing "rust service" on the page never falls back.
- `./run.sh backtest --pipeline both` runs viz_ocr and rust on every capture and adds a
  side-by-side table (tier, middle present, middle correct vs label). `--pipeline rust|viz_ocr`
  backtests one of them; baselines are per pipeline choice.
