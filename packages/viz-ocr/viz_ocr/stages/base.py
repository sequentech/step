# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Stage base class and the shared pipeline context."""

from __future__ import annotations

import base64

import cv2
import numpy as np


class StageError(Exception):
    """A stage could not produce its output; the pipeline stops with tier C."""


class Context:
    def __init__(self, image_bytes: bytes, debug: bool):
        self.image_bytes = image_bytes
        self.debug = debug
        self.reasons: list[str] = []
        self.data: dict = {}
        self._images: dict[str, str] = {}

    def __getitem__(self, k):
        return self.data[k]

    def __setitem__(self, k, v):
        self.data[k] = v

    def get(self, k, default=None):
        return self.data.get(k, default)

    def image(self, name: str, img: np.ndarray, max_side: int = 1400) -> None:
        """Attach a debug image (only when debug is on)."""
        if not self.debug or img is None or img.size == 0:
            return
        h, w = img.shape[:2]
        s = min(1.0, max_side / max(h, w))
        if s < 1.0:
            img = cv2.resize(img, (int(w * s), int(h * s)), interpolation=cv2.INTER_AREA)
        ok, buf = cv2.imencode(".png", img)
        if ok:
            self._images[name] = base64.b64encode(buf.tobytes()).decode("ascii")

    def take_images(self) -> dict[str, str]:
        imgs, self._images = self._images, {}
        return imgs


class Stage:
    defaults: dict = {}

    def __init__(self, id: str, params: dict | None = None):
        self.id = id
        self.params = {**self.defaults, **(params or {})}

    def p(self, k):
        return self.params[k]

    def run(self, ctx: Context) -> list[str]:
        """Do the work, return human-readable notes."""
        raise NotImplementedError
