# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Anchor VIZ lines to the MRZ names and decide the middle-name line, with guards.

Decision (``ctx["middle"]``):

* issuing state not PHL           -> present False, source not_applicable_non_PHL
* PHL, label found, valid value    -> present True,  source label
* PHL, label found, nothing under  -> present False, source label_empty (valid: no middle name)
* PHL, label found, rejected/ink   -> present None,  uncertain (tier C)
* PHL, no label, value at template -> present True,  source anchor_template
* PHL, otherwise                   -> present None,  uncertain (tier C)
"""

from __future__ import annotations

import re

import cv2
import numpy as np
from rapidfuzz import fuzz
from rapidfuzz.distance import Levenshtein

from ..text import fold, norm_name
from .base import Stage

LABEL_PATTERNS = {
    "middle_name": re.compile(r"MIDDLE|PANGGITNA|GITNANG", re.I),
    "given_names": re.compile(r"GIVEN|PANGALAN|\bNOMBRE", re.I),
    "surname": re.compile(r"SURNAME|APELYIDO|APELLIDO", re.I),
    "other": re.compile(r"PETSA|DATE|SEX|KASARIAN|NATIONAL|NASYONAL|PLACE|LUGAR|ISSU|AUTHORIT|"
                        r"MAYKAPANGYARIHAN|VALID|BISA|PASSPORT|PASAPORTE|TYPE|CODE|KODIGO|"
                        r"\bURI\b|FECHA|LUGAR|SEXO|NACIONALIDAD|AUTORIDAD|EXPED|CADUC|DOMICIL", re.I),
}
LOWER = re.compile(r"[a-z]")
ANY_LABEL = re.compile(r"/|NAME", re.I)

# Values that are never a middle name (folded, upper case).
NATIONALITY_WORDS = {
    "FILIPINO", "FILIPINA", "PILIPINO", "PILIPINA", "PHILIPPINE", "PHILIPPINES", "PILIPINAS",
    "ESPANOLA", "ESPANOL", "SPANISH", "SPAIN", "ESPANA", "AMERICAN", "UNITED STATES",
    "BRITISH", "BRITISH CITIZEN", "CANADIAN", "AUSTRALIAN", "JAPANESE", "CHINESE", "KOREAN",
    "INDIAN", "GERMAN", "DEUTSCH", "FRENCH", "FRANCAISE", "FRANCAIS", "ITALIAN", "ITALIANA",
    "PORTUGUESE", "PORTUGUESA", "MEXICAN", "MEXICANA", "INDONESIAN", "MALAYSIAN", "SINGAPOREAN",
    "THAI", "VIETNAMESE", "SAUDI", "EMIRATI", "DUTCH", "NEDERLANDSE", "SWISS", "IRISH",
    "NEW ZEALANDER", "TAIWANESE", "ARGENTINA", "ARGENTINE", "COLOMBIANA", "COLOMBIAN",
    "PERUANA", "VENEZOLANA", "CHILENA", "CUBANA", "BRASILEIRA", "BRAZILIAN",
}
ISO3_NATIONALITY = {
    "PHL": {"FILIPINO", "FILIPINA", "PILIPINO", "PHILIPPINE"},
    "ESP": {"ESPANOLA", "ESPANOL", "SPANISH"}, "USA": {"AMERICAN", "UNITED STATES"},
    "GBR": {"BRITISH", "BRITISH CITIZEN"}, "CAN": {"CANADIAN"}, "AUS": {"AUSTRALIAN"},
    "JPN": {"JAPANESE"}, "CHN": {"CHINESE"}, "KOR": {"KOREAN"}, "IND": {"INDIAN"},
    "D": {"GERMAN", "DEUTSCH"}, "DEU": {"GERMAN", "DEUTSCH"}, "FRA": {"FRANCAISE", "FRENCH"},
    "ITA": {"ITALIANA", "ITALIAN"}, "PRT": {"PORTUGUESA", "PORTUGUESE"},
    "MEX": {"MEXICANA", "MEXICAN"},
}
SEX_WORDS = {"M", "F", "X", "MALE", "FEMALE", "LALAKI", "BABAE", "M F", "F M"}
MONTHS = re.compile(r"\b(JAN|FEB|MAR|APR|MAY|JUN|JUL|AUG|SEP|SEPT|OCT|NOV|DEC|ENE|ABR|AGO|DIC)\b")


def label_kind(text: str) -> str | None:
    for k in ("middle_name", "given_names", "surname"):  # middle first: it also says APELYIDO
        if LABEL_PATTERNS[k].search(text):
            return k
    if LABEL_PATTERNS["other"].search(text):
        return "other"
    return None


def is_label(text: str) -> bool:
    return bool(LOWER.search(text) or ANY_LABEL.search(text)) or label_kind(text) is not None


def is_value(text: str) -> bool:
    t = norm_name(text)
    return bool(t) and not is_label(text) and sum(c.isalpha() for c in t) >= 2 \
        and not any(c.isdigit() for c in text)


def _dist(ocr_text: str, mrz_name: str) -> int:
    """Edit distance on folded letters; spaces ignored (word gaps are checked by geometry)."""
    return Levenshtein.distance(fold(norm_name(ocr_text)).replace(" ", ""), mrz_name.replace(" ", ""))


def is_phl(mrz: dict) -> bool | None:
    """True/False from the MRZ issuing state; None when the MRZ was not read."""
    st = (mrz.get("issuing_state") or "").replace("<", "")
    nat = (mrz.get("nationality") or "").replace("<", "")
    if not mrz.get("raw_lines") or not st:
        return None
    if st == "PHL":
        return True
    # one OCR slip in the issuing state and at most one in the nationality (e.g. PHI / 9HL):
    # no other ISO 3166 code is that close to PHL in both fields
    if Levenshtein.distance(st, "PHL") <= 1 and Levenshtein.distance(nat, "PHL") <= 1:
        return True
    # Never call a passport non-PH on an unverified read: with every check digit failing the
    # codes are as unreliable as the rest (soft hi-res frames now yield such reads instead of
    # none), so apply the PH rules as when the MRZ is not read.
    ok = mrz.get("check_digits_ok")
    if isinstance(ok, dict) and ok and not any(ok.values()):
        return None
    # Line 2 says PHL but line 1 is misaligned (a dropped/merged leading character leaves
    # '<' or digits where the issuing state belongs): trust line 2.
    l1 = ((mrz.get("raw_lines") or [""])[0] or "")
    if nat == "PHL" and (not re.fullmatch(r"[A-Z]{3}", (mrz.get("issuing_state") or ""))
                         or not l1.startswith("P<")):
        return True
    return False


class Anchor(Stage):
    defaults = {"min_score": 60, "column_tol_mm": 5.0, "max_gap_mm": 12.0,
                "label_value_gap_mm": 4.0,
                # PH layout template: middle-name value line, canonical page mm (calibrate on
                # real pages). Used only when the label itself is not detected.
                "template_middle_mm": [38.0, 38.0], "template_tol_mm": [5.0, 3.0],
                # Middle-name line relative to the anchored given-names line (dx, dy), mm.
                # Robust to keystone / page curl, which shift the value column by up to ~10 mm
                # in the MRZ-similarity frame while the row pitch stays ~7.2 mm.
                "template_from_given_mm": [0.0, 7.3], "template_from_given_tol_mm": [3.0, 2.0],
                # Lines this far down the canonical page are the MRZ, never a VIZ name.
                "viz_max_y_mm": 68.0,
                "ink_dark_max": 110, "ink_min_glyph_mm": 1.2}

    # ------------------------------------------------------------------ helpers
    def _best(self, lines, target):
        best, score = None, 0.0
        for ln in lines:
            if not is_value(ln["text"]):
                continue
            sc = fuzz.ratio(fold(norm_name(ln["text"])), target)
            if sc > score:
                best, score = ln, sc
        return (best, score) if score >= self.p("min_score") else (None, score)

    def _below(self, lines, ref, ppm, need_value=True, max_gap_mm=None):
        rx, ry, rw, rh = ref["box"]
        gap = (max_gap_mm or self.p("max_gap_mm")) * ppm
        out = None
        for ln in lines:
            if ln is ref:
                continue
            x, y, w, h = ln["box"]
            if y <= ry + 0.5 * rh or y - (ry + rh) > gap:
                continue
            if abs(x - rx) > self.p("column_tol_mm") * ppm:
                continue
            if need_value and not is_value(ln["text"]):
                continue
            if out is None or y < out["box"][1]:
                out = ln
        return out

    def _owned_values(self, lines, ppm):
        """Value lines sitting right under a non-middle label (DOB, place, authority...)."""
        owned = set()
        for ln in lines:
            k = label_kind(ln["text"])
            if k in (None, "middle_name"):
                continue
            v = self._below(lines, ln, ppm, need_value=False,
                            max_gap_mm=self.p("label_value_gap_mm"))
            if v is not None and label_kind(v["text"]) is None:
                owned.add(id(v))
        return owned

    def _reject_reason(self, ln, mrz, owned, check_nationality=True):
        """Why a candidate cannot be the middle name (None = acceptable).

        Nationality words are only rejected for template-anchored candidates: directly
        under the "Middle name" label, ESPAÑOL is a real Filipino surname, not a
        nationality.
        """
        t = ln["text"]
        f = fold(norm_name(t))
        if label_kind(t) is not None or is_label(t):
            return "is label text"
        if any(c.isdigit() for c in t):
            return "contains digits"
        if MONTHS.search(f):
            return "looks like a date"
        if f in SEX_WORDS or len(f.replace(" ", "")) < 2:
            return "sex marker / too short"
        nat_words = set(NATIONALITY_WORDS) | ISO3_NATIONALITY.get(mrz.get("nationality", ""), set())
        if check_nationality and (f in nat_words or f == mrz.get("nationality")
                                  or f == mrz.get("issuing_state")):
            return "nationality word"
        for k in ("surname", "given_names"):
            if mrz.get(k) and f.replace(" ", "") == mrz[k].replace(" ", ""):
                return f"equals the {k}"
        if id(ln) in owned:
            return "value of another field (date, place, authority...)"
        return None

    def _ink_under(self, ctx, label, ppm, lines):
        """Text-like ink between the middle label and the next row (empty-field check)."""
        page = ctx["page"]
        x, y, w, h = label["box"]
        y0 = int(y + h + 0.2 * ppm)
        nxt = [ln["box"][1] for ln in lines if ln["box"][1] > y + h
               and abs(ln["box"][0] - x) <= self.p("column_tol_mm") * ppm
               and label_kind(ln["text"]) is not None]
        y1 = int(min(min(nxt) if nxt else y + h + 6 * ppm, y + h + 6 * ppm))
        x0, x1 = int(max(0, x - ppm)), int(min(page.shape[1], x + w))
        if y1 <= y0 or x1 <= x0:
            return 0
        g = cv2.cvtColor(page[y0:y1, x0:x1], cv2.COLOR_BGR2GRAY)
        dark = (g < self.p("ink_dark_max")).astype(np.uint8)
        n, _, st, _ = cv2.connectedComponentsWithStats(dark, 8)
        min_h = self.p("ink_min_glyph_mm") * ppm
        return int(sum(1 for i in range(1, n) if st[i][3] >= min_h))

    def _at_template(self, ctx, ln, ppm, ref=None):
        """Is ``ln`` where the middle-name value belongs? Relative to the given-names line
        ``ref`` when there is one, else at the absolute page position."""
        pad = ctx.get("page_pad", 0.0)
        x, y, w, h = ln["box"]
        xm, ym = (x - pad) / ppm, (y + h / 2 - pad) / ppm
        if ref is not None:
            rx, ry, rw, rh = ref["box"]
            dx, dy = (x - rx) / ppm, (y + h / 2 - ry - rh / 2) / ppm
            (ex, ey), (tx, ty) = self.p("template_from_given_mm"), self.p("template_from_given_tol_mm")
            return abs(dx - ex) <= tx and abs(dy - ey) <= ty, (round(dx, 1), round(dy, 1))
        (ex, ey), (tx, ty) = self.p("template_middle_mm"), self.p("template_tol_mm")
        return abs(xm - ex) <= tx and abs(ym - ey) <= ty, (round(xm, 1), round(ym, 1))

    def _viz(self, ctx, lines, ppm):
        """Lines above the MRZ (the page OCR also reads the MRZ itself)."""
        pad = ctx.get("page_pad", 0.0)
        ymax = self.p("viz_max_y_mm")
        return [ln for ln in lines if (ln["box"][1] + ln["box"][3] / 2 - pad) / ppm < ymax]

    def _name_pair(self, lines, mrz, ppm):
        """Surname / given-names lines when MRZ line 1 could not be split (the '<<' between
        surname and given names misread as K<, <C, a single <...): the value line pair, one
        under the other, whose letters are a run of the MRZ name field."""
        l1 = (mrz.get("raw_lines") or [""])[0]
        field = re.sub(r"[^A-Z]", "", l1[5:])
        if len(field) < 4:
            return None, None, 0.0
        best = (None, None, 0.0)
        for a in lines:
            if not is_value(a["text"]):
                continue
            fa = fold(norm_name(a["text"])).replace(" ", "")
            # the surname starts the name field
            if len(fa) < 2 or fuzz.ratio(fa, field[:len(fa)]) < 80:
                continue
            b = self._below(lines, a, ppm, need_value=True)
            if b is None:
                continue
            fb = fold(norm_name(b["text"])).replace(" ", "")
            sc = fuzz.partial_ratio(fa + fb, field)
            if sc > best[2]:
                best = (a, b, sc)
        return best if best[2] >= self.p("min_score") + 25 else (None, None, best[2])

    # ---------------------------------------------------------------------- run
    def run(self, ctx):
        mrz = ctx.get("mrz") or {}
        ppm = ctx["page_ppm"]
        lines = self._viz(ctx, ctx.get("lines", []), ppm)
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
        anchors = {"surname": sur, "given_names": giv, "middle_name": None, "middle_source": None}
        ctx["anchors"] = anchors

        def decide(present, source, line=None, why=""):
            ctx["middle"] = {"present": present, "source": source, "why": why}
            anchors["middle_name"], anchors["middle_source"] = line, source
            notes.append(f"middle: present={present} source={source} {why}".rstrip())
            if present is None:
                ctx.reasons.append(f"anchor: middle name uncertain ({why})")
            return notes

        phl = is_phl(mrz)
        if phl is False:
            return decide(False, "not_applicable_non_PHL",
                          why=f"issuing state {mrz.get('issuing_state')!r}")
        if phl is None:
            notes.append("issuing state unknown (MRZ not read): PHL rules applied")

        owned = self._owned_values(lines, ppm)
        label = next((ln for ln in lines if label_kind(ln["text"]) == "middle_name"), None)
        if label is not None:
            notes.append(f"middle label: {label['text']!r}")
            cand = self._below(lines, label, ppm, need_value=False,
                               max_gap_mm=self.p("label_value_gap_mm"))
            if cand is not None and label_kind(cand["text"]) is None:
                why = self._reject_reason(cand, mrz, owned, check_nationality=False)
                if why is None:
                    return decide(True, "label", cand, f"{cand['text']!r}")
                notes.append(f"rejected {cand['text']!r}: {why}")
            ink = self._ink_under(ctx, label, ppm, lines)
            notes.append(f"ink components under label: {ink}")
            if ink >= 2:
                return decide(None, "uncertain", why="text under the label but no valid value")
            return decide(False, "label_empty", why="label present, field empty")

        # No label: the line under the given names, only at the PH template position.
        if giv is None:
            # MRZ line 1 unsplit (no given names): find the name lines from the VIZ itself.
            a, b, sc = self._name_pair(lines, mrz, ppm)
            if b is not None:
                giv = b
                notes.append(f"given names line from VIZ name pair: {b['text']!r} "
                             f"(MRZ line 1 unsplit, score {sc:.0f})")
                if anchors["surname"] is None:
                    anchors["surname"] = a
                anchors["given_names"] = b
        if giv is not None:
            cand = self._below(lines, giv, ppm, need_value=True)
            if cand is not None:
                why = self._reject_reason(cand, mrz, owned)
                ok, pos = self._at_template(ctx, cand, ppm, ref=giv)
                if why is None and ok:
                    return decide(True, "anchor_template", cand,
                                  f"{cand['text']!r} at {pos} mm from the given names")
                return decide(None, "uncertain",
                              why=f"no label; {cand['text']!r} rejected: "
                                  f"{why or f'off template {pos} mm from the given names'}")
        return decide(None, "uncertain", why="no middle-name label and no anchored candidate")
