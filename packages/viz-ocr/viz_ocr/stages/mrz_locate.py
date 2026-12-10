# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Find the two MRZ lines: blackhat + Scharr-x, close, Otsu, minAreaRect."""

from __future__ import annotations

import cv2
import numpy as np

from .base import Stage, StageError

MRZ_LINE_MM = 111.76  # 44 chars x 2.54 mm


def norm_rect(rect):
    (cx, cy), (w, h), a = rect
    if w < h:
        w, h, a = h, w, a - 90
    while a > 45:
        a -= 180
    while a <= -45:
        a += 180
    # after the swap a is within (-45, 45] for near-horizontal boxes
    return (cx, cy), (w, h), a


def merge_collinear(cnts, min_w=0.0, max_gap_h=2.5, max_angle=4.0):
    """Join text-line fragments on the same line (an MRZ line split by a gap in the
    threshold: wide-angle frames, glare, a fold) so the pair check sees whole lines."""
    items = []
    for c in cnts:
        (cx, cy), (w, h), a = norm_rect(cv2.minAreaRect(c))
        if h >= 2 and w / h >= 3 and w >= min_w:
            items.append([c, cx, cy, w, h, a])
        else:
            items.append([c, None, None, None, None, None])
    merged = True
    while merged:
        merged = False
        lines = [it for it in items if it[1] is not None]
        for i, A in enumerate(lines):
            for B in lines[i + 1:]:
                if abs(A[5] - B[5]) > max_angle:
                    continue
                h = max(A[4], B[4])
                if min(A[4], B[4]) < 0.5 * h:
                    continue
                t = np.radians(A[5])
                ddx = B[1] - A[1]
                ddy = B[2] - A[2]
                along = ddx * np.cos(t) + ddy * np.sin(t)
                normal = -ddx * np.sin(t) + ddy * np.cos(t)
                gap = abs(along) - (A[3] + B[3]) / 2
                if abs(normal) > 0.5 * h or gap > max_gap_h * h:
                    continue
                c = np.vstack([A[0], B[0]])
                (cx, cy), (w, hh), a = norm_rect(cv2.minAreaRect(c))
                items = [it for it in items if it is not A and it is not B]
                items.append([c, cx, cy, w, hh, a])
                merged = True
                break
            if merged:
                break
    return [it[0] for it in items]


