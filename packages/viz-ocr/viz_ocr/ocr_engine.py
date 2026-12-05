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
    from rapidocr_onnxruntime import RapidOCR

    logging.getLogger("RapidOCR").setLevel(logging.WARNING)
    return RapidOCR()


def box_xywh(pts) -> list[int]:
    a = np.asarray(pts, dtype=np.float32).reshape(-1, 2)
    x0, y0 = a.min(0)
    x1, y1 = a.max(0)
    return [int(x0), int(y0), int(x1 - x0), int(y1 - y0)]


def detect_read(img: np.ndarray, **kw) -> list[dict]:
    """Detection + recognition. Returns [{text, conf, box:[x,y,w,h], quad}]."""
    res, _ = engine()(img, use_cls=False, **kw)
    out = []
    for quad, text, conf in res or []:
        out.append({"text": str(text), "conf": float(conf), "box": box_xywh(quad),
                    "quad": np.asarray(quad, np.float32).tolist()})
    return out


def read_line(img: np.ndarray) -> tuple[str, float]:
    """Recognition only on a single-line crop."""
    res, _ = engine()(img, use_det=False, use_cls=False, use_rec=True)
    if not res:
        return "", 0.0
    text, conf = res[0][0], res[0][1]
    return str(text), float(conf)
