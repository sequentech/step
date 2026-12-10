# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Re-read the middle-name box from native pixels (raw + CLAHE [+ Tesseract]) and vote."""

from __future__ import annotations

import shutil
import subprocess
from collections import defaultdict

import cv2
import numpy as np

from .. import ocr_engine
from ..text import fold, norm_name
from .base import Stage


def tesseract_read(img: np.ndarray, timeout: float = 10.0) -> tuple[str, float] | None:
    exe = shutil.which("tesseract")
    if not exe:
        return None
    ok, buf = cv2.imencode(".png", img)
    try:
        r = subprocess.run([exe, "stdin", "stdout", "--psm", "7", "-l", "eng"],
                           input=buf.tobytes(), capture_output=True, timeout=timeout)
    except (subprocess.SubprocessError, OSError):
        return None
    return r.stdout.decode("utf-8", "replace").strip(), 0.7  # no per-line conf; fixed weight


def _binarize(crop):
    g = cv2.cvtColor(crop, cv2.COLOR_BGR2GRAY)
    _, th = cv2.threshold(g, 0, 255, cv2.THRESH_BINARY_INV | cv2.THRESH_OTSU)
    return th


def _letter_geometry(th):
    """Connected components split into letters and tilde-like marks above the cap line.

    A mark only counts as positive visual evidence of a tilde when it is a separate,
    complete blob (not touching the crop border, so not a clipped descender of the
    label above), wide and flat, sitting just above the cap line and centred over
    one letter.
    """
    H, W = th.shape
    n, lab, st, _ = cv2.connectedComponentsWithStats(th, 8)
    comps = [st[i] for i in range(1, n) if st[i][4] >= 6]
    if not comps:
        return None
    hmax = max(c[3] for c in comps)
    big = [c for c in comps if c[3] > 0.5 * hmax]
    cap_h = float(np.median([c[3] for c in big]))
    cap_top = float(np.median([c[1] for c in big]))
    letters = sorted([c for c in comps if c[3] > 0.6 * cap_h and c[1] + c[3] > cap_top + 0.5 * cap_h
                      and c[1] > cap_top - 0.5 * cap_h], key=lambda c: c[0])
    marks = []
    for c in comps:
        x, y, w, h, area = (int(v) for v in c)
        if y <= 1 or x <= 1 or x + w >= W - 1:  # clipped: not a whole glyph part
            continue
        gap = cap_top - (y + h)
        if not (-0.05 * cap_h <= gap <= 0.45 * cap_h):
            continue
        if not (0.10 * cap_h <= h <= 0.40 * cap_h and 0.35 * cap_h <= w <= 1.2 * cap_h
                and w >= 1.5 * h):
            continue
        cx = x + w / 2
        under = [L for L in letters if L[0] + 0.2 * L[2] <= cx <= L[0] + 0.8 * L[2]]
        if len(under) == 1 and w <= 1.3 * under[0][2]:
            marks.append(cx)
    return {"cap_h": cap_h, "cap_top": cap_top, "letters": letters, "marks": marks}


def word_count(geo):
    """Words = 1 + gaps between letter components wider than ~0.45 cap height."""
    ls = geo["letters"]
    if not ls:
        return 0
    gaps, right = [], ls[0][0] + ls[0][2]
    for c in ls[1:]:
        gaps.append(c[0] - right)
        right = max(right, c[0] + c[2])
    return 1 + sum(g > 0.45 * geo["cap_h"] for g in gaps)


def insert_spaces(text, geo):
    """Insert spaces at wide letter gaps when letters map 1:1 onto the characters."""
    ls = geo["letters"]
    compact = text.replace(" ", "")
    if len(ls) != len(compact):
        return None
    out = [compact[0]]
    right = ls[0][0] + ls[0][2]
    for k in range(1, len(ls)):
        if ls[k][0] - right > 0.45 * geo["cap_h"]:
            out.append(" ")
        out.append(compact[k])
        right = max(right, ls[k][0] + ls[k][2])
    return "".join(out)


def restore_enye(text, geo):
    """Put the tilde back on N only with positive visual evidence.

    The PP-OCR charsets have no Ñ, so the recogniser reads it as N. A restore needs a
    tilde blob centred over a letter, letters segmented one-to-one with the text, and
    that letter being N. No dictionary, no guessing: anything less leaves the N alone.
    """
    if not geo or not geo["marks"] or "N" not in text:
        return text, 0
    compact = [i for i, c in enumerate(text) if c != " "]
    letters = geo["letters"]
    if len(letters) != len(compact):
        return text, 0
    out = list(text)
    fixed = 0
    for mx in geo["marks"]:
        for k, c in enumerate(letters):
            if c[0] + 0.2 * c[2] <= mx <= c[0] + 0.8 * c[2]:
                idx = compact[k]
                if out[idx] == "N":
                    out[idx] = "Ñ"
                    fixed += 1
                break
    return "".join(out), fixed


