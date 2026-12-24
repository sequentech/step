# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""OCR the MRZ band, restrict to A-Z 0-9 <, rebuild 2 x 44 by position, parse TD3."""

from __future__ import annotations

import re

import cv2
import numpy as np
from rapidfuzz import fuzz

from .. import mrz as mrzlib
from .. import ocr_engine
from ..text import fold, norm_name
from .base import Stage, StageError


def _rows(segs):
    """Split segments into two rows by the largest gap in y centre."""
    if not segs:
        return []
    segs = sorted(segs, key=lambda s: s["box"][1] + s["box"][3] / 2)
    if len(segs) == 1:
        return [segs]
    ys = [s["box"][1] + s["box"][3] / 2 for s in segs]
    gaps = np.diff(ys)
    i = int(np.argmax(gaps))
    hmed = float(np.median([s["box"][3] for s in segs]))
    if gaps[i] < 0.5 * hmed:
        return [segs]
    return [segs[: i + 1], segs[i + 1:]]


def _assemble(rows, x0, pitch):
    out = []
    for row in rows:
        chars = ["<"] * mrzlib.TD3_LEN
        for s in sorted(row, key=lambda s: s["box"][0]):
            t = mrzlib.clean(s["text"])
            if not t:
                continue
            start = int(round((s["box"][0] - x0) / pitch))
            n_exp = max(1, int(round(s["box"][2] / pitch)))
            if abs(len(t) - n_exp) > 2 and set(t) <= {"<"}:
                t = "<" * n_exp
            for k, c in enumerate(t):
                if 0 <= start + k < mrzlib.TD3_LEN:
                    chars[start + k] = c
        out.append("".join(chars))
    return out


def _cell_vec(cell):
    v = cv2.resize(cell, (20, 28), interpolation=cv2.INTER_AREA).astype(np.float32).ravel()
    v -= v.mean()
    n = np.linalg.norm(v)
    return v / n if n > 1e-6 else v


def _read_by_cells(img, rows, line_texts, filler_ncc):
    """Fixed-pitch reconstruction.

    The recogniser is good at letter/digit runs but unreliable on long '<' runs read
    in isolation (and sometimes drops letters next to '<' in a whole-line read). So:
    cut each row into 44 cells by ink extent, learn the '<' glyph from the last cell
    of line 1 (always filler in practice when the whole-line read ends in '<'),
    mark filler cells by normalised cross-correlation, and recognise only the
    non-filler runs.
    """
    gray = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
    geo = []
    for row in rows:
        x0 = max(0, min(s["box"][0] for s in row))
        x1 = min(gray.shape[1], max(s["box"][0] + s["box"][2] for s in row))
        y0 = max(0, min(s["box"][1] for s in row))
        y1 = min(gray.shape[0], max(s["box"][1] + s["box"][3] for s in row))
        strip = gray[y0:y1, x0:x1]
        if strip.size == 0:
            return None
        _, th = cv2.threshold(strip, 0, 255, cv2.THRESH_BINARY_INV | cv2.THRESH_OTSU)
        cols = np.where((th > 0).sum(0) > max(2, 0.08 * th.shape[0]))[0]
        rws = np.where((th > 0).sum(1) > 0.01 * th.shape[1])[0]
        if len(cols) < 10 or len(rws) < 3:
            return None
        f, l = cols[0], cols[-1]
        pitch = (l - f) / 43.6  # ink extent spans ~43.6 pitches for a fixed-pitch font
        geo.append((x0, y0, strip, th[rws[0]:rws[-1] + 1], f, pitch, rws[0], rws[-1]))
    # '<' template from line 1, last cell. When the read does not end in '<<<' ('<' misread as
    # C/K/4 on soft captures), accept the template only if many line-1 cells match it, as filler
    # does (a name filling the whole line would not).
    x0, y0, strip, thv, f, p, r0, r1 = geo[0]
    cells = lambda thv, f, p: [thv[:, max(0, int(f - 0.2 * p + i * p)):int(f - 0.2 * p + (i + 1) * p)]  # noqa
                                for i in range(44)]
    c1 = cells(thv, f, p)
    if c1[43].size == 0:
        return None
    tmpl = _cell_vec(c1[43])
    if not line_texts[0].endswith("<<<"):
        n_like = sum(c.size > 0 and float(_cell_vec(c) @ tmpl) > filler_ncc for c in c1[:43])
        if n_like < 12:
            return None
    out = []
    for gi, (x0, y0, strip, thv, f, p, r0, r1) in enumerate(geo):
        cs = cells(thv, f, p)
        filler = [c.size > 0 and float(_cell_vec(c) @ tmpl) > filler_ncc for c in cs]
        chars = ["<"] * 44
        i = 0
        while i < 44:
            if filler[i]:
                i += 1
                continue
            j = i
            while j < 44 and not filler[j]:
                j += 1
            a = max(0, int(f - 0.2 * p + i * p))
            b = int(f - 0.2 * p + j * p)
            crop = cv2.copyMakeBorder(strip[:, a:b], 8, 8, 8, 8, cv2.BORDER_REPLICATE)
            t = _read_run(crop, j - i)
            if len(t) != j - i:
                # fall back to the whole-line read at these positions when it has 44 chars
                lt = line_texts[gi]
                t = lt[i:j] if len(lt) == 44 else (t + "<" * (j - i))[: j - i]
            chars[i:j] = list(t)
            i = j
        out.append("".join(chars))
    return out


