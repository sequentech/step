# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Inline MVP OCR pipeline (fallback when `viz_ocr` is not importable).

Interface: run(image_bytes: bytes, config: dict) -> dict
"""
from __future__ import annotations

import base64
import difflib
import re
import time

import cv2
import numpy as np

_ENGINE = None


def _engine():
    """RapidOCR callable returning [(box, text, score)]. Python <=3.12: rapidocr-onnxruntime;
    3.13+: rapidocr (v3, models also bundled in the wheel) + onnxruntime."""
    global _ENGINE
    if _ENGINE is None:
        try:
            from rapidocr_onnxruntime import RapidOCR

            eng = RapidOCR()

            def call(img, use_cls=True, text_score=0.5):
                res, _ = eng(img, use_cls=use_cls, text_score=text_score)
                return res or []
        except ImportError:
            from rapidocr import RapidOCR

            eng = RapidOCR()

            def call(img, use_cls=True, text_score=0.5):
                out = eng(img, use_cls=use_cls, text_score=text_score)
                if out.boxes is None:
                    return []
                return [(b.tolist(), t, float(sc)) for b, t, sc in zip(out.boxes, out.txts, out.scores)]
        _ENGINE = call
    return _ENGINE


def _png_b64(img) -> str:
    ok, buf = cv2.imencode(".png", img)
    return base64.b64encode(buf.tobytes()).decode() if ok else ""


def _thumb(img, max_side=1200):
    h, w = img.shape[:2]
    s = max_side / max(h, w)
    return cv2.resize(img, (int(w * s), int(h * s))) if s < 1 else img


# ---------------------------------------------------------------- MRZ (TD3)
_W = (7, 3, 1)


def _cval(c: str) -> int:
    if c.isdigit():
        return int(c)
    if "A" <= c <= "Z":
        return ord(c) - 55
    return 0


def check_digit(s: str) -> str:
    return str(sum(_cval(c) * _W[i % 3] for i, c in enumerate(s)) % 10)


_MRZ_CHARS = re.compile(r"[^A-Z0-9<]")


def _norm_mrz(t: str) -> str:
    t = t.upper().replace(" ", "").replace("«", "<<").replace("‹", "<")
    t = t.replace("(", "<").replace("[", "<").replace("{", "<")
    return _MRZ_CHARS.sub("<", t)


def _mrz_like(t: str) -> bool:
    n = _norm_mrz(t)
    return len(n) >= 28 and (n.count("<") >= 2 or sum(c.isdigit() for c in n) >= 10)


def _fix_digits(s: str) -> str:
    return s.translate(str.maketrans({"O": "0", "Q": "0", "D": "0", "I": "1", "L": "1",
                                      "Z": "2", "S": "5", "B": "8", "G": "6"}))


def parse_td3(l1: str, l2: str) -> dict:
    l1 = (l1 + "<" * 44)[:44]
    l2 = (l2 + "<" * 44)[:44]
    names = l1[5:44]
    sur, _, giv = names.partition("<<")
    surname = sur.replace("<", " ").strip()
    given = re.sub(r"<+", " ", giv).strip()
    doc, doc_cd = l2[0:9], l2[9]
    dob, dob_cd = _fix_digits(l2[13:19]), _fix_digits(l2[19])
    exp, exp_cd = _fix_digits(l2[21:27]), _fix_digits(l2[27])
    pn, pn_cd = l2[28:42], _fix_digits(l2[42])
    final_cd = _fix_digits(l2[43])
    composite = l2[0:10] + l2[13:20] + l2[21:43]
    composite = composite[:10] + _fix_digits(composite[10:17]) + _fix_digits(composite[17:24]) + composite[24:]
    pn_ok = pn_cd == check_digit(pn) or (pn.strip("<") == "" and pn_cd in "<0")
    return {
        "line1": l1,
        "line2": l2,
        "document_type": l1[0:2].replace("<", ""),
        "issuing_state": l1[2:5],
        "surname": surname,
        "given_names": given,
        "document_number": doc.replace("<", ""),
        "nationality": l2[10:13],
        "date_of_birth": dob,
        "sex": l2[20],
        "expiry_date": exp,
        "personal_number": pn.replace("<", ""),
        "check_digits_ok": {
            "document_number": doc_cd == check_digit(doc),
            "date_of_birth": dob_cd == check_digit(dob),
            "expiry_date": exp_cd == check_digit(exp),
            "personal_number": bool(pn_ok),
            "final": final_cd == check_digit(composite),
        },
    }


# ---------------------------------------------------------------- helpers
def _norm_text(t: str) -> str:
    return " ".join(re.sub(r"[^a-z ]", " ", t.lower()).split())


def _is_label(t: str, labels) -> bool:
    """Label lines: contain a configured label (space-insensitive; short labels as whole words) or a '/'
    between letters (bilingual "Apelyido/Surname" style)."""
    n = _norm_text(t)
    if not n:
        return True
    words, flat = n.split(), n.replace(" ", "")
    for lab in labels:
        if len(lab) <= 4:
            if lab in words:
                return True
        elif lab.replace(" ", "") in flat:
            return True
    return bool(re.search(r"[A-Za-z]\s*/\s*[A-Za-z]", t))


def _ratio(a: str, b: str) -> float:
    return difflib.SequenceMatcher(None, _norm_text(a).replace(" ", ""), _norm_text(b).replace(" ", "")).ratio()


def _bbox(box):
    xs = [p[0] for p in box]
    ys = [p[1] for p in box]
    return min(xs), min(ys), max(xs), max(ys)


_LABEL_KINDS = {
    "surname": ("surname", "apelyido", "apellidos"),
    "given": ("given name", "givenname", "mga pangalan", "mgapangalan", "nombre", "prenom"),
    "middle": ("middle name", "middlename", "panggitnang", "panggitna"),
    "nationality": ("nationality", "nasyonalidad", "nacionalidad"),
    "dob": ("date of birth", "dateofbirth", "kapanganakan", "fecha de nac"),
    "sex": ("sex", "kasarian", "sexo"),
}
_KIND_ORDER = ("middle", "given", "surname", "nationality", "dob", "sex")

# Values that are never a middle name
_NATIONALITY_WORDS = {
    "filipino", "filipina", "pilipino", "pilipina", "philippine", "philippines", "espanola", "espanol",
    "spanish", "esp", "phl", "phi", "american", "usa", "british", "gbr",
}
_MONTHS = ("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
           "ene", "abr", "ago", "dic", "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio",
           "agosto", "septiembre", "octubre", "noviembre", "diciembre")
_SEX_MARKERS = {"m", "f", "x", "male", "female", "lalaki", "babae", "mf", "hm", "h"}


def _label_kind(t: str):
    n = _norm_text(t.replace("Ñ", "N").replace("ñ", "n"))
    words = n.split()
    for kind in _KIND_ORDER:  # middle first: "Panggitnang Apelyido" contains "apelyido"
        for k in _LABEL_KINDS[kind]:
            if (k in words) if len(k) <= 4 else (k.replace(" ", "") in n.replace(" ", "")):
                return kind
    return None


def _reject_middle(text: str, others, thr: float):
    """Reason a line can't be a middle name, or None."""
    t = text.strip()
    n = _norm_text(t.replace("Ñ", "N").replace("ñ", "n"))
    if not n:
        return "empty"
    if re.search(r"\d", t):
        return "contains digits"
    if n.replace(" ", "") in _NATIONALITY_WORDS or any(w in _NATIONALITY_WORDS for w in n.split()):
        return "nationality word"
    if n in _SEX_MARKERS or (len(n.replace(" ", "")) <= 1):
        return "sex marker / single letter"
    if any(w in _MONTHS for w in n.split()):
        return "date"
    for o in others:
        if o and _ratio(t, o) >= thr:
            return f"equals another name ({o!r})"
    return None


