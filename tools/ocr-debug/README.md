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