def _dropped(l1: str, others: list[str]) -> int:
    """Letters this line-1 read lost compared with another clean (noise 0) read: its name
    letters are a strict subsequence of theirs (the whole-line recogniser drops letters next
    to '<', which can make the filler start early and look clean)."""
    def letters(t):
        return re.sub(r"[^A-Z]", "", mrzlib.clean(t)[5:])

    a, worst = letters(l1), 0
    for o in others:
        if mrzlib.line1_noise(o):  # extra letters in a noisy read are filler misreads
            continue
        b = letters(o)
        if len(b) > len(a):
            it = iter(b)
            if all(ch in it for ch in a):
                worst = max(worst, len(b) - len(a))
    return worst


def _printed_agreement(l1: str, texts: list[str]) -> float:
    """How well the line-1 names match some printed VIZ line (0..200, higher is better)."""
    p = mrzlib.parse_td3(l1, "")
    folded = [fold(norm_name(t)) for t in texts]
    score = 0.0
    for name in (p["surname"], p["given_names"]):
        if name and folded:
            score += max(fuzz.ratio(name, t) for t in folded)
    return score


def _read_run(gray_crop, n):
    """Recognise a run of n non-filler MRZ cells. Soft captures make the recogniser drop or
    merge letters; retry a few rescalings/sharpening and keep the first read of length n."""
    t0 = None
    for v in ("raw", "up", "down", "sharp"):
        g = gray_crop
        if v == "up":
            g = cv2.resize(g, None, fx=1.5, fy=1.5, interpolation=cv2.INTER_CUBIC)
        elif v == "down":
            g = cv2.resize(g, None, fx=0.75, fy=0.75, interpolation=cv2.INTER_AREA)
        elif v == "sharp":
            g = cv2.addWeighted(g, 2.0, cv2.GaussianBlur(g, (0, 0), 2.0), -1.0, 0)
        t = mrzlib.clean(ocr_engine.read_line(cv2.cvtColor(g, cv2.COLOR_GRAY2BGR))[0])
        if len(t) == n:
            return t
        t0 = t if t0 is None else t0
    return t0


def _segs(img, scale=1.0):
    """Detected MRZ-like segments; detection runs on img resized by `scale`, boxes are
    mapped back to img coordinates."""
    if scale != 1.0:
        img = cv2.resize(img, None, fx=scale, fy=scale, interpolation=cv2.INTER_AREA)
    out = [s for s in ocr_engine.detect_read(img) if len(mrzlib.clean(s["text"])) >= 2]
    if scale != 1.0:
        for sg in out:
            sg["box"] = [int(round(v / scale)) for v in sg["box"]]
    return out


# Detection is scale-sensitive on short, wide MRZ crops: soft (autofocus/blur, typically
# high-resolution) captures get both lines merged into one box, or none, at one scale and are
# fine at another.
DETECT_SCALES = (1.0, 0.6, 0.8)


