# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Deskew and map the data page to a canonical 125 x 88 mm frame.

The page box is estimated from the MRZ (which sits at the bottom of the page).
If a 4-sided page outline close to that estimate is found, a full homography
is used (fixes perspective); otherwise the MRZ-derived similarity transform.
"""

from __future__ import annotations

import cv2
import numpy as np

from .base import Stage

PAGE_W_MM, PAGE_H_MM = 125.0, 88.0


def order_quad(q):
    q = np.asarray(q, np.float32).reshape(4, 2)
    s = q.sum(1)
    d = np.diff(q, axis=1).ravel()
    return np.float32([q[np.argmin(s)], q[np.argmin(d)], q[np.argmax(s)], q[np.argmax(d)]])


def quad_iou(a, b, shape):
    m1 = np.zeros(shape[:2], np.uint8)
    m2 = np.zeros(shape[:2], np.uint8)
    cv2.fillPoly(m1, [a.astype(np.int32)], 1)
    cv2.fillPoly(m2, [b.astype(np.int32)], 1)
    inter = np.logical_and(m1, m2).sum()
    union = np.logical_or(m1, m2).sum()
    return inter / max(1, union)


class Rectify(Stage):
    defaults = {"mrz_left_mm": 6.6, "mrz_bottom_mm": 5.6, "min_px_per_mm": 8.0,
                "max_px_per_mm": 20.0, "use_page_edges": True, "page_iou_min": 0.80,
                "pad_mm": 2.0, "corner_tol": 0.08,
                # "external" (default): one external-contour approximation; misses the page on
                # most real captures (IoU 0.00) but the MRZ-similarity fallback reads the MRZ
                # better on synthetic hi-res frames. "robust": every large contour, hull
                # approximations + rectangle fallback, corner check; finds the page far more
                # often. Backtest on real captures before switching.
                "page_search": "external"}

    def _estimate_quad(self, ctx):
        band = ctx["mrz_band"]
        (cx, cy), (w, h), a = band["center"], band["size"], band["angle"]
        ppm = ctx["px_per_mm"]
        left = -w / 2 - self.p("mrz_left_mm") * ppm
        bottom = h / 2 + self.p("mrz_bottom_mm") * ppm
        right = left + PAGE_W_MM * ppm
        top = bottom - PAGE_H_MM * ppm
        local = np.float32([[left, top], [right, top], [right, bottom], [left, bottom]])
        t = np.radians(a)
        R = np.float32([[np.cos(t), -np.sin(t)], [np.sin(t), np.cos(t)]])
        return local @ R.T + np.float32([cx, cy])

    def _find_page_external(self, ctx, est):
        img = ctx["img"]
        H0, W0 = img.shape[:2]
        s = 1000.0 / max(H0, W0)
        small = cv2.resize(img, (int(W0 * s), int(H0 * s)), interpolation=cv2.INTER_AREA)
        g = cv2.GaussianBlur(cv2.cvtColor(small, cv2.COLOR_BGR2GRAY), (5, 5), 0)
        edges = cv2.Canny(g, 30, 90)
        edges = cv2.dilate(edges, None, iterations=2)
        cnts, _ = cv2.findContours(edges, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
        est_s = est * s
        best, best_iou = None, 0
        for c in sorted(cnts, key=cv2.contourArea, reverse=True)[:5]:
            peri = cv2.arcLength(c, True)
            approx = cv2.approxPolyDP(c, 0.02 * peri, True)
            if len(approx) != 4:
                continue
            q = order_quad(approx)
            iou = quad_iou(q, est_s, small.shape)
            if iou > best_iou:
                best, best_iou = q, iou
        if best is not None and best_iou >= self.p("page_iou_min"):
            return best / s, best_iou
        return None, best_iou

    def _find_page(self, ctx, est):
        if self.p("page_search") != "robust":
            self._n_quads = None
            return self._find_page_external(ctx, est)
        img = ctx["img"]
        H0, W0 = img.shape[:2]
        s = 1000.0 / max(H0, W0)
        small = cv2.resize(img, (int(W0 * s), int(H0 * s)), interpolation=cv2.INTER_AREA)
        g = cv2.GaussianBlur(cv2.cvtColor(small, cv2.COLOR_BGR2GRAY), (5, 5), 0)
        est_s = est * s
        est_area = max(1.0, cv2.contourArea(est_s.astype(np.float32)))
        best, best_iou, nq = None, 0.0, 0
        # The data page is rarely one clean external contour on real captures (the booklet,
        # the cover, the hand and the frame edge touch it; corners are rounded): look at every
        # large contour (RETR_LIST), approximate its convex hull at a few tolerances, and fall
        # back to the hull's min-area rectangle when it is nearly rectangular.
        for lo, hi in ((30, 90), (15, 45), (50, 150)):
            edges = cv2.dilate(cv2.Canny(g, lo, hi), None, iterations=2)
            cnts, _ = cv2.findContours(edges, cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)
            for c in sorted(cnts, key=cv2.contourArea, reverse=True)[:15]:
                hull = cv2.convexHull(c)
                ha = cv2.contourArea(hull)
                if ha < 0.4 * est_area or ha > 2.5 * est_area:
                    continue
                quads = []
                peri = cv2.arcLength(hull, True)
                for eps in (0.015, 0.02, 0.03):
                    approx = cv2.approxPolyDP(hull, eps * peri, True)
                    if len(approx) == 4:
                        quads.append(order_quad(approx))
                        break
                rect = cv2.boxPoints(cv2.minAreaRect(hull))
                if not quads and ha / max(1.0, cv2.contourArea(rect)) > 0.92:
                    # rounded corners: the rectangle loses perspective, so it only competes
                    # at a discount against true 4-vertex outlines
                    quads.append(("rect", order_quad(rect)))
                else:
                    quads = [("poly", q) for q in quads]
                for kind, q in quads:
                    nq += 1
                    # every corner near the MRZ-derived estimate: perspective moves corners a
                    # little, a wrong outline (booklet, cover, photo box) moves them a lot
                    dev = np.linalg.norm(q - order_quad(est_s), axis=1).max()
                    if dev > self.p("corner_tol") * np.linalg.norm(est_s[1] - est_s[0]):
                        continue
                    iou = quad_iou(q, est_s, small.shape) - (0.08 if kind == "rect" else 0.0)
                    if iou > best_iou:
                        best, best_iou = q, iou
            if best_iou >= self.p("page_iou_min"):
                break
        self._n_quads = nq
        if best is not None and best_iou >= self.p("page_iou_min"):
            return best / s, best_iou
        return None, best_iou

    def run(self, ctx):
        img = ctx["img"]
        est = self._estimate_quad(ctx)
        quad, mode, iou = order_quad(est), "mrz-similarity", 0.0
        if self.p("use_page_edges"):
            found, iou = self._find_page(ctx, est)
            if found is not None:
                quad, mode = found, "page-homography"
        ppm = float(np.clip(ctx["px_per_mm"], self.p("min_px_per_mm"), self.p("max_px_per_mm")))
        pad = self.p("pad_mm") * ppm
        W = int(round(PAGE_W_MM * ppm + 2 * pad))
        Hh = int(round(PAGE_H_MM * ppm + 2 * pad))
        dst = np.float32([[pad, pad], [W - pad, pad], [W - pad, Hh - pad], [pad, Hh - pad]])
        Hm = cv2.getPerspectiveTransform(quad, dst)
        page = cv2.warpPerspective(img, Hm, (W, Hh), flags=cv2.INTER_CUBIC,
                                   borderMode=cv2.BORDER_REPLICATE)
        ctx["page"] = page
        ctx["H"] = Hm
        ctx["page_ppm"] = ppm
        ctx["page_pad"] = pad
        ctx["rectify_mode"] = mode
        if ctx.debug:
            vis = img.copy()
            cv2.polylines(vis, [order_quad(est).astype(np.int32)], True, (0, 165, 255), 3)
            cv2.polylines(vis, [quad.astype(np.int32)], True, (0, 200, 0), 3)
            ctx.image("page_quad", vis)
            ctx.image("page", page)
        return [mode, f"page edge IoU {iou:.2f}" + (f" ({self._n_quads} quads)" if getattr(self, "_n_quads", None) is not None else ""), f"canonical {W}x{Hh} at {ppm:.2f} px/mm"]
