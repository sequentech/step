# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Pipeline tests on synthetic images only (never real documents)."""

import os

import pytest

import viz_ocr
from viz_ocr import mrz, synth

KEYS = {"stages", "mrz", "lines", "fields", "calibration", "tier", "reasons", "image",
        "timings_ms", "pipeline"}


def test_check_digits_icao_specimen():
    # ICAO 9303 part 4 specimen (UTOPIA, ERIKSSON ANNA MARIA)
    p = mrz.parse_td3("P<UTOERIKSSON<<ANNA<MARIA<<<<<<<<<<<<<<<<<<<",
                      "L898902C36UTO7408122F1204159ZE184226B<<<<<10")
    assert all(p["check_digits_ok"].values())
    assert p["surname"] == "ERIKSSON" and p["given_names"] == "ANNA MARIA"


def test_build_td3_roundtrip():
    l1, l2 = mrz.build_td3("DELA CRUZ", "JUAN", "P1234567A", "PHL", "900115", "M", "320620")
    p = mrz.parse_td3(l1, l2)
    assert all(p["check_digits_ok"].values())
    assert p["surname"] == "DELA CRUZ"


def test_mrz_line1_filler_misread_as_letters():
    # '<' read as K: the line with letters in the filler / long K runs must rank worse, and
    # given names stop at the '<<' that starts the filler.
    p = synth.Person()
    l1, l2 = mrz.build_td3(p.surname, p.given_names, p.document_number, "PHL",
                           p.date_of_birth, p.sex, p.expiry)
    all_k = l1[:5] + l1[5:].replace("<", "K")
    noisy = l1[:-8] + "K<<S<<K<"
    assert mrz.line1_noise(l1) == 0
    assert mrz.line1_noise(l1) < mrz.line1_noise(noisy) < mrz.line1_noise(all_k)
    q = mrz.parse_td3(noisy, l2)
    assert q["surname"] == p.surname and q["given_names"] == p.given_names


def test_bad_input_does_not_raise():
    r = viz_ocr.run(b"not an image")
    assert set(r) >= KEYS
    assert r["tier"] == "C" and r["reasons"]


@pytest.fixture(scope="module")
def clean_result():
    img, truth = synth.make()
    return viz_ocr.run(img, debug=True), truth


def test_interface_shape(clean_result):
    r, _ = clean_result
    assert set(r) >= KEYS
    for s in r["stages"]:
        assert {"id", "ms", "notes", "images"} <= set(s)
    assert any(s["images"] for s in r["stages"])
    assert set(r["mrz"]["check_digits_ok"]) == {"document_number", "date_of_birth", "expiry",
                                                "composite"}
    for k in ("surname", "given_names", "middle_name", "date_of_birth", "document_number"):
        assert {"value", "conf", "source"} <= set(r["fields"][k])
    assert set(r["calibration"]) == {"surname_distance", "given_names_distance"}
    assert len(r["pipeline"]["config_sha256"]) == 64
    assert r["image"]["w"] > 0 and r["image"]["cap_height_px"]


def test_clean_reads_santos(clean_result):
    r, truth = clean_result
    assert all(r["mrz"]["check_digits_ok"].values())
    assert r["mrz"]["raw_lines"] == truth["mrz"]
    assert r["fields"]["middle_name"]["value"] == "SANTOS"
    assert r["tier"] == "A"


def test_debug_off_has_no_images():
    img, _ = synth.make()
    r = viz_ocr.run(img, debug=False)
    assert all(not s["images"] for s in r["stages"])


@pytest.mark.parametrize("dist", [
    synth.Distort(rotation_deg=9, seed=1),
    synth.Distort(rotation_deg=-6, perspective=0.04, seed=2),
    synth.Distort(blur_sigma=1.4, seed=3),
    synth.Distort(glare=0.6, glare_pos=(0.8, 0.3), seed=4),
], ids=["rot", "rot-persp", "blur", "glare"])
def test_distorted(dist):
    img, truth = synth.make(synth.Person(), dist)
    r = viz_ocr.run(img, debug=False)
    assert all(r["mrz"]["check_digits_ok"].values()), r["reasons"]
    assert r["fields"]["middle_name"]["folded"] == "SANTOS", r["reasons"]


def test_enye_folding():
    img, truth = synth.make(synth.Person("SANTOS", "JOSE", "PEÑALOSA"))
    r = viz_ocr.run(img, debug=False)
    assert r["fields"]["middle_name"]["folded"] == "PENALOSA"


# --- Ñ must come only from positive visual evidence, and a restored Ñ is never tier A ---

