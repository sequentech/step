# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Write the synthetic test voter file for an ERT (readiness rehearsal) event.

ERT is its own election event, built from a distinct, higher approved revision
of the same approved content and approvers as the official event; it is never
the official or FTL signed package replayed. Its voters are not the official
roll: they come from this file, imported into the ERT event alone through the
Voters import with Required SHA-256 integrity (see the readiness guide,
"Execute ERT").

The input is an ERT-only workbook with one sheet, ``ErtTestVoters``, that says
how many test voters each area gets:

    area_name      | voters
    BANGKOK PE     | 3
    HONG KONG PCG  | 3

It names no person. Every voter written is synthetic by construction:
``ert-<area>-<n>`` at the reserved ``example.test`` domain. A workbook with an
ordinary ``Voters`` sheet is refused, so the official roll cannot be fed here
by mistake.

The configured Posts are read from a copy of the approved configuration
workbook: each ``Elections`` row's ``election_post`` and the ``Areas`` row
whose ``description`` names it. Every configured Post must get at least one
test voter, and an area that is not configured is refused.

The output is deterministic, so running it again writes the same bytes and the
same SHA-256, and importing it again names the same voters.

    python3 -m scripts.dev.ert_voters ERT_INPUT.xlsx \\
        --configuration APPROVED_COPY.xlsx \\
        --event comelec-ert --official comelec --out ert-voters.csv
"""

from __future__ import annotations

import argparse
import csv
import hashlib
import io
import re
import sys
import zipfile
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from xml.etree import ElementTree

ERT_SHEET = "ErtTestVoters"
ORDINARY_VOTERS_SHEET = "Voters"
ERT_COLUMNS = ("area_name", "voters")
CSV_COLUMNS = ("username", "email", "area_name")
USERNAME_PREFIX = "ert-"
# RFC 2606: never delivered, never anybody's address.
EMAIL_DOMAIN = "example.test"
# A rehearsal, not a census: a typo of an extra zero should not make 100k voters.
MAX_VOTERS_PER_AREA = 1000
FTL_SUFFIX = "-tfl"

_MAIN = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
_REL = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
_PKG_REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"


class ErtVotersError(ValueError):
    """The input or configuration cannot produce an ERT voter file."""


@dataclass(frozen=True)
class TestVoterFile:
    csv_bytes: bytes
    sha256: str
    per_area: Mapping[str, int]


# -- reading .xlsx with the standard library ----------------------------------


def _column_index(reference: str) -> int:
    letters = re.match(r"[A-Z]+", reference)
    if letters is None:
        raise ErtVotersError(f"cell reference '{reference}' has no column")
    index = 0
    for letter in letters.group(0):
        index = index * 26 + (ord(letter) - ord("A") + 1)
    return index - 1


def _cell_text(cell: ElementTree.Element, shared: Sequence[str]) -> str:
    kind = cell.get("t")
    if kind == "inlineStr":
        return "".join(t.text or "" for t in cell.iter(f"{_MAIN}t"))
    value = cell.find(f"{_MAIN}v")
    if value is None or value.text is None:
        return ""
    if kind == "s":
        return shared[int(value.text)]
    return value.text


def read_sheets(path: Path) -> dict[str, list[list[str]]]:
    """Every sheet of an .xlsx file as rows of cell text, by sheet name."""
    try:
        archive = zipfile.ZipFile(path)
    except (OSError, zipfile.BadZipFile) as error:
        raise ErtVotersError(f"{path} is not an .xlsx workbook: {error}") from error
    with archive:
        names = set(archive.namelist())
        shared: list[str] = []
        if "xl/sharedStrings.xml" in names:
            root = ElementTree.fromstring(archive.read("xl/sharedStrings.xml"))
            shared = [
                "".join(t.text or "" for t in item.iter(f"{_MAIN}t"))
                for item in root.iter(f"{_MAIN}si")
            ]
        rels = ElementTree.fromstring(archive.read("xl/_rels/workbook.xml.rels"))
        targets = {
            rel.get("Id"): rel.get("Target", "")
            for rel in rels.iter(f"{_PKG_REL}Relationship")
        }
        workbook = ElementTree.fromstring(archive.read("xl/workbook.xml"))
        sheets: dict[str, list[list[str]]] = {}
        for sheet in workbook.iter(f"{_MAIN}sheet"):
            target = targets.get(sheet.get(f"{_REL}id"), "").lstrip("/")
            member = target if target.startswith("xl/") else f"xl/{target}"
            root = ElementTree.fromstring(archive.read(member))
            rows: list[list[str]] = []
            for row in root.iter(f"{_MAIN}row"):
                cells: list[str] = []
                for cell in row.iter(f"{_MAIN}c"):
                    at = _column_index(cell.get("r", "A1"))
                    cells.extend([""] * (at - len(cells) + 1))
                    cells[at] = _cell_text(cell, shared).strip()
                rows.append(cells)
            sheets[sheet.get("name", "")] = rows
        return sheets


def _records(rows: list[list[str]], sheet: str) -> list[dict[str, str]]:
    """A sheet's rows as dicts by header, blank rows dropped."""
    if not rows:
        return []
    header = [name.strip() for name in rows[0]]
    records = []
    for number, row in enumerate(rows[1:], start=2):
        if not any(cell.strip() for cell in row):
            continue
        record = {
            name: (row[i] if i < len(row) else "") for i, name in enumerate(header)
        }
        record["__row__"] = f"{sheet} row {number}"
        records.append(record)
    return records


