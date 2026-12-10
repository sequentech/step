# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Backtest harness on fake captures with a stub pipeline (synthetic values only)."""
import json
import re

import backtest

TRUTH = {"surname": "DELA CRUZ", "given_names": "JUAN", "middle_name": "SANTOS",
         "date_of_birth": "1990-01-15", "document_number": "P1234567A", "nationality": "PHL"}


def _res(tier="A", **over):
    f = {**TRUTH, "middle_name_present": True, **over}
    return {"tier": tier, "fields": f, "image": {"w": 1280, "h": 720},
            "mrz": {"nationality": "PHL", "check_digits_ok": {"a": True, "b": True, "c": True, "d": True}}}


def _cap(root, cid, before, label=None, ua="Mozilla/5.0 (iPhone; CPU iPhone OS 17_0)"):
    d = root / cid
    d.mkdir(parents=True)
    (d / "input.jpg").write_bytes(cid.encode())
    (d / "meta.json").write_text(json.dumps({"user_agent": ua}))
    (d / "result.json").write_text(json.dumps(before))
    if label is not None:
        (d / "label.json").write_text(json.dumps({"fields": label}))


def test_backtest_flags_regression_and_stays_anonymous(tmp_path):
    caps, out = tmp_path / "captures", tmp_path / "backtest"
    _cap(caps, "c1", _res(), TRUTH)
    _cap(caps, "c2", _res("C", middle_name=None, middle_name_present=None), {**TRUTH, "middle_name": None})
    _cap(caps, "c3", _res("B"))
    new = {b"c1": _res("B", middle_name="SANTO"),  # regression on a labelled field
           b"c2": _res("A", middle_name=None, middle_name_present=False),  # fixed: labelled none
           b"c3": _res("B")}
    rep = backtest.run_backtest(caps, out, progress=lambda *_: None,
                                run_pipeline=lambda img, _: new[img])
    rows = {r["id"]: r for r in rep["rows"]}
    assert rows["c1"]["regressions"] == ["middle_name"] and "tier-down" in rows["c1"]["flags"]
    assert rows["c2"]["fixed"] == ["middle_name"] and rows["c2"]["label_match"]["middle_name"] is True
    assert not rows["c3"]["labelled"] and rows["c3"]["device"] == "iphone"
    assert rep["regressions"] == 1 and rep["per_field"]["middle_name"] == {"n": 2, "ok": 1}
    pj, pm = backtest.write(rep, out)
    text = pj.read_text() + pm.read_text()
    for v in TRUTH.values():  # no field value ever leaves
        assert v not in text and v.replace(" ", "") not in text
    assert "SANTO" not in text and not re.search(r"19\d\d", text.replace(rep["created"], ""))

    # Second run compares with the first backtest as baseline: c1 still regressed vs its
    # baseline? No: baseline already saw it failing, so it is no longer a new regression.
    rep2 = backtest.run_backtest(caps, out, progress=lambda *_: None,
                                 run_pipeline=lambda img, _: new[img])
    assert rep2["baseline"] == pj.name and rep2["regressions"] == 0


def test_field_match_rules():
    pred = {"middle_present": False, "middle_name": None, "date_of_birth": "1990-01-15",
            "surname": "Peña", "document_number": "P1234567A"}
    assert backtest.field_match("middle_name", "N/A", pred)
    assert backtest.field_match("middle_name", None, pred)
    assert not backtest.field_match("middle_name", "SANTOS", pred)
    assert backtest.field_match("date_of_birth", "15 JAN 1990", pred)
    assert backtest.field_match("date_of_birth", "900115", pred)
    assert backtest.field_match("surname", "PENA", pred)
    assert backtest.ua_class("Mozilla/5.0 (Linux; Android 14; SM-X710) Safari") == "android-tablet"


def test_backtest_both_side_by_side(tmp_path):
    caps, out = tmp_path / "captures", tmp_path / "backtest"
    _cap(caps, "c1", _res(), TRUTH)
    _cap(caps, "c2", _res(), {**TRUTH, "middle_name": "N/A"})
    seen = []

    def rust(img, mrz):
        seen.append(mrz is not None)
        r = _res("B") if img == b"c1" else _res("A", middle_name=None, middle_name_present=False)
        return dict(r, pipeline="rust 0.1", rust={}, reasons=["mid_low_conf", "DELA CRUZ free text"],
                    timings_ms={"total": 812.4}, image={"w": 1, "h": 1, "cap_height_px": 31.6},
                    calibration={"surname": {"distance": 0}, "given_names": {"distance": 2}})

    rep = backtest.run_backtest(caps, out, progress=lambda *_: None, pipeline="both",
                                run_pipeline=lambda img, choice: _res("A"), run_rust=rust)
    assert all(seen)  # rust gets the Python MRZ as `expect`
    rows = {r["id"]: r for r in rep["rows"]}
    assert rows["c1"]["pipes"]["rust"] == {
        "tier": "B", "middle_present": True, "middle_match": True, "error": False,
        "mrz_checks": [4, 4], "calib_exact": [1, 2], "ms_total": 812.4, "cap_height_px": 31.6,
        "reasons": ["mid_low_conf", "DELA CRUZ free text"]}
    assert rows["c1"]["pipes"]["viz_ocr"]["mrz_checks"] == [4, 4]
    assert "reasons" not in rows["c1"]["pipes"]["viz_ocr"]
    assert rows["c2"]["pipes"]["viz_ocr"]["middle_match"] is False
    assert rows["c2"]["pipes"]["rust"]["middle_match"] is True
    md = backtest.summary_md(rep)
    assert "viz_ocr vs rust" in md and "rust: tiers A/B/C 1/1/0" in md
    assert "| 1/2 | 812 | 32 |" in md
    anon = backtest.anon_table(rep)
    assert "mid_low_conf" in anon and "free text" not in anon and "T 1/2 32 812 mid_low_conf" in anon
    for v in TRUTH.values():
        assert v not in md and v not in anon


def test_expect_from_mrz_only_verified():
    import app

    m = {"surname": "DELA CRUZ", "given_names": "JUAN", "date_of_birth": "900115",
         "document_number": "P1234567A",
         "check_digits_ok": {"date_of_birth": True, "document_number": False}}
    e = app.expect_from_mrz(m)
    assert e == {"surname": "DELA CRUZ", "given_names": "JUAN", "date_of_birth": "900115",
                 "document_number": None}
    assert app.expect_from_mrz(None) == dict.fromkeys(e)
