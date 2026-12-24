# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
from __future__ import annotations

import cv2
import numpy as np

from .base import Stage


class Quality(Stage):
    defaults = {"work_width": 1000, "blur_min": 60.0, "glare_v_min": 252, "glare_s_max": 20,
                "glare_max_share": 0.04}

    def run(self, ctx):
        img = ctx["img"]
        h, w = img.shape[:2]
        s = self.p("work_width") / w
        small = cv2.resize(img, (self.p("work_width"), max(1, int(h * s))), interpolation=cv2.INTER_AREA)
        gray = cv2.cvtColor(small, cv2.COLOR_BGR2GRAY)
        blur = float(cv2.Laplacian(gray, cv2.CV_64F).var())
        hsv = cv2.cvtColor(small, cv2.COLOR_BGR2HSV)
        mask = (hsv[..., 2] >= self.p("glare_v_min")) & (hsv[..., 1] <= self.p("glare_s_max"))
        glare = float(mask.mean())
        ctx["quality"] = {"blur_laplacian_var": round(blur, 1), "glare_share": round(glare, 4)}
        notes = [f"laplacian var {blur:.1f}", f"glare share {glare:.3%}"]
        if blur < self.p("blur_min"):
            ctx.reasons.append(f"quality: blurry (laplacian var {blur:.0f} < {self.p('blur_min')})")
        if glare > self.p("glare_max_share"):
            ctx.reasons.append(f"quality: glare share {glare:.1%}")
        if ctx.debug:
            vis = small.copy()
            vis[mask] = (0, 0, 255)
            ctx.image("glare_mask", vis)
        return notes