NO_ENYE = [("DELA CRUZ", "JUAN", "SANTOS"), ("REYES", "PEDRO", "MAGBANUA"),
           ("AQUINO", "CRISTINA", "DIZON"), ("GARCIA", "ANA MARIE", "DE LEON")]


@pytest.mark.parametrize("layout", ["page", "compact"])
@pytest.mark.parametrize("names", NO_ENYE, ids=[n[2] for n in NO_ENYE])
def test_no_false_enye(layout, names):
    img, truth = synth.make(synth.Person(*names), synth.Distort(seed=7), layout=layout)
    r = viz_ocr.run(img, debug=False)
    mid = r["fields"]["middle_name"]
    assert "Ñ" not in mid["value"], r["stages"]
    assert mid["value"] == names[2]


def test_compact_layout_santos_tier_a():
    """Regression: the tool's synth layout read SANTOS as SAÑTOS at tier A."""
    img, _ = synth.make(synth.Person(), synth.Distort(margin=0.0, noise=0), layout="compact")
    r = viz_ocr.run(img, debug=False)
    assert r["fields"]["middle_name"]["value"] == "SANTOS"
    assert r["tier"] == "A"


@pytest.mark.parametrize("layout", ["page", "compact"])
def test_pena_restored_enye_caps_tier_b(layout):
    img, _ = synth.make(synth.Person("SANTOS", "JOSE", "PEÑA"), layout=layout)
    r = viz_ocr.run(img, debug=False)
    mid = r["fields"]["middle_name"]
    assert mid["folded"] == "PENA"
    assert mid["value"] in ("PEÑA", "PENA")
    restored = any("tilde mark found" in n for st in r["stages"] for n in st["notes"])
    if restored:
        assert r["tier"] != "A"  # restored by geometry, not emitted by the recogniser


TOOL_DIR = os.environ.get("VIZ_OCR_TOOL_DIR") or os.path.join(
    os.path.dirname(__file__), "..", "..", "..", "tools", "ocr-debug")


@pytest.mark.skipif(not os.path.exists(os.path.join(TOOL_DIR, "synth.py")),
                    reason="tools/ocr-debug/synth.py not present on this branch")
@pytest.mark.parametrize("kw,expect", [({"middle": "SANTOS"}, "SANTOS"), ({"middle": "PEÑA"}, "PEÑA"),
                                       ({"middle": ""}, None), ({"country": "ESP"}, None)],
                         ids=["santos", "pena", "empty", "esp"])
def test_tool_synth_page(kw, expect):
    import importlib.util
    import io
    import sys

    sys.path.insert(0, os.path.abspath(TOOL_DIR))
    try:
        spec = importlib.util.spec_from_file_location("ocr_tool_synth",
                                                      os.path.join(TOOL_DIR, "synth.py"))
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
    finally:
        sys.path.pop(0)
    import inspect

    if "country" in kw and "country" not in inspect.signature(mod.render).parameters:
        pytest.skip("tool synth has no country option")
    img, _ = mod.render(**kw)
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=92)
    r = viz_ocr.run(buf.getvalue(), debug=False)
    mid = r["fields"]["middle_name"]
    assert mid["value"] == expect, r["stages"]
    if expect is None:
        assert mid["present"] is False
        assert mid["source"] == ("not_applicable_non_PHL" if "country" in kw else "label_empty")
        assert r["tier"] == "A"
        return
    restored = any("tilde mark found" in n for st in r["stages"] for n in st["notes"])
    assert r["tier"] == ("B" if restored else "A")


# --- issuing-state gate and PHL value guard ---

def _mid(person, **kw):
    img, truth = synth.make(person, **kw)
    r = viz_ocr.run(img, debug=False)
    return r, r["fields"]["middle_name"]


def test_spanish_passport_not_applicable():
    p = synth.Person("GARCIA LOPEZ", "MARIA", "", issuing="ESP", nationality="ESP",
                     nationality_word="ESPAÑOLA", variant="esp")
    r, mid = _mid(p)
    assert r["mrz"]["issuing_state"] == "ESP"
    assert mid["present"] is False and mid["value"] is None
    assert mid["source"] == "not_applicable_non_PHL"
    assert "ESPA" not in str(mid)
    assert all(r["mrz"]["check_digits_ok"].values())


def test_ph_empty_middle_field():
    r, mid = _mid(synth.Person(variant="ph_empty_middle"))
    assert mid["present"] is False and mid["value"] is None
    assert mid["source"] == "label_empty"
    assert r["tier"] == "A"


@pytest.mark.parametrize("dist", [synth.Distort(), synth.Distort(rotation_deg=7, seed=3)],
                         ids=["clean", "rot"])
