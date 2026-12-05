# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
from __future__ import annotations

import cv2
import numpy as np

from .base import Stage, StageError


class Decode(Stage):
    defaults = {"min_side": 400, "max_side": 12000, "max_megapixels": 80}

    def run(self, ctx):
        buf = np.frombuffer(ctx.image_bytes or b"", np.uint8)
        img = cv2.imdecode(buf, cv2.IMREAD_COLOR) if buf.size else None
        if img is None:
            raise StageError("decode: not a decodable image")
        h, w = img.shape[:2]
        if min(h, w) < self.p("min_side"):
            raise StageError(f"decode: image too small ({w}x{h}, min side {self.p('min_side')})")
        if max(h, w) > self.p("max_side") or w * h > self.p("max_megapixels") * 1e6:
            raise StageError(f"decode: image too large ({w}x{h})")
        ctx["img"] = img
        ctx["gray"] = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
        ctx.image("input", img)
        return [f"{w}x{h}, {len(ctx.image_bytes)} bytes"]