# -- the configured Posts ------------------------------------------------------


def configured_posts(sheets: Mapping[str, list[list[str]]]) -> dict[str, str]:
    """Each configured Post's area name, from the approved workbook copy."""
    if "Elections" not in sheets or "Areas" not in sheets:
        raise ErtVotersError(
            "the configuration workbook needs its Elections and Areas sheets"
        )
    posts = [
        record.get("election_post", "").strip()
        for record in _records(sheets["Elections"], "Elections")
    ]
    if not posts or any(not post for post in posts):
        raise ErtVotersError("every Elections row needs its election_post")
    area_of: dict[str, str] = {}
    for record in _records(sheets["Areas"], "Areas"):
        post = record.get("description", "").strip()
        name = record.get("name", "").strip()
        if post and name:
            if post in area_of and area_of[post] != name:
                raise ErtVotersError(
                    f"Post '{post}' is the description of two areas: "
                    f"'{area_of[post]}' and '{name}'"
                )
            area_of[post] = name
    missing = [post for post in posts if post not in area_of]
    if missing:
        raise ErtVotersError(
            "no area is configured for Post(s): " + ", ".join(sorted(set(missing)))
        )
    return {post: area_of[post] for post in posts}


# -- the ERT input -------------------------------------------------------------


def requested_counts(sheets: Mapping[str, list[list[str]]]) -> dict[str, int]:
    """How many test voters each area gets, from the ERT-only workbook."""
    if ORDINARY_VOTERS_SHEET in sheets:
        raise ErtVotersError(
            f"the ERT input has a '{ORDINARY_VOTERS_SHEET}' sheet: test voters come "
            f"only from '{ERT_SHEET}', never from an ordinary voter roll"
        )
    if ERT_SHEET not in sheets:
        raise ErtVotersError(f"the ERT input needs a '{ERT_SHEET}' sheet")
    rows = sheets[ERT_SHEET]
    header = [name.strip() for name in rows[0]] if rows else []
    if tuple(name for name in header if name) != ERT_COLUMNS:
        raise ErtVotersError(
            f"'{ERT_SHEET}' must have exactly the columns "
            f"{', '.join(ERT_COLUMNS)}; it has {', '.join(header) or 'none'}"
        )
    counts: dict[str, int] = {}
    for record in _records(rows, ERT_SHEET):
        area = record["area_name"].strip()
        text = record["voters"].strip()
        where = record["__row__"]
        if not area:
            raise ErtVotersError(f"{where}: area_name is empty")
        if area in counts:
            raise ErtVotersError(f"{where}: area '{area}' is listed twice")
        # A spreadsheet stores a typed 3 as "3" or "3.0".
        count = int(float(text)) if re.fullmatch(r"\d+(\.0+)?", text) else -1
        if not 1 <= count <= MAX_VOTERS_PER_AREA:
            raise ErtVotersError(
                f"{where}: voters must be a whole number from 1 to "
                f"{MAX_VOTERS_PER_AREA}, not '{text}'"
            )
        counts[area] = count
    return counts