def test_ph_nationality_after_given_names_never_middle(dist):
    r, mid = _mid(synth.Person(variant="ph_no_middle_row"), dist=dist)
    assert mid["value"] in (None, "")
    assert "FILIPINO" not in str(mid)
    assert mid["present"] is not True
    if mid["present"] is None:
        assert r["tier"] == "C"


def test_guard_rejects_known_field_values():
    from viz_ocr.stages.anchor import Anchor

    a = Anchor("anchor")
    mrz = {"surname": "DELA CRUZ", "given_names": "JUAN", "nationality": "PHL",
           "issuing_state": "PHL"}
    for text in ("FILIPINO", "ESPAÑOLA", "SPANISH", "15 JAN 1990", "M", "F", "P1234567A",
                 "DELA CRUZ", "JUAN", "Middle name / Panggitnang Apelyido"):
        assert a._reject_reason({"text": text}, mrz, set()) is not None, text
    assert a._reject_reason({"text": "SANTOS"}, mrz, set()) is None
    # Under the label, nationality-like surnames are allowed (ESPAÑOL is a Filipino surname)
    assert a._reject_reason({"text": "ESPAÑOL"}, mrz, set(), check_nationality=False) is None
    assert a._reject_reason({"text": "15 JAN 1990"}, mrz, set(), check_nationality=False)


def test_nationality_like_middle_name_under_label_accepted():
    r, mid = _mid(synth.Person("DELA CRUZ", "JUAN", "ESPAÑOL"))
    assert mid["present"] is True
    assert mid["folded"] == "ESPANOL"
    assert mid["value"] in ("ESPAÑOL", "ESPANOL")


# --- no-label template path: keystone shift, unsplit MRZ line 1, issuing-state slips ---

@pytest.mark.parametrize("extra,dist", [
    ({"no_labels": True, "dx_mm": 8.0}, None),
    ({"no_labels": True, "dx_mm": 8.0}, synth.Distort(perspective=0.03, seed=5)),
    ({"no_labels": True, "mrz_sep": "K<"}, None),
    ({"no_labels": True, "mrz_sep": "<C"}, None),
    ({"no_labels": True, "mrz_sep": "K<", "dx_mm": 8.0}, None),
], ids=["shift", "shift-persp", "sep-K", "sep-C", "sep-K-shift"])
def test_no_label_middle_found_relative_to_given_names(extra, dist):
    """Labels unread and either the value column shifted (keystone in the MRZ frame) or the
    MRZ '<<' after the surname misread: the middle name is still the line under the given
    names, one row pitch down."""
    r, mid = _mid(synth.Person(extra=extra), dist=dist)
    assert mid["present"] is True and mid["value"] == "SANTOS", r["stages"]
    assert mid["source"].startswith("viz_anchor_template")
    if "mrz_sep" in extra:
        assert r["tier"] != "A"  # given names did not come from the MRZ


@pytest.mark.parametrize("variant,extra", [
    ("ph_empty_middle", {"no_labels": True}),
    ("ph_no_middle_row", {"no_labels": True, "dx_mm": 8.0}),
    ("ph_no_middle_row", {"no_labels": True, "mrz_sep": "K<"}),
], ids=["empty", "no-row-shift", "no-row-sep-K"])
def test_no_label_never_invents_middle(variant, extra):
    r, mid = _mid(synth.Person(variant=variant, extra=extra))
    assert mid["present"] is not True and mid["value"] in (None, "")
    assert "FILIPINO" not in str(mid)
    assert r["tier"] == "C"


def test_is_phl_tolerates_one_slip_per_code():
    from viz_ocr.stages.anchor import is_phl

    l1 = "P<PHLDELA<CRUZ<<JUAN" + "<" * 24
    assert is_phl({"raw_lines": [l1], "issuing_state": "PHI", "nationality": "9HL"}) is True
    assert is_phl({"raw_lines": [l1], "issuing_state": "PHL", "nationality": "PHL"}) is True
    for st, nat in (("ESP", "ESP"), ("PHI", "ESP"), ("ESP", "PHL"), ("PH1", "9H1")):
        assert is_phl({"raw_lines": [l1], "issuing_state": st, "nationality": nat}) is False, st


def test_mrz_lines_are_not_viz_candidates():
    from viz_ocr.stages.anchor import Anchor

    ppm = 10.0
    viz = {"text": "SANTOS", "box": [380, 370, 120, 30]}
    mrz_line = {"text": "P<PHLDELA<CRUZ<<JUAN<<<<", "box": [66, 760, 1100, 40]}
    kept = Anchor("anchor")._viz({"page_pad": 0.0}, [viz, mrz_line], ppm)
    assert kept == [viz]
