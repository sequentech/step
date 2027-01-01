# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Synthetic Philippine-passport-like data page generator (PIL).

This is NOT a replica of the real document: fonts, colours, security
background and exact field positions are approximations. It produces a
125 x 88 mm page with bilingual labels, the name values, and a valid TD3 MRZ,
then optionally places it on a background with rotation, perspective, blur
and glare. Use it for pipeline tests only.
"""

from __future__ import annotations

import io
import math
import os
import random
import unicodedata
from dataclasses import dataclass, field

import cv2
import numpy as np
from PIL import Image, ImageDraw, ImageFont

from .mrz import build_td3

PAGE_W_MM, PAGE_H_MM = 125.0, 88.0
MRZ_PITCH_MM = 111.76 / 44  # 2.54 mm per character
MRZ_LEFT_MM = 6.6
MRZ_L1_TOP_MM = 72.8
MRZ_L2_TOP_MM = 78.6
MRZ_CHAR_H_MM = 3.0

LABELS = {
    "surname": "Surname / Apelyido",
    "given_names": "Given names / Mga Pangalan",
    "middle_name": "Middle name / Panggitnang Apelyido",
}

PEOPLE = [
    ("DELA CRUZ", "JUAN", "SANTOS"),
    ("PEÑA", "MARIA CLARA", "REYES"),
    ("SANTOS", "JOSE", "PEÑALOSA"),
    ("GARCIA", "ANA MARIE", "DE LEON"),
    ("REYES", "PEDRO", "MAGBANUA"),
    ("BAUTISTA", "LUZ", "NUÑEZ"),
    ("MENDOZA", "RICARDO JR", "VILLANUEVA"),
    ("AQUINO", "CRISTINA", "DIZON"),
    ("CASTILLO", "MARK ANTHONY", "OCAMPO"),
    ("VILLAREAL", "ROSARIO", "CAÑETE"),
]

_FONT_DIRS = [
    "/usr/share/fonts/truetype/dejavu",
    "/usr/share/fonts/dejavu",
    "/usr/share/fonts/TTF",
    "/usr/share/fonts/truetype/liberation",
    "/Library/Fonts",
    "/System/Library/Fonts/Supplemental",
    "/System/Library/Fonts",
]
_FONT_NAMES = {
    "sans": ["DejaVuSans.ttf", "LiberationSans-Regular.ttf", "Arial.ttf", "Helvetica.ttc"],
    "bold": ["DejaVuSans-Bold.ttf", "LiberationSans-Bold.ttf", "Arial Bold.ttf", "Helvetica.ttc"],
    "mono": ["DejaVuSansMono.ttf", "LiberationMono-Regular.ttf", "Courier New.ttf", "Menlo.ttc",
             "Courier.ttc"],
}


def _font(kind: str, px: int) -> ImageFont.ImageFont:
    for d in _FONT_DIRS:
        for n in _FONT_NAMES[kind]:
            p = os.path.join(d, n)
            if os.path.exists(p):
                try:
                    return ImageFont.truetype(p, px)
                except OSError:
                    continue
    return ImageFont.load_default(size=px)  # Pillow >= 10.1


def fold(s: str) -> str:
    return "".join(c for c in unicodedata.normalize("NFD", s) if not unicodedata.combining(c))


@dataclass
class Person:
    surname: str = "DELA CRUZ"
    given_names: str = "JUAN"
    middle_name: str = "SANTOS"
    document_number: str = "P1234567A"
    date_of_birth: str = "900115"  # YYMMDD
    sex: str = "M"
    expiry: str = "320620"
    issuing: str = "PHL"
    nationality: str = "PHL"
    nationality_word: str = "FILIPINO"
    # "ph": normal PH page; "ph_empty_middle": label but blank value;
    # "ph_no_middle_row": no middle row, nationality right under the given names;
    # "esp": Spanish-style page (no middle-name field at all).
    variant: str = "ph"
    # Capture-failure knobs (page layout only): "dx_mm" shifts every VIZ cell right, as
    # keystone does in the MRZ frame; "no_labels" leaves the field labels out, as when they
    # are too small to be detected; "mrz_sep" replaces the '<<' after the surname in MRZ
    # line 1 (e.g. "K<"), as when it is misread.
    extra: dict = field(default_factory=dict)


@dataclass
class Distort:
    rotation_deg: float = 0.0
    perspective: float = 0.0  # max corner jitter as a fraction of page width
    blur_sigma: float = 0.0
    glare: float = 0.0  # 0..1 strength
    glare_pos: tuple[float, float] | None = None  # page-relative centre
    noise: float = 3.0
    jpeg_quality: int | None = None
    margin: float = 0.12
    scale: float = 1.0  # final resize (0.5 at 12 px/mm gives a ~6 px/mm low-res photo)
    frame: tuple[int, int] | None = None  # final resize to fit a camera frame, e.g. (1280, 720)
    # Full-resolution camera frame (w, h): the page is rendered at the native scale that makes
    # it span `fill` of the frame width (landscape page), then placed
    # in a frame of exactly this size. Blur/noise are in frame pixels (scale with resolution).
    canvas: tuple[int, int] | None = None
    fill: float = 0.6
    offset: tuple[float, float] = (0.5, 0.5)  # page centre in the frame (fractions)
    sharpen: float = 0.0  # phone ISP unsharp-mask amount (halos)
    seed: int = 0


_MONTHS = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]


def _viz_date(yymmdd: str) -> str:
    yy, mm, dd = int(yymmdd[:2]), int(yymmdd[2:4]), yymmdd[4:]
    year = 1900 + yy if yy > 40 else 2000 + yy
    return f"{dd} {_MONTHS[mm - 1]} {year}"


def render_page(person: Person, px_per_mm: float = 12.0, seed: int = 0) -> tuple[np.ndarray, dict]:
    """Render the clean data page. Returns (BGR image, truth dict)."""
    rnd = random.Random(seed)
    W, H = int(PAGE_W_MM * px_per_mm), int(PAGE_H_MM * px_per_mm)
    mm = lambda v: int(round(v * px_per_mm))  # noqa: E731

    # Security-like background: pale tint plus faint guilloche waves.
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    base = np.zeros((H, W, 3), np.float32)
    base[..., 0] = 236 + 6 * np.sin(xx / (9 * px_per_mm))
    base[..., 1] = 240 + 5 * np.sin(yy / (7 * px_per_mm))
    base[..., 2] = 244
    for k in range(6):
        ph = rnd.uniform(0, 6.28)
        wave = np.sin(xx / (3.1 * px_per_mm) + ph + 3 * np.sin(yy / (11 * px_per_mm) + k))
        base -= (np.abs(wave) < 0.04)[..., None] * np.array([18, 10, 4], np.float32)
    img = Image.fromarray(np.clip(base, 0, 255).astype(np.uint8)[..., ::-1])
    d = ImageDraw.Draw(img)

    ink = (25, 25, 35)
    label_ink = (70, 70, 110)
    f_head = _font("bold", mm(2.6))
    f_label = _font("sans", mm(1.7))
    f_value = _font("bold", mm(2.9))
    f_mrz = _font("mono", mm(MRZ_CHAR_H_MM * 1.25))

    d.text((mm(36), mm(3.0)), "REPUBLIKA NG PILIPINAS / REPUBLIC OF THE PHILIPPINES",
           font=f_head, fill=(40, 40, 90))
    d.text((mm(36), mm(6.5)), "PASAPORTE / PASSPORT", font=f_label, fill=label_ink)

    # Photo placeholder.
    d.rectangle([mm(5), mm(12), mm(33), mm(50)], fill=(200, 200, 205), outline=(150, 150, 160))
    d.ellipse([mm(12), mm(16), mm(26), mm(32)], fill=(170, 170, 178))
    d.rectangle([mm(9), mm(34), mm(29), mm(50)], fill=(170, 170, 178))

    x0, x1, x2 = 38, 64, 86
    if person.variant == "esp":
        rows = [
            (12.0, [(x0, "Tipo / Type", "P"), (x1, "Código / Code", person.issuing),
                    (x2, "Pasaporte N.º / Passport No.", person.document_number)]),
            (19.5, [(x0, "Apellidos / Surname", person.surname)]),
            (27.0, [(x0, "Nombre / Name", person.given_names)]),
            (34.5, [(x0, "Nacionalidad / Nationality", person.nationality_word)]),
            (42.0, [(x0, "Fecha de nacimiento / Date of birth", _viz_date(person.date_of_birth)),
                    (x2, "Sexo / Sex", person.sex)]),
            (49.5, [(x0, "Lugar de nacimiento / Place of birth", "MADRID")]),
            (57.0, [(x0, "Fecha de expedición / Date of issue", "21 06 2022"),
                    (x2, "Fecha de caducidad / Date of expiry", _viz_date(person.expiry))]),
            (64.5, [(x0, "Autoridad / Authority", "DGP 28079L1")]),
        ]
        rows_ready = True
    else:
        rows_ready = False
    rows = rows if rows_ready else [
        (12.0, [(x0, "Type / Uri", "P"), (x1, "Code / Kodigo", "PHL"),
                (x2, "Passport No. / Pasaporte Blg.", person.document_number)]),
        (19.5, [(x0, LABELS["surname"], person.surname)]),
        (27.0, [(x0, LABELS["given_names"], person.given_names)]),
        (34.5, [(x0, LABELS["middle_name"], person.middle_name)]),
        (42.0, [(x0, "Date of birth / Petsa ng Kapanganakan", _viz_date(person.date_of_birth)),
                (x2, "Nationality / Nasyonalidad", "FILIPINO")]),
        (49.5, [(x0, "Sex / Kasarian", person.sex), (x1, "Place of birth / Lugar ng Kapanganakan",
                                                     "MANILA")]),
        (57.0, [(x0, "Date of issue / Petsa ng Pagkakaloob", "21 JUN 2022"),
                (x2, "Valid until / Bisa Hanggang", _viz_date(person.expiry))]),
        (64.5, [(x0, "Issuing Authority / Maykapangyarihang Nagkaloob", "DFA MANILA")]),
    ]
    if person.variant == "ph_empty_middle":
        rows[3] = (34.5, [(x0, LABELS["middle_name"], "")])
    elif person.variant == "ph_no_middle_row":
        rows[3] = (34.5, [(x0, "Nationality / Nasyonalidad", person.nationality_word)])
        rows[4] = (42.0, [(x0, "Date of birth / Petsa ng Kapanganakan",
                           _viz_date(person.date_of_birth))])
    boxes = {}
    dx = person.extra.get("dx_mm", 0.0)
    for y, cells in rows:
        for x, label, value in cells:
            x += dx
            if not person.extra.get("no_labels"):
                d.text((mm(x), mm(y)), label, font=f_label, fill=label_ink)
            d.text((mm(x), mm(y + 2.4)), value, font=f_value, fill=ink)
            bb = d.textbbox((mm(x), mm(y + 2.4)), value, font=f_value)
            boxes[label] = bb

    # MRZ with fixed pitch.
    mrz_names_sur = fold(person.surname)
    mrz_names_given = fold(person.given_names)
    l1, l2 = build_td3(mrz_names_sur, mrz_names_given, person.document_number, person.nationality,
                       person.date_of_birth, person.sex, person.expiry, issuing=person.issuing)
    if "mrz_sep" in person.extra:
        l1 = l1[:5] + l1[5:].replace("<<", person.extra["mrz_sep"], 1)
    for line, top in ((l1, MRZ_L1_TOP_MM), (l2, MRZ_L2_TOP_MM)):
        for i, ch in enumerate(line):
            cx = mm(MRZ_LEFT_MM + (i + 0.5) * MRZ_PITCH_MM)
            d.text((cx, mm(top)), ch, font=f_mrz, fill=(10, 10, 10), anchor="mt")

    truth = {
        "surname": person.surname,
        "given_names": person.given_names,
        "middle_name": person.middle_name,
        "middle_name_folded": fold(person.middle_name),
        "document_number": person.document_number,
        "date_of_birth": person.date_of_birth,
        "mrz": [l1, l2],
        "middle_name_box": boxes.get(LABELS["middle_name"]),
        "variant": person.variant,
        "px_per_mm": px_per_mm,
    }
    return np.array(img)[..., ::-1].copy(), truth


def render_compact(person: Person, seed: int = 0) -> tuple[np.ndarray, dict]:
    """A second, deliberately different layout (mirrors tools/ocr-debug/synth.py).

    Regular-weight values, Tagalog-first labels and the label only ~28 px above the
    value, so label descenders end up just above the value crop. Plain background.
    Regression guard for false tilde detection (SANTOS read as SAÑTOS).
    """
    W, H = 1600, 1100
    img = Image.new("RGB", (W, H), (236, 240, 232))
    d = ImageDraw.Draw(img)
    lab, val, hdr, mono = _font("sans", 22), _font("sans", 36), _font("sans", 34), _font("mono", 44)
    d.text((60, 40), "REPUBLIKA NG PILIPINAS / REPUBLIC OF THE PHILIPPINES", font=hdr, fill=(20, 30, 90))
    d.text((60, 90), "PASAPORTE / PASSPORT  (SYNTHETIC TEST SPECIMEN)", font=lab, fill=(120, 30, 30))
    d.rectangle((60, 150, 440, 640), outline=(120, 120, 120), width=3, fill=(210, 210, 215))
    x, y = 500, 150
    cx = x
    for lbl, v in (("Uri/Type", "P"), ("Kodigo/Code", "PHL"),
                   ("Pasaporte Blg./Passport No.", person.document_number)):
        d.text((cx, y), lbl, font=lab, fill=(60, 60, 60))
        d.text((cx, y + 28), v, font=val, fill=(0, 0, 0))
        cx += 280 if lbl != "Kodigo/Code" else 220
    y += 95
    for lbl, v in (("Apelyido/Surname", person.surname),
                   ("Mga Pangalan/Given names", person.given_names),
                   ("Panggitnang Apelyido/Middle name", person.middle_name),
                   ("Petsa ng Kapanganakan/Date of birth", _viz_date(person.date_of_birth)),
                   ("Nasyonalidad/Nationality", "FILIPINO"), ("Kasarian/Sex", person.sex)):
        d.text((x, y), lbl, font=lab, fill=(60, 60, 60))
        d.text((x, y + 28), v, font=val, fill=(0, 0, 0))
        y += 80
    l1, l2 = build_td3(fold(person.surname), fold(person.given_names), person.document_number,
                       "PHL", person.date_of_birth, person.sex, person.expiry)
    d.text((60, 900), l1, font=mono, fill=(0, 0, 0))
    d.text((60, 970), l2, font=mono, fill=(0, 0, 0))
    truth = {"surname": person.surname, "given_names": person.given_names,
             "middle_name": person.middle_name, "middle_name_folded": fold(person.middle_name),
             "document_number": person.document_number, "date_of_birth": person.date_of_birth,
             "mrz": [l1, l2]}
    return np.array(img)[..., ::-1].copy(), truth


def distort(page: np.ndarray, dist: Distort) -> np.ndarray:
    rnd = np.random.default_rng(dist.seed)
    h, w = page.shape[:2]
    m = int(dist.margin * w)
    cw, ch = w + 2 * m, h + 2 * m
    # Background: a textured desk.
    bg = np.full((ch, cw, 3), (95, 105, 120), np.uint8)
    bg = cv2.add(bg, rnd.integers(0, 25, (ch, cw, 1), dtype=np.uint8).repeat(3, 2))
    bg = cv2.GaussianBlur(bg, (0, 0), 3)

    src = np.float32([[0, 0], [w, 0], [w, h], [0, h]])
    dst = src + m
    if dist.perspective:
        jit = rnd.uniform(-dist.perspective, dist.perspective, (4, 2)) * w
        dst = dst + jit.astype(np.float32)
    if dist.rotation_deg:
        c = np.array([cw / 2, ch / 2], np.float32)
        a = math.radians(dist.rotation_deg)
        R = np.array([[math.cos(a), -math.sin(a)], [math.sin(a), math.cos(a)]], np.float32)
        dst = (dst - c) @ R.T + c
    # Grow the canvas so nothing is cut off.
    mn, mx = dst.min(0), dst.max(0)
    off = np.maximum(0, -mn) + 10
    dst = dst + off
    cw2, ch2 = int(max(cw, mx[0] + off[0] + 10)), int(max(ch, mx[1] + off[1] + 10))
    bg = cv2.resize(bg, (cw2, ch2))
    Hm = cv2.getPerspectiveTransform(src, dst.astype(np.float32))
    warped = cv2.warpPerspective(page, Hm, (cw2, ch2), flags=cv2.INTER_LINEAR)
    mask = cv2.warpPerspective(np.full((h, w), 255, np.uint8), Hm, (cw2, ch2))
    out = np.where(mask[..., None] > 127, warped, bg)

    if dist.glare:
        gx, gy = dist.glare_pos or (rnd.uniform(0.3, 0.8), rnd.uniform(0.2, 0.6))
        center = Hm @ np.array([gx * w, gy * h, 1.0])
        center = center[:2] / center[2]
        yy, xx = np.mgrid[0:ch2, 0:cw2].astype(np.float32)
        r = 0.18 * w
        g = np.exp(-(((xx - center[0]) / r) ** 2 + ((yy - center[1]) / (0.6 * r)) ** 2))
        g = np.clip(g * 1.6 * dist.glare, 0, 1)[..., None]
        out = (out * (1 - g) + 255 * g).astype(np.uint8)
    if dist.scale != 1.0:
        out = cv2.resize(out, None, fx=dist.scale, fy=dist.scale, interpolation=cv2.INTER_AREA)
    if dist.canvas:
        fw, fh = dist.canvas
        frame = np.full((fh, fw, 3), (95, 105, 120), np.uint8)
        frame = cv2.add(frame, rnd.integers(0, 25, (fh, fw, 1), dtype=np.uint8).repeat(3, 2))
        oh, ow = out.shape[:2]
        x0 = int(dist.offset[0] * fw - ow / 2)
        y0 = int(dist.offset[1] * fh - oh / 2)
        sx0, sy0 = max(0, -x0), max(0, -y0)
        dx0, dy0 = max(0, x0), max(0, y0)
        cw3, ch3 = min(ow - sx0, fw - dx0), min(oh - sy0, fh - dy0)
        frame[dy0:dy0 + ch3, dx0:dx0 + cw3] = out[sy0:sy0 + ch3, sx0:sx0 + cw3]
        out = frame
    if dist.frame:
        fw, fh = dist.frame
        k = min(fw / out.shape[1], fh / out.shape[0])
        if k < 1:
            out = cv2.resize(out, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
    if dist.blur_sigma:
        out = cv2.GaussianBlur(out, (0, 0), dist.blur_sigma)
    if dist.noise:
        out = np.clip(out + rnd.normal(0, dist.noise, out.shape), 0, 255).astype(np.uint8)
    if dist.sharpen:
        soft = cv2.GaussianBlur(out, (0, 0), 2.0)
        out = cv2.addWeighted(out, 1 + dist.sharpen, soft, -dist.sharpen, 0)
    return out


def encode(img: np.ndarray, jpeg_quality: int | None = None) -> bytes:
    if jpeg_quality:
        ok, buf = cv2.imencode(".jpg", img, [cv2.IMWRITE_JPEG_QUALITY, jpeg_quality])
    else:
        ok, buf = cv2.imencode(".png", img)
    assert ok
    return buf.tobytes()


def make(person: Person | None = None, dist: Distort | None = None,
         px_per_mm: float = 12.0, layout: str = "page") -> tuple[bytes, dict]:
    """Return (encoded image bytes, truth). layout: "page" (default) or "compact"."""
    person = person or Person()
    dist = dist or Distort()
    if dist.canvas:  # native scale: the page spans `fill` of the frame width
        px_per_mm = dist.fill * dist.canvas[0] / PAGE_W_MM
    if layout == "compact":
        page, truth = render_compact(person, seed=dist.seed)
    else:
        page, truth = render_page(person, px_per_mm, seed=dist.seed)
    img = distort(page, dist)
    truth["distort"] = dist.__dict__.copy()
    return encode(img, dist.jpeg_quality), truth


BASE_KINDS = ["clean", "rot", "blur", "persp", "glare", "combo"]
HARD_KINDS = ["lowres", "heavy", "flip", "strongglare"]
# Multi-device-like degradations (phones, tablets, laptop webcam).
DEVICE_KINDS = ["720p", "jpeg", "webcam", "tablet", "phoneglare"]
# Full-resolution frames from the capture devices (passport fills 40-80% of the width).
HIRES_FRAMES = {"tab1936": (1936, 2592), "tab2160": (2160, 3264), "cam3264": (3264, 2160),
                "cam3840": (3840, 2160), "ip2160": (2160, 3840), "cam2032": (2032, 1524)}
HIRES_KINDS = list(HIRES_FRAMES)


def hires(kind: str, fill: float, seed: int = 0, rnd: random.Random | None = None) -> Distort:
    """A full-resolution device frame: sensor noise, autofocus softness and blur that scale with
    the resolution, phone sharpening, mild tilt, JPEG."""
    rnd = rnd or random.Random(seed)
    w, h = HIRES_FRAMES[kind]
    k = max(w, h) / 1280.0  # blur in frame pixels grows with resolution
    return Distort(canvas=(w, h), fill=fill, margin=0.02, seed=seed,
                   offset=(rnd.uniform(0.45, 0.55), rnd.uniform(0.4, 0.6)),
                   rotation_deg=rnd.uniform(-6, 6), perspective=rnd.uniform(0.0, 0.03),
                   blur_sigma=rnd.uniform(0.7, 1.3) * k, noise=rnd.uniform(5, 9),
                   sharpen=rnd.uniform(0.0, 0.8) if kind.startswith(("ip", "tab")) else 0.0,
                   jpeg_quality=rnd.choice([85, 90, 92]))


def variants(n: int = 30, seed: int = 1, kinds: list[str] | None = None
             ) -> list[tuple[str, Person, Distort]]:
    """A deterministic suite of named variants for accuracy reports."""
    rnd = random.Random(seed)
    out = []
    kinds = kinds or BASE_KINDS
    for i in range(n):
        sur, given, mid = PEOPLE[i % len(PEOPLE)]
        kind = kinds[i % len(kinds)]
        doc = "P" + "".join(rnd.choice("0123456789") for _ in range(7)) + rnd.choice("ABC")
        p = Person(sur, given, mid, doc, f"{rnd.randint(50, 99):02d}{rnd.randint(1, 12):02d}"
                   f"{rnd.randint(1, 28):02d}", rnd.choice("MF"),
                   f"3{rnd.randint(0, 4)}{rnd.randint(1, 12):02d}{rnd.randint(1, 28):02d}")
        d = Distort(seed=i)
        if kind in ("rot", "combo"):
            d.rotation_deg = rnd.uniform(-12, 12)
        if kind in ("blur", "combo"):
            d.blur_sigma = rnd.uniform(0.8, 1.8)
        if kind in ("persp", "combo"):
            d.perspective = rnd.uniform(0.02, 0.05)
        if kind == "glare":
            d.glare = rnd.uniform(0.4, 0.8)
        if kind == "combo":
            d.jpeg_quality = 80
        if kind == "lowres":
            d.scale = rnd.uniform(0.45, 0.6)
            d.rotation_deg = rnd.uniform(-5, 5)
            d.jpeg_quality = 85
        if kind == "heavy":
            d.rotation_deg = rnd.choice([-1, 1]) * rnd.uniform(15, 30)
            d.perspective = rnd.uniform(0.05, 0.08)
            d.blur_sigma = rnd.uniform(1.5, 2.5)
            d.jpeg_quality = 70
        if kind == "flip":
            d.rotation_deg = 180 + rnd.uniform(-8, 8)
        if kind in HIRES_FRAMES:
            d = hires(kind, rnd.uniform(0.4, 0.8), seed=i, rnd=rnd)
        if kind == "720p":  # page fills most of a 1280x720 frame
            d.frame = (1280, 720)
            d.margin = 0.05
        if kind == "jpeg":
            d.jpeg_quality = rnd.randint(35, 50)
        if kind == "webcam":  # laptop webcam: 720p, soft focus, mild tilt, JPEG
            d.frame = (1280, 720)
            d.margin = 0.05
            d.blur_sigma = rnd.uniform(0.6, 1.0)
            d.rotation_deg = rnd.uniform(-4, 4)
            d.jpeg_quality = 70
        if kind == "tablet":  # tablet held off-axis: perspective + blur
            d.perspective = rnd.uniform(0.04, 0.07)
            d.blur_sigma = rnd.uniform(0.8, 1.4)
            d.jpeg_quality = 80
        if kind == "phoneglare":  # flash/overhead light, page tilted
            d.glare = rnd.uniform(0.5, 0.8)
            d.rotation_deg = rnd.uniform(-8, 8)
            d.jpeg_quality = 85
        if kind == "strongglare":
            d.glare = 1.0
            d.glare_pos = (rnd.uniform(0.35, 0.55), rnd.uniform(0.35, 0.45))
        out.append((f"{i:02d}-{kind}", p, d))
    return out