class MrzLocate(Stage):
    defaults = {"work_width": 1000, "min_aspect": 10.0, "min_width_frac": 0.3,
                "pair_width_tol": 0.25, "pair_dx_tol": 0.15, "try_orientations": True,
                # Retry widths when no MRZ pair is found at work_width (small passport in a
                # large frame, or a very close shot).
                "retry_work_widths": [1600, 700]}

    def run(self, ctx):
        """Try the image as is, then rotated 90/270; then decide 0 vs 180 by reading line 2."""
        tried = []
        rots = [None, cv2.ROTATE_90_CLOCKWISE, cv2.ROTATE_90_COUNTERCLOCKWISE] \
            if self.p("try_orientations") else [None]
        img0, gray0 = ctx["img"], ctx["gray"]
        err = None
        for rot in rots:
            if rot is not None:
                ctx["img"], ctx["gray"] = cv2.rotate(img0, rot), cv2.rotate(gray0, rot)
            try:
                notes = self._run(ctx)
            except StageError as e:
                err = e
                tried.append(str(e))
                continue
            name = {None: "0", cv2.ROTATE_90_CLOCKWISE: "90cw",
                    cv2.ROTATE_90_COUNTERCLOCKWISE: "90ccw"}[rot]
            if self.p("try_orientations") and self._upside_down(ctx):
                ctx["img"], ctx["gray"] = cv2.rotate(ctx["img"], cv2.ROTATE_180), \
                    cv2.rotate(ctx["gray"], cv2.ROTATE_180)
                notes = self._run(ctx)
                name += "+180"
            ctx["orientation"] = name
            return [f"orientation {name}"] + notes
        ctx["img"], ctx["gray"] = img0, gray0
        raise err

    def _upside_down(self, ctx) -> bool:
        from .. import ocr_engine
        from ..mrz import clean

        band = ctx["mrz_band"]
        (cx, cy), (w, h), a = band["center"], band["size"], band["angle"]
        M = cv2.getRotationMatrix2D((cx, cy), a, 1.0)
        M[:, 2] += (w / 2 + 8 - cx, h / 2 + 8 - cy)
        crop = cv2.warpAffine(ctx["img"], M, (int(w + 16), int(h + 16)),
                              borderMode=cv2.BORDER_REPLICATE)
        hh = crop.shape[0]

        def score(im):
            t, c = ocr_engine.read_line(im[hh // 2 - 4:, :])
            ok = len(clean(t)) / max(1, len(t.replace(" ", "")))
            digits = sum(ch.isdigit() for ch in t)
            return c * ok + 0.01 * digits

        return score(cv2.rotate(crop, cv2.ROTATE_180)) > score(crop) + 0.1

    def _run(self, ctx):
        err = None
        for ww in [self.p("work_width")] + list(self.p("retry_work_widths") or []):
            try:
                notes = self._run_at(ctx, int(ww))
                return notes + ([f"work width {ww}"] if err else [])
            except StageError as e:
                err = e
        raise err

    def _run_at(self, ctx, ww):
        gray = ctx["gray"]
        H0, W0 = gray.shape
        s = ww / W0
        g = cv2.resize(gray, (ww, int(H0 * s)), interpolation=cv2.INTER_AREA)
        g = cv2.GaussianBlur(g, (3, 3), 0)
        k = ww / 1000.0
        rect_k = cv2.getStructuringElement(cv2.MORPH_RECT, (max(3, int(15 * k)), max(3, int(5 * k))))
        black = cv2.morphologyEx(g, cv2.MORPH_BLACKHAT, rect_k)
        gx = cv2.Scharr(black, cv2.CV_32F, 1, 0)
        gx = np.abs(gx)
        gx = (255 * (gx - gx.min()) / max(1e-6, gx.max() - gx.min())).astype(np.uint8)
        close_k = cv2.getStructuringElement(cv2.MORPH_RECT, (max(5, int(25 * k)), max(1, int(3 * k))))
        closed = cv2.morphologyEx(gx, cv2.MORPH_CLOSE, close_k)
        _, th = cv2.threshold(closed, 0, 255, cv2.THRESH_BINARY | cv2.THRESH_OTSU)
        th = cv2.erode(th, None, iterations=1)
        th = cv2.dilate(th, None, iterations=1)
        cnts, _ = cv2.findContours(th, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)

        cands = []
        for c in merge_collinear(cnts, min_w=0.05 * ww):
            (cx, cy), (w, h), a = norm_rect(cv2.minAreaRect(c))
            if h < 2 or w / h < self.p("min_aspect") or w < self.p("min_width_frac") * ww:
                continue
            cands.append({"c": c, "cx": cx, "cy": cy, "w": w, "h": h, "a": a})
        if ctx.debug:
            vis = cv2.cvtColor(th, cv2.COLOR_GRAY2BGR)
            for cd in cands:
                cv2.drawContours(vis, [cd["c"]], -1, (0, 200, 255), 2)
            ctx.image("mrz_threshold", vis)
        if len(cands) < 1:
            raise StageError("mrz_locate: no MRZ-like text lines found")

        # Pair: two near-parallel lines of similar length, one right below the other.
        best, best_score = None, -1e9
        tol = self.p("pair_width_tol")
        for i, a in enumerate(cands):
            for j, b in enumerate(cands):
                if i == j:
                    continue
                if abs(a["w"] - b["w"]) > tol * max(a["w"], b["w"]) or abs(a["a"] - b["a"]) > 4:
                    continue
                ang = np.radians(a["a"])
                # signed offset of b relative to a along the line normal (positive = below)
                dy = -(b["cx"] - a["cx"]) * np.sin(ang) + (b["cy"] - a["cy"]) * np.cos(ang)
                dx = (b["cx"] - a["cx"]) * np.cos(ang) + (b["cy"] - a["cy"]) * np.sin(ang)
                lh = max(a["h"], b["h"])
                if not (0.8 * lh < dy < 4.0 * lh) or abs(dx) > self.p("pair_dx_tol") * a["w"]:
                    continue
                score = a["w"] + b["w"] + 0.5 * (a["cy"] + b["cy"]) * 0.2
                if score > best_score:
                    best, best_score = (a, b), score
        if best is None:
            raise StageError("mrz_locate: found text lines but no 2-line MRZ pair")
        pts = np.vstack([best[0]["c"], best[1]["c"]]).reshape(-1, 2).astype(np.float32) / s
        (cx, cy), (w, h), a = norm_rect(cv2.minAreaRect(pts))
        box = cv2.boxPoints(((cx, cy), (w, h), a))
        ppm = w / MRZ_LINE_MM
        ctx["mrz_band"] = {"center": [float(cx), float(cy)], "size": [float(w), float(h)],
                           "angle": float(a), "box": box.tolist()}
        ctx["px_per_mm"] = float(ppm)
        if ctx.debug:
            vis = ctx["img"].copy()
            cv2.polylines(vis, [box.astype(np.int32)], True, (0, 0, 255), max(2, int(3 / s)))
            ctx.image("mrz_band", vis)
        return [f"{len(cands)} candidate lines", f"angle {a:.2f} deg", f"band {w:.0f}x{h:.0f}px",
                f"{ppm:.2f} px/mm"]