# -- the file ------------------------------------------------------------------


def _slug(area: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", area.lower()).strip("-")
    if not slug:
        raise ErtVotersError(
            f"area '{area}' has no letters or digits to name voters by"
        )
    return slug


def check_target(event: str, official: str) -> None:
    """The file is for the ERT event: never the official event or its FTL event."""
    event, official = event.strip(), official.strip()
    if not event or not official:
        raise ErtVotersError("name both the ERT event and the official event")
    if event in {official, f"{official}{FTL_SUFFIX}"} or event.endswith(FTL_SUFFIX):
        raise ErtVotersError(
            f"'{event}' is the official or FTL event; ERT test voters are "
            "imported only into the ERT event"
        )


def build(
    counts: Mapping[str, int], posts: Mapping[str, str]
) -> TestVoterFile:
    """The CSV for `counts`, checked against every configured Post's area."""
    configured = set(posts.values())
    unknown = sorted(set(counts) - configured)
    if unknown:
        raise ErtVotersError(
            "not a configured Post's area: " + ", ".join(unknown)
        )
    uncovered = sorted(post for post, area in posts.items() if area not in counts)
    if uncovered:
        raise ErtVotersError(
            "every configured Post needs ERT test voters; none for: "
            + ", ".join(uncovered)
        )
    slugs: dict[str, str] = {}
    for area in counts:
        slug = _slug(area)
        if slug in slugs.values():
            raise ErtVotersError(f"areas '{area}' and another name voters alike")
        slugs[area] = slug

    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(CSV_COLUMNS)
    for area in sorted(counts):
        width = max(3, len(str(counts[area])))
        for number in range(1, counts[area] + 1):
            username = f"{USERNAME_PREFIX}{slugs[area]}-{number:0{width}d}"
            writer.writerow((username, f"{username}@{EMAIL_DOMAIN}", area))
    data = out.getvalue().encode("utf-8")
    return TestVoterFile(
        csv_bytes=data,
        sha256=hashlib.sha256(data).hexdigest(),
        per_area={area: counts[area] for area in sorted(counts)},
    )


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("ert_input", type=Path, help="the ERT-only .xlsx workbook")
    parser.add_argument(
        "--configuration",
        type=Path,
        required=True,
        help="a copy of the approved configuration workbook (.xlsx)",
    )
    parser.add_argument("--event", required=True, help="the ERT event's external id")
    parser.add_argument(
        "--official", required=True, help="the official event's external id"
    )
    parser.add_argument("--out", type=Path, required=True, help="the CSV to write")
    args = parser.parse_args(argv)
    try:
        check_target(args.event, args.official)
        posts = configured_posts(read_sheets(args.configuration))
        counts = requested_counts(read_sheets(args.ert_input))
        result = build(counts, posts)
    except ErtVotersError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    args.out.write_bytes(result.csv_bytes)
    digest = args.out.with_name(args.out.name + ".sha256")
    digest.write_text(f"{result.sha256}  {args.out.name}\n", encoding="utf-8")
    print(f"ERT event {args.event}: {sum(result.per_area.values())} test voters")
    for area, count in result.per_area.items():
        print(f"  {area}: {count}")
    print(f"{args.out}  sha256 {result.sha256}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
