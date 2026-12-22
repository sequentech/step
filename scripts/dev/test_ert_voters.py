# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Tests for scripts/dev/ert_voters.py, the ERT test voter file writer.

Every workbook here is synthetic and built in memory. The configuration is
shaped like rc.40's: four Posts, each the description of one area."""

import contextlib
import csv
import hashlib
import io
import tempfile
import unittest
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

from scripts.dev import ert_voters

MAIN_NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL_NS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG_NS = "http://schemas.openxmlformats.org/package/2006/relationships"

POSTS = {
    "BANGKOK PCG": "BANGKOK PE",
    "HONGKONG PCG": "HONG KONG PCG",
    "CANBERRA PE": "VANUATU",
    "MELBOURNE PCG": "AUSTRALIA",
}


def _column(index):
    name = ""
    index += 1
    while index:
        index, rest = divmod(index - 1, 26)
        name = chr(ord("A") + rest) + name
    return name


def xlsx(sheets, shared_strings=False):
    """A minimal .xlsx with `sheets` ({name: rows}), as Excel or Sheets writes it."""
    shared = []
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        entries, rels = [], []
        for number, (name, rows) in enumerate(sheets.items(), start=1):
            body = []
            for r, row in enumerate(rows, start=1):
                cells = []
                for c, value in enumerate(row):
                    ref = f"{_column(c)}{r}"
                    if isinstance(value, (int, float)):
                        cells.append(f'<c r="{ref}"><v>{value}</v></c>')
                    elif shared_strings:
                        shared.append(value)
                        cells.append(f'<c r="{ref}" t="s"><v>{len(shared) - 1}</v></c>')
                    else:
                        text = f"<is><t>{escape(value)}</t></is>"
                        cells.append(f'<c r="{ref}" t="inlineStr">{text}</c>')
                body.append(f'<row r="{r}">{"".join(cells)}</row>')
            archive.writestr(
                f"xl/worksheets/sheet{number}.xml",
                f'<worksheet xmlns="{MAIN_NS}">'
                f"<sheetData>{''.join(body)}</sheetData></worksheet>",
            )
            entries.append(
                f'<sheet name="{escape(name)}" sheetId="{number}" r:id="rId{number}"/>'
            )
            rels.append(
                f'<Relationship Id="rId{number}" '
                f'Type="{REL_NS}/worksheet" '
                f'Target="worksheets/sheet{number}.xml"/>'
            )
        archive.writestr(
            "xl/workbook.xml",
            f'<workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}">'
            f"<sheets>{''.join(entries)}</sheets></workbook>",
        )
        archive.writestr(
            "xl/_rels/workbook.xml.rels",
            f'<Relationships xmlns="{PKG_NS}">'
            f"{''.join(rels)}</Relationships>",
        )
        if shared:
            items = "".join(f"<si><t>{escape(s)}</t></si>" for s in shared)
            archive.writestr(
                "xl/sharedStrings.xml",
                f'<sst xmlns="{MAIN_NS}">'
                f"{items}</sst>",
            )
    return buffer.getvalue()


def configuration(posts=POSTS):
    return {
        "Elections": [["election_post", "alias", "name"]]
        + [[post, post, post] for post in posts],
        "Areas": [["name", "description"]]
        + [[area, post] for post, area in posts.items()],
    }


def ert_input(counts, extra=None):
    rows = [["area_name", "voters"]] + [[a, n] for a, n in counts.items()]
    sheets = {"ErtTestVoters": rows}
    sheets.update(extra or {})
    return sheets


EVERY_POST = {area: 2 for area in POSTS.values()}


class ReadingWorkbooks(unittest.TestCase):
    def test_reads_inline_and_shared_strings_and_numbers(self):
        for shared in (False, True):
            with tempfile.TemporaryDirectory() as folder:
                path = Path(folder) / "in.xlsx"
                path.write_bytes(xlsx(ert_input({"VANUATU": 3}), shared_strings=shared))
                self.assertEqual(
                    ert_voters.read_sheets(path),
                    {"ErtTestVoters": [["area_name", "voters"], ["VANUATU", "3"]]},
                )

    def test_a_file_that_is_not_a_workbook_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "in.xlsx"
            path.write_text("username,email\n", encoding="utf-8")
            with self.assertRaisesRegex(ert_voters.ErtVotersError, "not an .xlsx"):
                ert_voters.read_sheets(path)


class ConfiguredPosts(unittest.TestCase):
    def test_each_post_is_the_area_that_describes_it(self):
        self.assertEqual(ert_voters.configured_posts(_sheets(configuration())), POSTS)

    def test_a_post_with_no_area_is_refused(self):
        sheets = _sheets(configuration())
        sheets["Areas"] = sheets["Areas"][:-1]
        with self.assertRaisesRegex(ert_voters.ErtVotersError, "MELBOURNE PCG"):
            ert_voters.configured_posts(sheets)