class Reread(Stage):
    defaults = {"pad_mm": 1.0, "min_height_px": 48, "use_tesseract": True,
                "include_page_read": True, "restore_enye": True, "fix_spaces": True,
                "glare_v_min": 252, "glare_s_max": 20, "glare_max_share": 0.10,
                "glare_extend": 0.6}

    def glare_near(self, ctx, box):
        """Glare share over the box extended to the right (where a cut-off tail would be)."""
        x, y, w, h = box
        ext = (x, y - 0.2 * h, w * (1 + self.p("glare_extend")), h * 1.4)
        crop, _ = self.crop_native(ctx, ext)
        hsv = cv2.cvtColor(crop, cv2.COLOR_BGR2HSV)
        m = (hsv[..., 2] >= self.p("glare_v_min")) & (hsv[..., 1] <= self.p("glare_s_max"))
        return float(m.mean())

    def crop_native(self, ctx, box):
        x, y, w, h = box
        pad = self.p("pad_mm") * ctx["page_ppm"]
        pq = np.float32([[x - pad, y - pad], [x + w + pad, y - pad], [x + w + pad, y + h + pad],
                         [x - pad, y + h + pad]]).reshape(-1, 1, 2)
        oq = cv2.perspectiveTransform(pq, np.linalg.inv(ctx["H"])).reshape(-1, 2)
        f = ctx["px_per_mm"] / ctx["page_ppm"]  # native px per canonical px
        ow, oh = (w + 2 * pad) * f, (h + 2 * pad) * f
        up = max(1.0, self.p("min_height_px") / max(1.0, oh))
        ow, oh = int(round(ow * up)), int(round(oh * up))
        dst = np.float32([[0, 0], [ow, 0], [ow, oh], [0, oh]])
        M = cv2.getPerspectiveTransform(oq.astype(np.float32), dst)
        crop = cv2.warpPerspective(ctx["img"], M, (ow, oh), flags=cv2.INTER_CUBIC,
                                   borderMode=cv2.BORDER_REPLICATE)
        return crop, h * f  # crop, text box height in native px

    def run(self, ctx):
        anchors = ctx.get("anchors") or {}
        mid = anchors.get("middle_name")
        if not mid or (ctx.get("middle") or {}).get("present") is not True:
            ctx["middle_votes"] = []
            return ["no middle-name box to re-read"]
        crop, native_h = self.crop_native(ctx, mid["box"])
        ctx["middle_native_box_h"] = float(native_h)
        g = cv2.cvtColor(crop, cv2.COLOR_BGR2GRAY)
        clahe = cv2.cvtColor(cv2.createCLAHE(clipLimit=2.0, tileGridSize=(4, 4)).apply(g),
                             cv2.COLOR_GRAY2BGR)
        ctx.image("middle_raw", crop)
        ctx.image("middle_clahe", clahe)
        votes = []
        if self.p("include_page_read"):
            votes.append({"engine": "page", "text": mid["text"], "conf": mid["conf"]})
        for name, im in (("raw", crop), ("clahe", clahe)):
            t, c = ocr_engine.read_line(im)
            votes.append({"engine": name, "text": t, "conf": c})
        if self.p("use_tesseract"):
            tr = tesseract_read(clahe)
            if tr is not None:
                votes.append({"engine": "tesseract", "text": tr[0], "conf": tr[1]})
        # Vote on the folded form; weight = confidence.
        groups = defaultdict(list)
        for v in votes:
            key = fold(norm_name(v["text"])).replace(" ", "")
            if key:
                groups[key].append(v)
        total = sum(v["conf"] for v in votes) or 1.0
        winner = max(groups.items(), key=lambda kv: sum(v["conf"] for v in kv[1]), default=None)
        ctx["middle_votes"] = votes
        if winner is None:
            ctx.reasons.append("reread: no readable text in middle-name box")
            return [f"{v['engine']}: {v['text']!r} {v['conf']:.3f}" for v in votes]
        key, vs = winner
        notes = [f"{v['engine']}: {v['text']!r} {v['conf']:.3f}" for v in votes]
        th = _binarize(crop)
        geo = _letter_geometry(th)
        # Word spacing from geometry: pick the group variant whose word count matches.
        cands = [norm_name(v["text"]) for v in vs]
        if self.p("fix_spaces") and geo:
            nw = word_count(geo)
            match = [c for c in cands if len(c.split()) == nw]
            notes.append(f"geometry: {nw} word(s)")
            if match:
                cands = match
        # Printed form: prefer a reading that kept diacritics (e.g. Ñ), else the most confident.
        conf_of = {norm_name(v["text"]): v["conf"] for v in vs}
        printed = max(cands, key=lambda c: (fold(c) != c, conf_of.get(c, 0)))
        if self.p("fix_spaces") and geo and nw != len(printed.split()):
            fixed = insert_spaces(printed, geo)
            ctx["middle_spacing_uncertain"] = True
            if fixed and len(fixed.split()) == nw:
                notes.append(f"spacing from geometry: {printed!r} -> {fixed!r} (caps tier at B)")
                printed = fixed
            else:
                notes.append(f"spacing disagrees with geometry ({nw} words), caps tier at B")
        if self.p("restore_enye") and "Ñ" not in printed:
            printed, n_fix = restore_enye(printed, geo)
            if n_fix:
                notes.append(f"tilde mark found: restored {n_fix} Ñ (caps tier at B)")
                ctx["middle_enye_restored"] = True
        conf = sum(v["conf"] for v in vs) / total * max(v["conf"] for v in vs)
        glare = self.glare_near(ctx, mid["box"])
        notes.append(f"glare near field {glare:.1%}")
        if glare > self.p("glare_max_share"):
            ctx.reasons.append(f"reread: glare over/next to the middle-name field ({glare:.1%})")
            ctx["middle_glare"] = True
        ctx["middle_read"] = {"printed": printed, "folded": fold(printed).replace(" ", ""),
                              "conf": float(conf), "agree": f"{len(vs)}/{len(votes)}"}
        notes.append(f"vote: {printed} ({len(vs)}/{len(votes)}), conf {conf:.3f}")
        return notes
