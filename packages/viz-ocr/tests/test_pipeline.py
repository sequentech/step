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
    if mid["value"] == "PEÑA":
        assert r["tier"] != "A"  # restored, not emitted by the recogniser


TOOL_DIR = os.environ.get("VIZ_OCR_TOOL_DIR") or os.path.join(
    os.path.dirname(__file__), "..", "..", "..", "tools", "ocr-debug")


@pytest.mark.skipif(not os.path.exists(os.path.join(TOOL_DIR, "synth.py")),
                    reason="tools/ocr-debug/synth.py not present on this branch")
@pytest.mark.parametrize("middle,expect", [("SANTOS", "SANTOS"), ("PEÑA", "PEÑA")])
def test_tool_synth_page(middle, expect):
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
    img, _ = mod.render(middle=middle)
    buf = io.BytesIO()
    img.save(buf, format="JPEG", quality=92)
    r = viz_ocr.run(buf.getvalue(), debug=False)
    mid = r["fields"]["middle_name"]
    assert mid["value"] == expect, r["stages"]
    if "Ñ" in expect:
        assert r["tier"] != "A"
    else:
        assert r["tier"] == "A"