def _geom(ln):
    """(left_x, center_y, text_height) from the quad, robust to small rotations (bbox is not)."""
    (x0, y0), (x1, y1), (x2, y2), (x3, y3) = ln["box"]
    h = max(((x3 - x0) ** 2 + (y3 - y0) ** 2) ** 0.5, ((x2 - x1) ** 2 + (y2 - y1) ** 2) ** 0.5, 1.0)
    return (x0 + x3) / 2, (y0 + y1 + y2 + y3) / 4, h


def _same_column(a, b, h):
    w = abs(a["box"][1][0] - a["box"][0][0]) + 1
    return abs(_geom(a)[0] - _geom(b)[0]) <= max(3 * h, 0.15 * w)


def _below(anchor, cands, max_rows=8):
    """Lines below `anchor` in its column (left-aligned), nearest first."""
    ax, ay, ah = _geom(anchor)
    out = []
    for ln in cands:
        if ln is anchor:
            continue
        x, y, h = _geom(ln)
        if y <= ay + 0.5 * min(ah, h) or y - ay > max_rows * max(ah, h) or not _same_column(anchor, ln, max(ah, h)):
            continue
        out.append((y, ln))
    return [ln for _, ln in sorted(out, key=lambda t: t[0])]


def viz_labels(lines, cfg):
    """{kind: (label_line, value_line_or_None)}; value = line directly below the label in its column
    (None when the next line there is another label or nothing)."""
    labels = [s.lower() for s in cfg.get("labels", [])]
    viz = [o for o in lines if not o.get("_mrz")]
    out = {}
    for ln in viz:
        if not _is_label(ln["text"], labels):
            continue
        kind = _label_kind(ln["text"])
        if not kind or kind in out:
            continue
        nxt = _below(ln, viz, max_rows=3)
        out[kind] = (ln, nxt[0] if nxt and not _is_label(nxt[0]["text"], labels) else None)
    return out


