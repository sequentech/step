# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""ICAO 9303 TD3 (2 x 44) helpers: check digits, building and parsing."""

from __future__ import annotations

import re

TD3_LEN = 44
_WEIGHTS = (7, 3, 1)

# OCR confusion maps for fields whose charset we know.
_TO_DIGIT = str.maketrans({"O": "0", "Q": "0", "D": "0", "U": "0", "I": "1", "L": "1",
                           "Z": "2", "S": "5", "G": "6", "B": "8", "T": "7"})
_TO_ALPHA = str.maketrans({"0": "O", "1": "I", "2": "Z", "5": "S", "6": "G", "8": "B", "7": "T"})


def char_value(c: str) -> int:
    if c.isdigit():
        return int(c)
    if "A" <= c <= "Z":
        return ord(c) - 55
    return 0  # '<' and anything else


def check_digit(s: str) -> str:
    return str(sum(char_value(c) * _WEIGHTS[i % 3] for i, c in enumerate(s)) % 10)


def clean(text: str) -> str:
    """Map an OCR string onto the MRZ charset A-Z 0-9 <."""
    t = text.upper()
    t = t.replace("«", "<<").replace("‹", "<").replace("〈", "<").replace("く", "<")
    t = t.replace("(", "<").replace("{", "<").replace("[", "<")
    t = re.sub(r"\s+", "", t)
    return re.sub(r"[^A-Z0-9<]", "", t)


def _name_field(s: str) -> str:
    return s.upper().replace("-", "<").replace(" ", "<").replace("'", "")


def build_td3(surname: str, given_names: str, document_number: str, nationality: str,
              date_of_birth: str, sex: str, expiry: str, issuing: str = "PHL",
              personal: str = "") -> tuple[str, str]:
    """Build both TD3 lines with correct check digits (dates YYMMDD)."""
    names = _name_field(surname) + "<<" + _name_field(given_names)
    l1 = ("P<" + issuing + names + "<" * TD3_LEN)[:TD3_LEN]
    doc = (document_number + "<" * 9)[:9]
    pers = (personal + "<" * 14)[:14]
    pers_cd = check_digit(pers) if personal else "<"
    body = (doc + check_digit(doc) + nationality + date_of_birth + check_digit(date_of_birth)
            + sex + expiry + check_digit(expiry) + pers + pers_cd)
    comp = body[0:10] + body[13:20] + body[21:43]
    l2 = body + check_digit(comp)
    assert len(l1) == TD3_LEN and len(l2) == TD3_LEN
    return l1, l2


def _fix(s: str, digits: bool) -> str:
    return s.translate(_TO_DIGIT if digits else _TO_ALPHA)


def _repair_personal(pers: str, pers_cd: str) -> tuple[str, str]:
    """ICAO 9303: an empty personal-number field is all '<' with check digit '<' or 0. When
    the check digit says empty ('<'/'0'/'O') but the field has characters that do not verify
    against it, they are filler misread as digits/letters (which breaks the composite)."""
    if pers_cd == "O":
        pers_cd = "0"
    if pers_cd in ("<", "0") and set(pers) != {"<"}:
        if pers_cd == "<" or check_digit(pers) != "0":
            return "<" * 14, pers_cd
    return pers, pers_cd


def realign_line1(l1: str, nationality: str = "") -> str:
    """Re-anchor a misaligned line 1 on its issuing state. A dropped leading 'P', or noise
    read before it at the page edge, shifts the line ('<PHLSURNAME...', 'X<KPHLSURNAME...'):
    the issuing state then reads as 'HL?' and the surname gains or loses letters. When
    line 1 does not show 'P<' + the line-2 nationality but that code sits a few characters
    off, rebuild the start as 'P<' + code (issuing state = nationality for the passports we
    read; a mismatch with no nearby code is left alone)."""
    c = clean(l1)
    if re.fullmatch(r"[A-Z]{3}", nationality or "") and c[2:5] != nationality:
        k = c.find(nationality, 0, 8)
        if k >= 0 and k != 2:
            return "P<" + c[k:]
    if re.match(r"<[A-Z]{3}", c) and (len(c) < TD3_LEN or c.endswith("<")):
        return "P" + c[: TD3_LEN - 1]
    return c