def _find_rows(crop):
    """(two rows of segments, all segments) or (None, segments of the first try)."""
    first = None
    for sc in DETECT_SCALES:
        segs = _segs(crop, sc)
        first = segs if first is None else first
        rows = _rows(segs)
        if len(rows) == 2:
            return rows, segs
    for sc in DETECT_SCALES[:2]:
        rows = _split_rows(crop, sc)
        if rows is not None:
            return rows, rows[0] + rows[1]
    return None, first


def _split_rows(crop, scale=1.0):
    """Two rows of segments from detecting each MRZ line on its own (the other line painted
    over with the background, same geometry), or None."""
    g = cv2.cvtColor(crop, cv2.COLOR_BGR2GRAY)
    if g.shape[0] < 8:
        return None
    _, th = cv2.threshold(g, 0, 255, cv2.THRESH_BINARY_INV | cv2.THRESH_OTSU)
    prof = np.convolve((th > 0).sum(1).astype(np.float32), np.ones(3) / 3, mode="same")
    h = len(prof)
    lo, hi = int(0.3 * h), int(0.7 * h)
    seg = prof[lo:hi]
    low = np.where(seg <= seg.min() + 0.02 * max(1.0, float(prof.max())))[0]
    ys = lo + int(round((low[0] + low[-1]) / 2))  # middle of the valley, not its edge
    bg = np.median(crop.reshape(-1, 3), axis=0).astype(crop.dtype)
    rows = []
    for y0, y1 in ((ys, h), (0, ys)):  # paint the other line
        img = crop.copy()
        img[y0:y1] = bg
        segs = [sg for sg in _segs(img, scale) if (sg["box"][1] + sg["box"][3] / 2 < ys) == (y0 == ys)]
        if not segs:
            return None
        rows.append(segs)
    return rows


def _n_ok(parsed):
    return sum(parsed["check_digits_ok"].values())


