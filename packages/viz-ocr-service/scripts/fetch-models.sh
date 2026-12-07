#!/bin/sh
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
#
# Fetch the PP-OCRv4 det + rec ONNX models from the rapidocr-onnxruntime 1.4.4
# wheel on PyPI, pinned by sha256 (wheel and each model). Runs at image build
# time (and once on a developer machine); the service itself never downloads.
# Usage: fetch-models.sh <dest-dir>
set -eu
DEST=${1:?usage: fetch-models.sh <dest-dir>}
WHEEL_URL=https://files.pythonhosted.org/packages/ba/12/1e5497183bdbe782dbb91bad1d0d2297dba4d2831b2652657f7517bfc6df/rapidocr_onnxruntime-1.4.4-py3-none-any.whl
WHEEL_SHA256=971d7d5f223a7a808662229df1ef69893809d8457d834e6373d3854bc1782cbf
DET_SHA256=d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9
REC_SHA256=48fc40f24f6d2a207a2b1091d3437eb3cc3eb6b676dc3ef9c37384005483683b

mkdir -p "$DEST"
if [ -f "$DEST/det.onnx" ] && [ -f "$DEST/rec.onnx" ] \
  && echo "$DET_SHA256  $DEST/det.onnx" | sha256sum -c - >/dev/null 2>&1 \
  && echo "$REC_SHA256  $DEST/rec.onnx" | sha256sum -c - >/dev/null 2>&1; then
  echo "models already present"; exit 0
fi
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
curl -fsSL --retry 3 -o "$TMP/w.whl" "$WHEEL_URL"
echo "$WHEEL_SHA256  $TMP/w.whl" | sha256sum -c -
if command -v unzip >/dev/null 2>&1; then
  unzip -q -j -o "$TMP/w.whl" \
    rapidocr_onnxruntime/models/ch_PP-OCRv4_det_infer.onnx \
    rapidocr_onnxruntime/models/ch_PP-OCRv4_rec_infer.onnx -d "$TMP"
else
  python3 -I -m zipfile -e "$TMP/w.whl" "$TMP/x"
  mv "$TMP"/x/rapidocr_onnxruntime/models/ch_PP-OCRv4_*_infer.onnx "$TMP/"
fi
echo "$DET_SHA256  $TMP/ch_PP-OCRv4_det_infer.onnx" | sha256sum -c -
echo "$REC_SHA256  $TMP/ch_PP-OCRv4_rec_infer.onnx" | sha256sum -c -
mv "$TMP/ch_PP-OCRv4_det_infer.onnx" "$DEST/det.onnx"
mv "$TMP/ch_PP-OCRv4_rec_infer.onnx" "$DEST/rec.onnx"
echo "models in $DEST"
