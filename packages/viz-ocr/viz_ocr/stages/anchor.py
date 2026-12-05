# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Anchor VIZ lines to the MRZ names, then take the middle-name line below."""

from __future__ import annotations

import re

from rapidfuzz import fuzz
from rapidfuzz.distance import Levenshtein

from ..text import fold, norm_name
from .base import Stage

LABEL_PATTERNS = {
    "middle_name": re.compile(r"MIDDLE|PANGGITNA|GITNANG", re.I),
    "given_names": re.compile(r"GIVEN|PANGALAN", re.I),
    "surname": re.compile(r"SURNAME|APELYIDO|APELLIDO", re.I),
}
LOWER = re.compile(r"[a-z]")
ANY_LABEL = re.compile(r"/|NAME|PETSA|DATE|SEX|KASARIAN|NATIONAL|PLACE|ISSU|VALID|"
                       r"PASSPORT|PASAPORTE|TYPE|CODE|KODIGO|URI\b", re.I)


def label_kind(text: str) -> str | None:
    for k in ("middle_name", "given_names", "surname"):  # middle first: it also says APELYIDO
        if LABEL_PATTERNS[k].search(text):
            return k
    return None


def is_label(text: str) -> bool:
    return bool(LOWER.search(text) or ANY_LABEL.search(text)) or label_kind(text) is not None


def is_value(text: str) -> bool:
    t = norm_name(text)
    return bool(t) and not is_label(text) and sum(c.isalpha() for c in t) >= 2         and sum(c.isdigit() for c in t) == 0


def _dist(ocr_text: str, mrz_name: str) -> int:
    """Edit distance on folded letters; spaces ignored (word gaps are checked by geometry)."""
    return Levenshtein.distance(fold(norm_name(ocr_text)).replace(" ", ""), mrz_name.replace(" ", ""))


class Anchor(Stage):
    defaults = {"min_score": 60, "column_tol_mm": 5.0, "max_gap_mm": 12.0}

    def _best(self, lines, target):
        best, score = None, 0.0
        for ln in lines:
            if not is_value(ln["text"]):
                continue
            sc = fuzz.ratio(fold(norm_name(ln["text"])), target)
            if sc > score:
                best, score = ln, sc
        return (best, score) if score >= self.p("min_score") else (None, score)

    def _below(self, lines, ref, ppm, need_value=True):
        rx, ry, rw, rh = ref["box"]
        out = None
        for ln in lines:
            x, y, w, h = ln["box"]
            if y <= ry + 0.5 * rh or y - (ry + rh) > self.p("max_gap_mm") * ppm:
                continue
            if abs(x - rx) > self.p("column_tol_mm") * ppm:
                continue
            if need_value and not is_value(ln["text"]):
                continue
            if out is None or y < out["box"][1]:
                out = ln
        return out

    def run(self, ctx):
        lines = ctx.get("lines", [])
        mrz = ctx.get("mrz") or {}
        ppm = ctx["page_ppm"]
        notes = []
        sur_t, giv_t = mrz.get("surname", ""), mrz.get("given_names", "")
        sur, sur_sc = self._best(lines, sur_t) if sur_t else (None, 0)
        giv, giv_sc = self._best(lines, giv_t) if giv_t else (None, 0)
        cal = {"surname_distance": None, "given_names_distance": None}
        if sur:
            cal["surname_distance"] = _dist(sur["text"], sur_t)
        if giv:
            cal["given_names_distance"] = _dist(giv["text"], giv_t)
        ctx["calibration"] = cal
        notes.append(f"surname line: {sur and sur['text']!r} score {sur_sc:.0f}")
        notes.append(f"given names line: {giv and giv['text']!r} score {giv_sc:.0f}")

        middle, source = None, None
        if giv:
            cand = self._below(lines, giv, ppm, need_value=False)
            # Skip one label line if the layout puts the label between the values.
            if cand is not None and not is_value(cand["text"]):
                cand = self._below(lines, cand, ppm)
            if cand is not None and is_value(cand["text"]):
                middle, source = cand, "anchor"
        if middle is None:
            lab = next((ln for ln in lines if label_kind(ln["text"]) == "middle_name"), None)
            if lab is not None:
                middle = self._below(lines, lab, ppm)
                source = "label" if middle is not None else None
            notes.append("anchor failed, label fallback " + ("ok" if middle else "failed"))
        if middle is None:
            ctx.reasons.append("anchor: middle-name line not found")
        else:
            notes.append(f"middle line ({source}): {middle['text']!r} conf {middle['conf']:.3f}")
        ctx["anchors"] = {"surname": sur, "given_names": giv, "middle_name": middle,
                          "middle_source": source}
        return notes