def parse_td3(l1: str, l2: str) -> dict:
    l2 = (clean(l2) + "<" * TD3_LEN)[:TD3_LEN]
    l1 = (realign_line1(l1, _fix(l2[10:13], False)) + "<" * TD3_LEN)[:TD3_LEN]
    # Line 2 positional repair: digits where digits must be, letters where letters must be.
    doc = l2[0:9]
    doc_cd = _fix(l2[9], True)
    nat = _fix(l2[10:13], False)
    dob = _fix(l2[13:19], True)
    dob_cd = _fix(l2[19], True)
    sex = l2[20].replace("H", "M")
    exp = _fix(l2[21:27], True)
    exp_cd = _fix(l2[27], True)
    pers = l2[28:42]
    pers_cd = l2[42]
    pers, pers_cd = _repair_personal(pers, pers_cd)
    comp_cd = _fix(l2[43], True)
    l2 = doc + doc_cd + nat + dob + dob_cd + sex + exp + exp_cd + pers + pers_cd + comp_cd

    name_part = l1[5:]
    if "<<" in name_part:
        sur, given = name_part.split("<<", 1)
        # ICAO 9303: given names use single '<' separators; the next '<<' starts the filler,
        # so anything after it is OCR noise in the filler ('<' misread as K, S...).
        given = given.split("<<", 1)[0]
    else:
        sur, given = name_part, ""
    surname = _fix(sur, False).replace("<", " ").strip()
    given_names = re.sub(r" +", " ", _fix(given, False).replace("<", " ")).strip()

    comp = l2[0:10] + l2[13:20] + l2[21:43]
    checks = {
        "document_number": check_digit(doc) == doc_cd,
        "date_of_birth": check_digit(dob) == dob_cd,
        "expiry": check_digit(exp) == exp_cd,
        "composite": check_digit(comp) == comp_cd,
    }
    return {
        "raw_lines": [l1, l2],
        "document_type": l1[0:2].replace("<", ""),
        "issuing_state": _fix(l1[2:5], False),
        "surname": surname,
        "given_names": given_names,
        "document_number": doc.replace("<", ""),
        "nationality": nat,
        "date_of_birth": dob,
        "sex": sex,
        "expiry": exp,
        "check_digits_ok": checks,
    }


def line1_noise(l1: str) -> int:
    """Implausibility of an MRZ line 1, which has no check digits. A '<' misread as a letter
    (typically K) leaves letters in the filler after the given names, or runs of 3+ equal
    letters, which real names do not have; digits after the document code are misreads too.
    Returns the number of such characters."""
    l1 = (realign_line1(l1) + "<" * TD3_LEN)[:TD3_LEN]
    name_part = l1[5:]
    runs = sum(len(m.group()) for m in re.finditer(r"([A-Z0-9])\1{2,}", name_part))
    # Line 1 after the document code (issuing state + names) has no digits: each digit is a
    # misread letter (O->0, I->1...) or a misread '<'.
    runs += sum(c.isdigit() for c in l1[2:])
    if "<<" not in name_part:
        return runs + len(name_part)
    rest = name_part.split("<<", 1)[1]
    filler = rest[len(rest.split("<<", 1)[0]):]
    return runs + sum(c != "<" for c in filler)


def empty_mrz() -> dict:
    return {"raw_lines": [], "surname": "", "given_names": "", "document_number": "",
            "nationality": "", "date_of_birth": "", "sex": "", "expiry": "",
            "check_digits_ok": {"document_number": False, "date_of_birth": False,
                                "expiry": False, "composite": False}}