class TheVoterFile(unittest.TestCase):
    def build(self, counts):
        return ert_voters.build(
            ert_voters.requested_counts(_sheets(ert_input(counts))), POSTS
        )

    def test_every_post_gets_synthetic_voters_in_its_area(self):
        result = self.build(EVERY_POST)
        rows = list(csv.DictReader(io.StringIO(result.csv_bytes.decode())))
        self.assertEqual(len(rows), 8)
        self.assertEqual(list(rows[0]), list(ert_voters.CSV_COLUMNS))
        self.assertEqual(
            {row["area_name"] for row in rows}, set(POSTS.values())
        )
        for row in rows:
            self.assertTrue(row["username"].startswith("ert-"))
            self.assertEqual(row["email"], f"{row['username']}@example.test")
        self.assertEqual(rows[0]["username"], "ert-australia-001")
        self.assertIn("ert-hong-kong-pcg-002", {row["username"] for row in rows})
        self.assertEqual(result.sha256, hashlib.sha256(result.csv_bytes).hexdigest())

    def test_the_same_input_writes_the_same_bytes(self):
        reordered = dict(reversed(list(EVERY_POST.items())))
        self.assertEqual(self.build(EVERY_POST), self.build(reordered))

    def test_a_post_without_test_voters_is_refused(self):
        counts = dict(EVERY_POST)
        del counts["VANUATU"]
        with self.assertRaisesRegex(ert_voters.ErtVotersError, "none for: CANBERRA PE"):
            self.build(counts)

    def test_an_area_that_is_not_configured_is_refused(self):
        with self.assertRaisesRegex(ert_voters.ErtVotersError, "MANILA"):
            self.build({**EVERY_POST, "MANILA": 1})


class TheErtInput(unittest.TestCase):
    def test_an_ordinary_voters_sheet_is_refused(self):
        roll = {"Voters": [["username", "email"], ["someone", "someone@example.org"]]}
        with self.assertRaisesRegex(
            ert_voters.ErtVotersError, "never from an ordinary"
        ):
            ert_voters.requested_counts(_sheets(ert_input(EVERY_POST, roll)))

    def test_only_counts_are_accepted_not_people(self):
        sheets = {"ErtTestVoters": [["username", "email", "area_name"]]}
        with self.assertRaisesRegex(ert_voters.ErtVotersError, "exactly the columns"):
            ert_voters.requested_counts(_sheets(sheets))

    def test_counts_must_be_whole_and_bounded(self):
        for bad in ("0", "-1", "two", "2.5", str(ert_voters.MAX_VOTERS_PER_AREA + 1)):
            with self.subTest(bad=bad), self.assertRaisesRegex(
                ert_voters.ErtVotersError, "whole number"
            ):
                ert_voters.requested_counts(_sheets(ert_input({"VANUATU": bad})))
        self.assertEqual(
            ert_voters.requested_counts(_sheets(ert_input({"VANUATU": "3.0"}))),
            {"VANUATU": 3},
        )

    def test_an_area_listed_twice_is_refused(self):
        rows = [["area_name", "voters"], ["VANUATU", 1], ["VANUATU", 2]]
        sheets = {"ErtTestVoters": rows}
        with self.assertRaisesRegex(ert_voters.ErtVotersError, "listed twice"):
            ert_voters.requested_counts(_sheets(sheets))


class TheTargetEvent(unittest.TestCase):
    def test_the_official_and_ftl_events_are_refused(self):
        for event in ("comelec", "comelec-tfl", "other-tfl"):
            with self.subTest(event=event), self.assertRaisesRegex(
                ert_voters.ErtVotersError, "only into the ERT event"
            ):
                ert_voters.check_target(event, "comelec")
        ert_voters.check_target("comelec-ert", "comelec")


class TheCommand(unittest.TestCase):
    def run_main(self, folder, counts, event="comelec-ert"):
        config = folder / "approved-copy.xlsx"
        config.write_bytes(xlsx(configuration(), shared_strings=True))
        source = folder / "ert.xlsx"
        source.write_bytes(xlsx(ert_input(counts)))
        out = folder / "ert-voters.csv"
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(
            io.StringIO()
        ):
            code = ert_voters.main(
                [
                    str(source),
                    "--configuration", str(config),
                    "--event", event,
                    "--official", "comelec",
                    "--out", str(out),
                ]
            )
        return code, out

    def test_writes_the_file_and_its_digest_and_rewrites_them_identically(self):
        with tempfile.TemporaryDirectory() as name:
            folder = Path(name)
            code, out = self.run_main(folder, EVERY_POST)
            self.assertEqual(code, 0)
            first = out.read_bytes()
            digest = (folder / "ert-voters.csv.sha256").read_text(encoding="utf-8")
            expected = f"{hashlib.sha256(first).hexdigest()}  ert-voters.csv\n"
            self.assertEqual(digest, expected)
            self.assertEqual(self.run_main(folder, EVERY_POST)[0], 0)
            self.assertEqual(out.read_bytes(), first)

    def test_writes_nothing_for_the_official_event(self):
        with tempfile.TemporaryDirectory() as name:
            code, out = self.run_main(Path(name), EVERY_POST, event="comelec")
            self.assertEqual(code, 1)
            self.assertFalse(out.exists())


def _sheets(sheets):
    """`sheets` read back through a real .xlsx, as the command reads them."""
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "workbook.xlsx"
        path.write_bytes(xlsx(sheets))
        return ert_voters.read_sheets(path)


if __name__ == "__main__":
    unittest.main()
