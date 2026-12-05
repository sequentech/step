# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""Pipeline tests on synthetic images only (never real documents)."""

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
