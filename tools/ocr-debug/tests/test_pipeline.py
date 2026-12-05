# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Run: .venv/bin/python -m unittest discover -s tests  (from tools/ocr-debug)."""
import io
import sys
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

import pipeline_mvp  # noqa: E402
import synth  # noqa: E402


class CheckDigits(unittest.TestCase):
    def test_icao_example(self):
        # ICAO 9303 part 3 example: L898902C3 -> 6, 740812 -> 2
        self.assertEqual(pipeline_mvp.check_digit("L898902C3"), "6")
        self.assertEqual(pipeline_mvp.check_digit("740812"), "2")

    def test_td3_roundtrip(self):
        l1, l2 = synth.td3("DELA CRUZ", "JUAN", "P1234567A", "PHL", "900115", "M", "300101")
        m = pipeline_mvp.parse_td3(l1, l2)
        self.assertTrue(all(m["check_digits_ok"].values()), m)
        self.assertEqual((m["surname"], m["given_names"]), ("DELA CRUZ", "JUAN"))


class Synthetic(unittest.TestCase):
    def run_img(self, **kw):
        img, _ = synth.render(**kw)
        buf = io.BytesIO()
        img.save(buf, "JPEG", quality=92)
        return pipeline_mvp.run(buf.getvalue(), yaml.safe_load((HERE / "config.yaml").read_text()))

    def test_upright(self):
        r = self.run_img()
        self.assertTrue(all(r["mrz"]["check_digits_ok"].values()))
        self.assertEqual(r["fields"]["middle_name"], "SANTOS")
        self.assertEqual(r["tier"], "mrz_ok+middle")

    def test_spanish_page_has_no_middle_name(self):
        r = self.run_img(surname="GARCIA LOPEZ", given="MARIA ELENA", doc="PAA123456", country="ESP")
        self.assertEqual(r["fields"]["issuing_state"], "ESP")
        self.assertIsNone(r["fields"]["middle_name"])
        self.assertIs(r["fields"]["middle_name_present"], False)

    def test_ph_empty_middle_name(self):
        r = self.run_img(middle="")
        self.assertIsNone(r["fields"]["middle_name"])
        self.assertIs(r["fields"]["middle_name_present"], False)

    def test_reject_nationality_and_dates(self):
        for t in ("FILIPINO", "ESPAÑOLA", "15 JAN 1990", "M", "P1234567A"):
            self.assertIsNotNone(pipeline_mvp._reject_middle(t, ["DELA CRUZ", "JUAN"], 0.75), t)
        self.assertIsNone(pipeline_mvp._reject_middle("SANTOS", ["DELA CRUZ", "JUAN"], 0.75))

    def test_rotated_180(self):
        r = self.run_img(rotate=180)
        self.assertEqual(r["fields"]["middle_name"], "SANTOS")


if __name__ == "__main__":
    unittest.main()
