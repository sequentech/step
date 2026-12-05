# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Regression tests from real-capture failure classes, on synthetic data only."""

import pytest

import viz_ocr
from viz_ocr import mrz, synth
from viz_ocr.stages.mrz_read import _printed_agreement
from viz_ocr.stages.normalise import NAME_CONF_UNCONFIRMED, _name_conf


def _lines(p=None, personal=""):
    p = p or synth.Person()
    return mrz.build_td3(p.surname, p.given_names, p.document_number, "PHL", p.date_of_birth,
                         p.sex, p.expiry, personal=personal)


# (b) line-2 personal-number filler misread as a digit breaks the composite check.
@pytest.mark.parametrize("cd", ["<", "0"])
@pytest.mark.parametrize("junk", ["1", "4", "X", "11"])
def test_personal_filler_misread_forced_to_filler(cd, junk):
    l1, l2 = _lines()
    assert l2[28:43] == "<" * 15
    bad = l2[:30] + junk + l2[30 + len(junk):42] + cd + l2[43]
    p = mrz.parse_td3(l1, bad)
    assert all(p["check_digits_ok"].values())
    assert p["raw_lines"][1][28:42] == "<" * 14


def test_real_personal_number_kept():
    # A genuine personal number with a non-zero check digit is never touched.
    l1, l2 = _lines(personal="AB1234567")
    p = mrz.parse_td3(l1, l2)
    assert all(p["check_digits_ok"].values())
    assert p["raw_lines"][1][28:37] == "AB1234567"


def test_real_personal_number_with_zero_check_digit_kept():
    for n in range(1000):
        pers = f"X{n:06d}"
        if mrz.check_digit((pers + "<" * 14)[:14]) == "0":
            break
    l1, l2 = _lines(personal=pers)
    assert l2[42] == "0"
    p = mrz.parse_td3(l1, l2)
    assert all(p["check_digits_ok"].values()) and p["raw_lines"][1][28:35] == pers


# (a) the composite check digit does not cover line 1: name confidence needs VIZ agreement.
def test_name_conf_capped_without_printed_agreement():
    ok = {"composite": True}
    assert _name_conf(ok, {"surname_distance": 0, "given_names_distance": 0}) == 1.0
    assert _name_conf(ok, {"surname_distance": 1, "given_names_distance": 0}) == NAME_CONF_UNCONFIRMED
    assert _name_conf(ok, {"surname_distance": None, "given_names_distance": None}) \
        == NAME_CONF_UNCONFIRMED
    assert _name_conf(ok, {}) == NAME_CONF_UNCONFIRMED
    assert _name_conf({"composite": False}, {"surname_distance": 0, "given_names_distance": 0}) == 0.5
    assert NAME_CONF_UNCONFIRMED < 0.90  # below the tier-A threshold


def test_line1_tie_broken_by_printed_text():
    p = synth.Person()
    l1, _ = _lines(p)
    # Same filler noise (0), one letter wrong in the surname: printed text decides.
    wrong = l1[:5] + ("X" + l1[6:])
    assert mrz.line1_noise(wrong) == mrz.line1_noise(l1) == 0
    printed = ["REPUBLIKA NG PILIPINAS", p.surname, p.given_names, p.middle_name]
    assert _printed_agreement(l1, printed) > _printed_agreement(wrong, printed)
    assert _printed_agreement(l1, []) == 0


def test_clean_synthetic_names_full_conf():
    img, _ = synth.make()
    r = viz_ocr.run(img, debug=False)
    assert r["fields"]["surname"]["conf"] == 1.0 and r["fields"]["given_names"]["conf"] == 1.0


# Multi-device-like degradations (720p webcam, JPEG, tablet perspective, glare).
DEVICE = synth.variants(len(synth.DEVICE_KINDS), seed=3, kinds=synth.DEVICE_KINDS)


@pytest.mark.parametrize("name,person,dist", DEVICE, ids=[v[0] for v in DEVICE])
def test_device_variants(name, person, dist):
    img, truth = synth.make(person, dist)
    r = viz_ocr.run(img, debug=False)
    assert all(r["mrz"]["check_digits_ok"].values()), r["reasons"]
    assert r["mrz"]["raw_lines"] == truth["mrz"], r["reasons"]
    mid = r["fields"]["middle_name"]
    assert mid["folded"] == truth["middle_name_folded"], r["reasons"]
    assert r["tier"] in ("A", "B")


@pytest.mark.parametrize("kind,kw", [
    ("blur", dict(blur_sigma=1.6)),
    ("glare", dict(glare=0.7, glare_pos=(0.7, 0.35))),
    ("720p", dict(frame=(1280, 720), margin=0.05)),
    ("perspective", dict(perspective=0.06)),
    ("jpeg", dict(jpeg_quality=40)),
])
def test_single_degradation_never_wrong_tier_a(kind, kw):
    img, truth = synth.make(synth.Person(), synth.Distort(seed=7, **kw))
    r = viz_ocr.run(img, debug=False)
    mid = r["fields"]["middle_name"]
    if r["tier"] == "A":
        assert mid["folded"] == truth["middle_name_folded"]
    assert all(r["mrz"]["check_digits_ok"].values()), (kind, r["reasons"])


# --- round 2: high-resolution device frames (soft focus), MRZ line 1, locate, rectify ---

