# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Thin wrapper around rapidocr-onnxruntime (PP-OCR ONNX models)."""

from __future__ import annotations

import functools
import logging

import numpy as np


@functools.lru_cache(maxsize=1)
def engine():
    """Return a callable (img, use_det, use_cls, use_rec) -> [(quad|None, text, score)].

    Python <= 3.12 uses rapidocr-onnxruntime (v1); 3.13+ has no wheels for it, so we use
    rapidocr (v3, models bundled) + onnxruntime. Both run the same PP-OCR ONNX models.
    """
    logging.getLogger("RapidOCR").setLevel(logging.WARNING)
    try:
        from rapidocr_onnxruntime import RapidOCR

        eng = RapidOCR()

        def call(img, use_det=True, use_cls=False, use_rec=True):
            res, _ = eng(img, use_det=use_det, use_cls=use_cls, use_rec=use_rec)
            if not res:
                return []
            if use_det:
                return [(q, t, float(c)) for q, t, c in res]
            return [(None, r[0], float(r[1])) for r in res]

        call.backend = "rapidocr-onnxruntime"
    except ImportError:
        from rapidocr import RapidOCR

        eng = RapidOCR()

        def call(img, use_det=True, use_cls=False, use_rec=True):
            out = eng(img, use_det=use_det, use_cls=use_cls, use_rec=use_rec)
            txts = getattr(out, "txts", None)
            if not txts:
                return []
            scores = getattr(out, "scores", None) or [0.0] * len(txts)
            boxes = getattr(out, "boxes", None)
            if boxes is None or not use_det:
                boxes = [None] * len(txts)
            return [(None if b is None else np.asarray(b).tolist(), t, float(c))
                    for b, t, c in zip(boxes, txts, scores)]

        call.backend = "rapidocr"
    logging.getLogger("RapidOCR").setLevel(logging.WARNING)
    return call


def backend() -> str:
    return engine().backend


def box_xywh(pts) -> list[int]:
    a = np.asarray(pts, dtype=np.float32).reshape(-1, 2)
    x0, y0 = a.min(0)
    x1, y1 = a.max(0)
    return [int(x0), int(y0), int(x1 - x0), int(y1 - y0)]


def detect_read(img: np.ndarray) -> list[dict]:
    """Detection + recognition. Returns [{text, conf, box:[x,y,w,h], quad}]."""
    out = []
    for quad, text, conf in engine()(img, use_det=True, use_cls=False, use_rec=True):
        if quad is None:
            continue
        out.append({"text": str(text), "conf": float(conf), "box": box_xywh(quad),
                    "quad": np.asarray(quad, np.float32).tolist()})
    return out


def read_line(img: np.ndarray) -> tuple[str, float]:
    """Recognition only on a single-line crop."""
    res = engine()(img, use_det=False, use_cls=False, use_rec=True)
    if not res:
        return "", 0.0
    return str(res[0][1]), float(res[0][2])
