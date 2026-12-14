# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

import json
import struct
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

import record_pc08 as pc08


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def png(width=120, height=180, extra=b""):
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        pc08.PNG_MAGIC + chunk(b"IHDR", header) + extra
        + chunk(b"IDAT", zlib.compress(bytes((1 + width * 3) * height))) + chunk(b"IEND", b"")
    )


class RecordPc08Tests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = self.root / pc08.PNG_PATH
        self.source.parent.mkdir(parents=True)
        self.source.write_bytes(png())
        self.output = self.root / "case"

    def run_xml(self, case=pc08.CASE, status="PASS", keyword="And " + pc08.KEYWORD,
                source="/workspace/scripts/e2e/robot/battery/portal/cast-dialogs.robot"):
        report = ET.Element("robot")
        suite = ET.SubElement(report, "suite", source=source)
        test = ET.SubElement(suite, "test", name=case)
        step = ET.SubElement(test, "kw", name=keyword, owner="PortalVoter")
        ET.SubElement(step, "arg").text = "private-request-details-do-not-copy"
        ET.SubElement(step, "status", status=status)
        ET.SubElement(test, "status", status=status)
        ET.ElementTree(report).write(self.root / "output.xml")

    def test_records_only_the_actual_pc08_browser_capture(self):
        self.run_xml()
        self.assertTrue(pc08.record(self.root, self.output, "a" * 40))
        manifest = json.loads((self.output / "run.json").read_text())
        self.assertEqual(manifest["caseId"], "pc08-voting-portal-ballot")
        self.assertEqual(manifest["artifacts"], [
            {"label": "Actual browser capture", "path": "ballot-screen.png", "kind": "png"}
        ])
        self.assertNotIn("private-request-details-do-not-copy", json.dumps(manifest))
        self.assertEqual((self.output / "ballot-screen.png").read_bytes(), self.source.read_bytes())

    def test_fails_closed_for_other_cases_or_old_full_page_capture(self):
        for changes in [
            {"case": "Unrelated voter case"},
            {"source": "/workspace/other/cast-dialogs.robot"},
            {"status": "FAIL"},
            {"keyword": "And a screenshot named demo-PC-08/02-voting-screen-candidates is saved"},
        ]:
            with self.subTest(changes=changes):
                self.run_xml(**changes)
                self.assertFalse(pc08.record(self.root, self.output, "a" * 40))
                self.assertFalse(self.output.exists())

    def test_rejects_metadata_full_viewport_or_altered_png(self):
        self.run_xml()
        for image in [
            png(height=900),
            png(extra=chunk(b"tEXt", b"comment\x00private")),
            png() + b"trailing raw bytes",
            png()[:-1],
        ]:
            with self.subTest(size=len(image)):
                self.source.write_bytes(image)
                with self.assertRaisesRegex(ValueError, "capture"):
                    pc08.record(self.root, self.output, "a" * 40)
                self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
