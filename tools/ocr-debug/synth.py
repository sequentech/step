# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Render a SYNTHETIC PH-passport-like data page (fake person) for testing.

Usage: python synth.py [out.jpg] [--surname "DELA CRUZ"] [--given JUAN] [--middle SANTOS] [--rotate 0] [--noise 0]
                       [--country PHL|ESP]
"""
from __future__ import annotations

import argparse
import os
import random

from PIL import Image, ImageDraw, ImageFilter, ImageFont

from pipeline_mvp import check_digit

MONO_CANDIDATES = [
    "OCR-B.ttf", "OCRB.ttf", "/Library/Fonts/OCR-B.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
    "/System/Library/Fonts/Menlo.ttc", "/System/Library/Fonts/Monaco.ttf", "DejaVuSansMono.ttf",
]
SANS_CANDIDATES = [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/System/Library/Fonts/Helvetica.ttc", "/Library/Fonts/Arial.ttf", "DejaVuSans.ttf",
]


def _font(cands, size):
    for c in cands:
        try:
            return ImageFont.truetype(c, size)
        except OSError:
            continue
    return ImageFont.load_default(size)


def td3(surname, given, doc, nat, dob, sex, exp, issuer="PHL", personal=""):
    names = surname.replace(" ", "<") + "<<" + given.replace(" ", "<")
    l1 = ("P<" + issuer + names + "<" * 44)[:44]
    docf = (doc + "<" * 9)[:9]
    pn = (personal + "<" * 14)[:14]
    pn_cd = check_digit(pn) if personal else "<"
    l2 = docf + check_digit(docf) + nat + dob + check_digit(dob) + sex + exp + check_digit(exp) + pn + pn_cd
    composite = l2[0:10] + l2[13:20] + l2[21:43]
    l2 += check_digit(composite)
    return l1, l2


def render(surname="DELA CRUZ", given="JUAN", middle="SANTOS", doc="P1234567A", dob="900115", sex="M",
           exp="300101", rotate=0.0, noise=0, country="PHL"):
    W, H = 1600, 1100
    img = Image.new("RGB", (W, H), (236, 240, 232))
    d = ImageDraw.Draw(img)
    lab = _font(SANS_CANDIDATES, 22)
    val = _font(SANS_CANDIDATES, 36)
    hdr = _font(SANS_CANDIDATES, 34)
    mono = _font(MONO_CANDIDATES, 44)
    esp = country == "ESP"
    d.text((60, 40), "REINO DE ESPAÑA / KINGDOM OF SPAIN" if esp else
           "REPUBLIKA NG PILIPINAS / REPUBLIC OF THE PHILIPPINES", font=hdr, fill=(20, 30, 90))
    d.text((60, 90), "PASAPORTE / PASSPORT  (SYNTHETIC TEST SPECIMEN)", font=lab, fill=(120, 30, 30))
    d.rectangle((60, 150, 440, 640), outline=(120, 120, 120), width=3, fill=(210, 210, 215))
    d.text((170, 380), "PHOTO", font=hdr, fill=(150, 150, 150))
    x, y = 500, 150
    row = ([("Tipo/Type", "P"), ("Código/Code", "ESP"), ("Pasaporte N°/Passport No.", doc)] if esp else
           [("Uri/Type", "P"), ("Kodigo/Code", "PHL"), ("Pasaporte Blg./Passport No.", doc)])
    cx = x
    for l, v in row:
        d.text((cx, y), l, font=lab, fill=(60, 60, 60))
        d.text((cx, y + 28), v, font=val, fill=(0, 0, 0))
        cx += 280 if l not in ("Kodigo/Code", "Código/Code") else 220
    y += 95
    months = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]
    dob_h = f"{dob[4:6]} {months[int(dob[2:4]) - 1]} {1900 + int(dob[0:2]) if int(dob[0:2]) > 30 else 2000 + int(dob[0:2])}"
    fields = [
        ("Apellidos/Surname", surname),
        ("Nombre/Given names", given),
        ("Nacionalidad/Nationality", "ESPAÑOLA"),
        ("Fecha de nacimiento/Date of birth", dob_h),
        ("Sexo/Sex", sex),
    ] if esp else [
        ("Apelyido/Surname", surname),
        ("Mga Pangalan/Given names", given),
        ("Panggitnang Apelyido/Middle name", middle),
        ("Petsa ng Kapanganakan/Date of birth", dob_h),
        ("Nasyonalidad/Nationality", "FILIPINO"),
        ("Kasarian/Sex", sex),
    ]
    for l, v in fields:
        d.text((x, y), l, font=lab, fill=(60, 60, 60))
        d.text((x, y + 28), v, font=val, fill=(0, 0, 0))
        y += 80
    l1, l2 = td3(surname, given, doc, country, dob, sex, exp, issuer=country)
    d.text((60, 900), l1, font=mono, fill=(0, 0, 0))
    d.text((60, 970), l2, font=mono, fill=(0, 0, 0))
    if rotate:
        img = img.rotate(rotate, expand=True, fillcolor=(90, 90, 90))
    if noise:
        img = img.filter(ImageFilter.GaussianBlur(noise))
    return img, (l1, l2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out", nargs="?", default="synth.jpg")
    ap.add_argument("--surname", default="DELA CRUZ")
    ap.add_argument("--given", default="JUAN")
    ap.add_argument("--middle", default="SANTOS")
    ap.add_argument("--rotate", type=float, default=0.0)
    ap.add_argument("--noise", type=float, default=0.0)
    ap.add_argument("--country", default="PHL", choices=["PHL", "ESP"],
                    help="ESP: Spanish-style page, no middle-name field (use --middle '' for an empty PH one)")
    a = ap.parse_args()
    if a.country == "ESP" and a.surname == "DELA CRUZ":
        a.surname, a.given = "GARCIA LOPEZ", "MARIA ELENA"
    img, (l1, l2) = render(a.surname, a.given, a.middle, rotate=a.rotate, noise=a.noise, country=a.country,
                           doc="PAA123456" if a.country == "ESP" else "P1234567A")
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    img.save(a.out, quality=92)
    print(a.out)
    print(l1)
    print(l2)


if __name__ == "__main__":
    random.seed(0)
    main()