def viz_label_values(lines, cfg):
    return {k: v for k, (_, v) in viz_labels(lines, cfg).items() if v is not None}


def guess_middle_name(lines, surname, given, cfg, issuer=None):
    """Middle name from the VIZ. Returns (value, line, notes, by_label, present, status).

    - MRZ issuer known and != PHL: not applicable (value None, present False).
    - PHL / unknown: the value under the "Middle name" label; or, without that label, the
      template slot (first line below the given-names value). Candidates that are labels,
      nationality words, dates, sex markers, contain digits or repeat the other names are
      rejected. Label present but no acceptable value: present False.
    """
    labels = [s.lower() for s in cfg.get("labels", [])]
    thr = float(cfg.get("name_match_ratio", 0.75))
    notes = []
    labs = viz_labels(lines, cfg)
    by_label = {k: v for k, (_, v) in labs.items() if v is not None}
    notes.append("labels: " + ", ".join(f"{k}={(v['text'] if v else None)!r}" for k, (_, v) in labs.items()))
    if issuer and sum(a == b for a, b in zip(issuer, "PHL")) < 2:  # tolerate one misread letter
        notes.append(f"MRZ issuing state {issuer}: middle name not applicable")
        return None, None, notes, by_label, False, "not applicable"
    others = [surname, given] + [v["text"] for k, v in by_label.items() if k in ("surname", "given")]
    cands = [ln for ln in lines if not ln.get("_mrz")]
    names = [ln for ln in cands if not _is_label(ln["text"], labels) and not re.search(r"\d", ln["text"])]

    # 1. middle-name label present
    if "middle" in labs:
        lab_ln, _ = labs["middle"]
        nxt = _below(lab_ln, cands, max_rows=3)
        if not nxt or _is_label(nxt[0]["text"], labels):
            notes.append(f"middle label {lab_ln['text']!r} has no value below it")
            return None, None, notes, by_label, False, "label present, no value"
        why = _reject_middle(nxt[0]["text"], others, thr)
        if why:
            notes.append(f"value under middle label rejected: {nxt[0]['text']!r} ({why})")
            return None, None, notes, by_label, False, f"label present, value rejected ({why})"
        notes.append(f"middle = value under label {lab_ln['text']!r}: {nxt[0]['text']!r}")
        return nxt[0]["text"].strip(), nxt[0], notes, by_label, True, "found under label"

    # 2. template slot: first line below the given-names value (MRZ fuzzy match or label)
    def best(target, after=None):
        if not target:
            return None, 0.0
        pool = [ln for ln in names if after is None or _bbox(ln["box"])[1] > _bbox(after["box"])[1]]
        scored = sorted(((_ratio(ln["text"], target), ln) for ln in pool), key=lambda x: -x[0])
        if not scored:
            return None, 0.0
        return (scored[0][1] if scored[0][0] >= thr else None), scored[0][0]

    sur_ln, sr = best(surname)
    giv_ln, gr = best(given, after=sur_ln)
    notes.append(f"MRZ surname {surname!r} ~ {sur_ln['text'] if sur_ln else None!r} r={sr:.2f}")
    notes.append(f"MRZ given {given!r} ~ {giv_ln['text'] if giv_ln else None!r} r={gr:.2f}")
    if giv_ln is None and "given" in by_label:
        giv_ln = by_label["given"]
    if giv_ln is None:
        notes.append("no given-names anchor; middle name unknown")
        return None, None, notes, by_label, None, "unknown (no anchor)"
    used = {id(x) for x in (sur_ln, giv_ln) if x}
    for ln in _below(giv_ln, cands, max_rows=4):
        if id(ln) in used:
            continue
        if _is_label(ln["text"], labels):
            kind = _label_kind(ln["text"])
            notes.append(f"next line below given names is a label ({kind or ln['text']!r}); no middle name slot")
            return None, None, notes, by_label, False, "no middle-name field"
        why = _reject_middle(ln["text"], others, thr)
        if why:
            notes.append(f"template slot rejected: {ln['text']!r} ({why})")
            return None, None, notes, by_label, False, f"template slot rejected ({why})"
        notes.append(f"middle = template slot below {giv_ln['text']!r}: {ln['text']!r}")
        return ln["text"].strip(), ln, notes, by_label, True, "template slot"
    notes.append("nothing below given names")
    return None, None, notes, by_label, False, "not found"