class MrzRead(Stage):
    defaults = {"pad_mm": 1.5, "target_line_px": 48, "variants": ["raw", "clahe", "sharp"],
                # "band": the MRZ band rotated level from the input at the page scale (as the
                # page path does with the MRZ-similarity rectification), independent of the page
                # homography, which skews the fixed pitch slightly; "page": crop the rectified
                # page; "original": band at native resolution (measured worst on soft hi-res).
                "crop_from": "page", "downscale_interp": "area",
                "filler_ncc": 0.6}

    def _read(self, crop):
        rows, segs = _find_rows(crop)
        if rows is None:
            return None, segs
        # Both rows start at character 0; line 2 always ends with the composite digit.
        x0 = min(s["box"][0] for s in segs)
        x1 = max(s["box"][0] + s["box"][2] for s in rows[1])
        pitch = (x1 - x0) / mrzlib.TD3_LEN
        line_texts = ["".join(mrzlib.clean(s["text"]) for s in sorted(r, key=lambda s: s["box"][0]))
                      for r in rows]
        assembled = _assemble(rows, x0, pitch)
        whole = [lt if len(lt) == mrzlib.TD3_LEN else asm for lt, asm in zip(line_texts, assembled)]
        cand = [("line", whole)]
        cells = _read_by_cells(crop, rows, whole, self.p("filler_ncc"))
        if cells:
            cand.insert(0, ("cells", cells))
        return cand, segs

    def _crop_page(self, ctx):
        band = np.float32(ctx["mrz_band"]["box"]).reshape(-1, 1, 2)
        pb = cv2.perspectiveTransform(band, ctx["H"]).reshape(-1, 2)
        page = ctx["page"]
        pad = self.p("pad_mm") * ctx["page_ppm"]
        x0, y0 = np.maximum(pb.min(0) - pad, 0).astype(int)
        x1, y1 = pb.max(0) + pad
        x1, y1 = int(min(x1, page.shape[1])), int(min(y1, page.shape[0]))
        return page[y0:y1, x0:x1]

    def _crop_original(self, ctx, k=1.0):
        """The MRZ band straight from the input, rotated level and scaled by k (no resampling
        through the page homography, which can skew the fixed pitch the cell reader uses)."""
        img = ctx.get("img")
        band = ctx.get("mrz_band")
        if img is None or not band:
            return None
        (cx, cy), (w, h), a = band["center"], band["size"], band["angle"]
        pad = self.p("pad_mm") * ctx.get("px_per_mm", 0)
        W, H = int(round((w + 2 * pad) * k)), int(round((h + 2 * pad) * k))
        if W < 10 or H < 4:
            return None
        M = cv2.getRotationMatrix2D((cx, cy), a, k)
        M[:, 2] += (W / 2 - cx, H / 2 - cy)
        return cv2.warpAffine(img, M, (W, H), flags=cv2.INTER_CUBIC,
                              borderMode=cv2.BORDER_REPLICATE)

    def run(self, ctx):
        mode = self.p("crop_from")
        crop = None
        if mode in ("band", "original"):
            k = 1.0 if mode == "original" else \
                ctx.get("page_ppm", 1.0) / max(1e-6, ctx.get("px_per_mm", 1.0))
            crop = self._crop_original(ctx, k)
        if crop is None:
            crop = self._crop_page(ctx)
        if crop.size == 0:
            raise StageError("mrz_read: empty MRZ crop")
        # Scale so that each text line is about target_line_px tall.
        line_h = crop.shape[0] / 2.6
        sc = float(np.clip(self.p("target_line_px") / max(1.0, line_h), 0.25, 4.0))
        crop = cv2.resize(crop, None, fx=sc, fy=sc,
                          interpolation=cv2.INTER_AREA if sc < 1 and self.p("downscale_interp") == "area"
                          else cv2.INTER_CUBIC)
        ctx.image("mrz_crop", crop)

        best, notes, line1s = None, [], []
        for v in self.p("variants"):
            img = crop
            if v == "clahe":
                g = cv2.cvtColor(crop, cv2.COLOR_BGR2GRAY)
                g = cv2.createCLAHE(clipLimit=2.0, tileGridSize=(8, 8)).apply(g)
                img = cv2.cvtColor(g, cv2.COLOR_GRAY2BGR)
            elif v == "sharp":  # unsharp mask for soft (autofocus/blur) captures
                img = cv2.addWeighted(crop, 2.0, cv2.GaussianBlur(crop, (0, 0), 2.0), -1.0, 0)
            cands, segs = self._read(img)
            if not cands:
                notes.append(f"{v}: {len(segs)} segments, rows not found")
                continue
            for method, lines in cands:
                line1s.append((f"{v}/{method}", lines[0]))
                parsed = mrzlib.parse_td3(lines[0], lines[1])
                parsed["method"] = f"{v}/{method}"
                notes.append(f"{v}/{method}: {_n_ok(parsed)}/4 check digits {lines[0]}")
                if best is None or _n_ok(parsed) > _n_ok(best):
                    best = parsed
            # line 2 verified; keep trying variants while every line 1 read is implausible
            # (digits, letters in the filler): line 1 has no check digits
            if _n_ok(best) == 4 and min(mrzlib.line1_noise(l1) for _, l1 in line1s) == 0:
                break
        if best is None:
            ctx["mrz"] = mrzlib.empty_mrz()
            ctx.reasons.append("mrz_read: could not read two MRZ lines")
            return notes
        # Check digits only validate line 2; pick line 1 separately, by filler plausibility.
        # Ties on noise are broken by agreement of the names with the printed (VIZ) text.
        texts = [ln["text"] for ln in ctx.get("lines", [])]
        allc = [c[1] for c in line1s]
        key = lambda l1: (mrzlib.line1_noise(l1) + _dropped(l1, allc),  # noqa: E731
                          -_printed_agreement(l1, texts))
        m1, l1 = min(line1s, key=lambda c: key(c[1]))
        if key(l1) < key(best["raw_lines"][0]):
            method = best["method"]
            best = mrzlib.parse_td3(l1, best["raw_lines"][1])
            best["method"] = f"{method}, line 1 {m1}"
            notes.append(f"line 1 from {m1} (filler noise {mrzlib.line1_noise(l1)})")
        ctx["mrz"] = best
        if not all(best["check_digits_ok"].values()):
            bad = [k for k, ok in best["check_digits_ok"].items() if not ok]
            ctx.reasons.append("mrz: check digit failure: " + ", ".join(bad))
        notes += best["raw_lines"]
        return notes