def test_line1_noise_penalises_digits():
    l1, _ = _lines()
    assert mrz.line1_noise(l1) == 0
    with_digits = l1[:7] + "0" + l1[8:]
    assert mrz.line1_noise(with_digits) == 1
    assert mrz.line1_noise(l1[:2] + "PH1" + l1[5:]) == 1  # issuing state too


def test_line1_dropped_letters_lose_to_full_read():
    from viz_ocr.stages.mrz_read import _dropped

    full = "P<PHLDELA<CRUZK<JUAN" + "<" * 24  # surname separator misread, nothing lost
    lost = "P<PHLDELA<CRK<JAN" + "<" * 27  # letters dropped: the filler starts early
    assert mrz.line1_noise(full) == mrz.line1_noise(lost) == 0  # filler noise cannot tell
    assert _dropped(lost, [full, lost]) == 3 and _dropped(full, [full, lost]) == 0


def test_merge_collinear_joins_split_mrz_line():
    import numpy as np

    from viz_ocr.stages.mrz_locate import merge_collinear

    def rect(x0, y0, x1, y1):
        return np.array([[[x0, y0]], [[x1, y0]], [[x1, y1]], [[x0, y1]]], np.int32)

    line1 = [rect(100, 100, 400, 112), rect(420, 100, 800, 112)]  # split by a gap
    line2 = [rect(100, 130, 800, 142)]
    out = merge_collinear(line1 + line2, min_w=20)
    assert len(out) == 2  # the two fragments joined; line 2 kept apart


def _hires_case(i, seed=11):
    """A soft high-resolution device frame (same generator as the synthetic hi-res eval)."""
    import random

    name, p, d = synth.variants(i + 1, seed=seed, kinds=synth.HIRES_KINDS)[i]
    d.fill = random.Random(d.seed * 7 + 1).uniform(0.8, 0.92)
    if d.canvas[0] > d.canvas[1]:
        d.fill = min(d.fill, 0.72)
    d.blur_sigma *= 1.5
    return name, p, d


# Cases where the detector merged both MRZ lines into one box before round 2 (0/4 checks).
@pytest.mark.parametrize("i", [12, 17, 29])
def test_soft_hires_mrz_lines_split(i):
    name, p, d = _hires_case(i)
    img, truth = synth.make(p, d)
    r = viz_ocr.run(img, debug=False)
    assert all(r["mrz"]["check_digits_ok"].values()), (name, r["reasons"])
    t = mrz.parse_td3(*truth["mrz"])
    for k in ("surname", "given_names", "document_number", "date_of_birth"):
        assert r["mrz"][k] == t[k], (name, k)


def test_hires_page_edges_found_with_robust_search():
    # The default page search (external contours, one approximation) misses this page
    # (IoU ~0.1), as it misses real pages; page_search: robust finds it.
    from viz_ocr.pipeline import default_config

    name, p, d = _hires_case(21)
    img, _ = synth.make(p, d)
    cfg = default_config()
    for st in cfg["stages"]:
        if st["class"] == "Rectify":
            st["params"]["page_search"] = "robust"
    r = viz_ocr.run(img, cfg, debug=False)
    assert r["pipeline"]["rectify_mode"] == "page-homography", name
    assert viz_ocr.run(img, debug=False)["pipeline"]["rectify_mode"] == "mrz-similarity"


# --- round 3: confident middle names turned into "not applicable" on real hi-res frames ---

def test_is_phl_unverified_or_misaligned_mrz_is_not_non_phl():
    from viz_ocr.stages.anchor import is_phl

    l1 = "P<PHLDELA<CRUZ<<JUAN" + "<" * 24
    bad = {"document_number": False, "date_of_birth": False, "expiry": False, "composite": False}
    good = dict.fromkeys(bad, True)
    # 0/4 check digits: garbage codes -> unknown (PH rules), never non-PH
    assert is_phl({"raw_lines": [l1], "issuing_state": "HSA", "nationality": "8ZL",
                   "check_digits_ok": bad}) is None
    # verified line 2 says PHL, line 1 shifted ('<' where the state belongs) -> PHL
    assert is_phl({"raw_lines": [l1], "issuing_state": "<HS", "nationality": "PHL",
                   "check_digits_ok": good}) is True
    # a clean foreign passport stays non-PH
    assert is_phl({"raw_lines": [l1], "issuing_state": "ESP", "nationality": "ESP",
                   "check_digits_ok": good}) is False


def test_realign_line1_on_line2_nationality():
    from viz_ocr import mrz as M

    good = M.build_td3("DELA CRUZ", "JUAN", "P1234567A", "PHL", "900115", "M", "300101")
    l1, l2 = good[0], good[1]
    base = M.parse_td3(l1, l2)
    # dropped leading 'P', and page-edge noise before the issuing state
    for bad in (l1[1:], "X<K" + l1[2:43], "<" + l1[2:]):
        p = M.parse_td3(bad, l2)
        assert (p["issuing_state"], p["surname"], p["given_names"]) == \
            (base["issuing_state"], base["surname"], base["given_names"]), bad
    assert M.parse_td3(l1, l2)["raw_lines"][0] == l1  # aligned lines are untouched
    # PHL in line 2, garbage before line 1's names: still a PH passport
    from viz_ocr.stages.anchor import is_phl
    ok = dict.fromkeys(("document_number", "date_of_birth", "expiry", "composite"), True)
    assert is_phl({"raw_lines": ["PH1L9" + l1[5:], l2], "issuing_state": "1L9",
                   "nationality": "PHL", "check_digits_ok": ok}) is True
