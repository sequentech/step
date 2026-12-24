# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
from __future__ import annotations

import cv2

from .. import ocr_engine
from .base import Stage


class Ocr(Stage):
    defaults = {"min_conf": 0.3}

    def run(self, ctx):
        page = ctx["page"]
        lines = [ln for ln in ocr_engine.detect_read(page) if ln["conf"] >= self.p("min_conf")]
        lines.sort(key=lambda ln: (ln["box"][1], ln["box"][0]))
        ctx["lines"] = lines
        if ctx.debug:
            vis = page.copy()
            for ln in lines:
                x, y, w, h = ln["box"]
                cv2.rectangle(vis, (x, y), (x + w, y + h), (0, 160, 0), 2)
            ctx.image("ocr_boxes", vis)
        mean = sum(ln["conf"] for ln in lines) / max(1, len(lines))
        return [f"{len(lines)} lines", f"mean conf {mean:.3f}"]