# ---------------------------------------------------------------- run
def run(image_bytes: bytes, config: dict) -> dict:
    cfg = config or {}
    stages = []
    t0 = time.perf_counter()

    arr = np.frombuffer(image_bytes, np.uint8)
    img = cv2.imdecode(arr, cv2.IMREAD_COLOR)
    if img is None:
        raise ValueError("could not decode image")
    h0, w0 = img.shape[:2]
    max_side = int(cfg.get("max_side", 2000) or 0)
    scale = 1.0
    if max_side and max(h0, w0) > max_side:
        scale = max_side / max(h0, w0)
        img = cv2.resize(img, (int(w0 * scale), int(h0 * scale)), interpolation=cv2.INTER_AREA)
    stages.append({"id": "decode", "ms": round((time.perf_counter() - t0) * 1000, 1),
                   "notes": [f"input {w0}x{h0}, working {img.shape[1]}x{img.shape[0]} (scale {scale:.3f})"],
                   "images": {"input": _png_b64(_thumb(img))}})

    t = time.perf_counter()
    ocr_opts = cfg.get("ocr", {}) or {}
    min_conf = float(cfg.get("min_conf", 0.3))

    def ocr(im):
        res = _engine()(im, use_cls=bool(ocr_opts.get("use_cls", True)),
                        text_score=float(ocr_opts.get("text_score", 0.5)))
        out = []
        for box, text, conf in res:
            conf = float(conf)
            if conf >= min_conf:
                out.append({"text": text, "conf": round(conf, 3),
                            "box": [[round(float(x), 1), round(float(y), 1)] for x, y in box]})
        out.sort(key=lambda ln: (_bbox(ln["box"])[1], _bbox(ln["box"])[0]))
        return out

    lines = ocr(img)
    ocr_notes = [f"{len(lines)} lines (min_conf {min_conf})"]
    def score(ls):
        m = [ln for ln in ls if _mrz_like(ln["text"])]
        if len(m) < 2:
            return 0
        m.sort(key=lambda ln: _bbox(ln["box"])[1])
        return sum(parse_td3(_norm_mrz(m[-2]["text"]), _norm_mrz(m[-1]["text"]))["check_digits_ok"].values())

    best = score(lines)
    ocr_notes.append(f"upright MRZ check digits ok: {best}/5")
    if cfg.get("try_rotations", True) and best < 3:
        for code, name in ((cv2.ROTATE_90_CLOCKWISE, "90cw"), (cv2.ROTATE_180, "180"),
                           (cv2.ROTATE_90_COUNTERCLOCKWISE, "90ccw")):
            rimg = cv2.rotate(img, code)
            rl = ocr(rimg)
            n = score(rl)
            ocr_notes.append(f"rotated {name}: {len(rl)} lines, MRZ check digits ok {n}/5")
            if n > best:
                img, lines, best = rimg, rl, n
            if n >= 3:
                break
    stages.append({"id": "ocr", "ms": round((time.perf_counter() - t) * 1000, 1),
                   "notes": ocr_notes, "images": {}})

    # MRZ
    t = time.perf_counter()
    mrz_lines = [ln for ln in lines if _mrz_like(ln["text"])]
    mrz_lines.sort(key=lambda ln: _bbox(ln["box"])[1])
    mrz = None
    mrz_raw = ("", "")
    notes = [f"{len(mrz_lines)} MRZ-like lines"]
    if len(mrz_lines) >= 2:
        a, b = mrz_lines[-2], mrz_lines[-1]
        a["_mrz"] = b["_mrz"] = True
        l1, l2 = _norm_mrz(a["text"]), _norm_mrz(b["text"])
        notes += [f"L1 {l1}", f"L2 {l2}"]
        mrz = parse_td3(l1, l2)
        mrz_raw = (l1, l2)
    mrz_imgs = {}
    if mrz_lines:
        pts = np.array([p for ln in mrz_lines[-2:] for p in ln["box"]], dtype=np.float32)
        x, y, w, hh = cv2.boundingRect(pts)
        pad = int(hh * 0.15) + 4
        crop = img[max(0, y - pad):y + hh + pad, max(0, x - pad):x + w + pad]
        if crop.size:
            mrz_imgs["mrz_crop"] = _png_b64(crop)
    stages.append({"id": "mrz", "ms": round((time.perf_counter() - t) * 1000, 1), "notes": notes, "images": mrz_imgs})

    # VIZ fields
    t = time.perf_counter()
    surname = mrz["surname"] if mrz else ""
    given = mrz["given_names"] if mrz else ""
    issuer = mrz["issuing_state"] if mrz else None
    middle, mid_ln, mnotes, by_label, present, mstatus = guess_middle_name(lines, surname, given, cfg, issuer)
    if mrz and len(mrz_raw[0]) != 44:
        mnotes.insert(0, f"WARNING MRZ line 1 OCR length {len(mrz_raw[0])} != 44 (no check digit covers names)")
    crops = {}
    if mid_ln is not None:
        x0, y0, x1, y1 = (int(v) for v in _bbox(mid_ln["box"]))
        c = img[max(0, y0 - 4):y1 + 4, max(0, x0 - 4):x1 + 4]
        if c.size:
            crops["middle_crop"] = _png_b64(c)
    stages.append({"id": "viz_fields", "ms": round((time.perf_counter() - t) * 1000, 1), "notes": mnotes,
                   "images": crops})

    # overlay
    ov = img.copy()
    for ln in lines:
        color = (0, 0, 255) if ln.get("_mrz") else (0, 200, 0)
        if ln is mid_ln:
            color = (255, 0, 255)
        cv2.polylines(ov, [np.array(ln["box"], dtype=np.int32)], True, color, 2)
    stages.append({"id": "overlay", "ms": 0, "notes": ["green=VIZ line, red=MRZ, magenta=middle name"],
                   "images": {"overlay": _png_b64(_thumb(ov, 1600))}})

    ok = mrz and all(mrz["check_digits_ok"].values())
    tier = ("mrz_ok+middle" if ok and middle else "mrz_ok+no_middle" if ok and present is False
            else "mrz_ok" if ok else "mrz_partial" if mrz else "ocr_only")
    for ln in lines:
        ln.pop("_mrz", None)
    return {
        "pipeline": "inline-mvp",
        "stages": stages,
        "mrz": mrz,
        "lines": lines,
        "fields": {
            "surname": surname or None,
            "given_names": given or None,
            "middle_name": middle,
            "middle_name_present": present,
            "middle_name_status": mstatus,
            "issuing_state": issuer,
            "date_of_birth": mrz["date_of_birth"] if mrz else None,
            "document_number": mrz["document_number"] if mrz else None,
        },
        "viz": {k: v["text"] for k, v in by_label.items()},
        "tier": tier,
        "image": {"w": w0, "h": h0},
        "total_ms": round((time.perf_counter() - t0) * 1000, 1),
    }
