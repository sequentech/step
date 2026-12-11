# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Join the reviewed field index, the battery evidence maps and Robot verdicts.

The denominator is every release/10.1 row of election-configuration-fields.md,
read at run time. Each evidence entry names a Robot case; its verdict comes from
the executed output.xml files: PASS, FAIL, SKIP, NOT RUN (the case exists but
no output holds it, or no library keyword below it ran, as in a --dryrun
output) or MISSING (no such case).

A row is verified only by a PASS of an observed or read-back case. Unreachable
rows are their own class, never verified. Cases outside the declared run scope
(lanes not run, browser cases not tagged pr on a PR run) are NOT RUN in their
own column.

Denominator drift fails in every mode. --strict also fails on schema errors,
MISSING cases, rows or discrete values without an entry, invalid family files,
missing or empty lane outputs, and any in-scope case, row or value that did not
PASS.
"""

import argparse
import itertools
import json
import re
import sys
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
INDEX = ROOT / "docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md"
BATTERY = ROOT / "scripts/e2e/robot/battery"
EXPECTED_ROWS, EXPECTED_SCOPES, EXPECTED_DOMAINS, EXPECTED_LEVELS = 224, 34, 96, 225
LAYERS = {
    "portal-behaviour", "service-behaviour", "tally-behaviour", "core-library",
    "import-persistence-publication-contract", "admin-authoring", "expected-refusal",
}  # fmt: skip
STATES = ("observed", "read-back", "unreachable", "configured-only")
CASE_STATES = {"observed", "read-back"}
KINDS = {"configurable", "container", "alias", "output", "immutable"}
LANES = ("core", "stack", "browser")
KEYWORD_TYPES = {"KEYWORD", "SETUP", "TEARDOWN"}
VERDICTS = ("PASS", "FAIL", "SKIP", "NOT RUN", "MISSING")
ROW_CLASSES = (
    "verified", "unreachable", "known defect", "failed", "skipped", "not run in scope",
    "outside run scope", "missing case", "no entry",
)  # fmt: skip
SOURCE_LINE = re.compile(r"[\w./-]+\.\w+:\d+")
LEVEL = re.compile(r"`([^`]+)`")


@dataclass
class RunScope:
    """Which lanes this run executed, and which browser cases."""

    lanes: tuple = LANES
    browser_set: str = "all"

    def label(self):
        lanes = ", ".join(self.lanes) or "none"
        if "browser" in self.lanes and self.browser_set == "pr":
            return f"PR subset: lanes {lanes}; browser cases tagged pr only"
        return f"lanes {lanes}" + ("; every browser case" if "browser" in self.lanes else "")

    def includes(self, tags):
        lane = next((tag[5:] for tag in tags if tag.startswith("lane-")), None)
        if lane not in self.lanes:
            return False
        return lane != "browser" or self.browser_set == "all" or "pr" in tags


@dataclass
class Case:
    verdict: str
    tags: list = field(default_factory=list)
    in_scope: bool = True

    @property
    def known_defect(self):
        return "known-defect" in self.tags


def index_rows(path=INDEX, excluded=None):
    """Release/10.1 rows; rows found only on OVCS are counted into `excluded`."""
    rows, scope = [], None
    for line in path.read_text().splitlines():
        match = re.match(r"Scope `([^`]+)`", line)
        if match:
            scope = match.group(1)
            continue
        if not line.startswith("| `"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if "[10.1]" not in cells[3]:
            if excluded is not None:
                excluded[scope] = excluded.get(scope, 0) + 1
            continue
        values = cells[1]
        discrete, note = release_levels(values)
        rows.append(dict(scope=scope, field=cells[0].strip("`"), values=values,
                         discrete=discrete, partition_note=note, source=cells[3]))  # fmt: skip
    return rows


def release_levels(cell):
    """The finite release/10.1 levels of a "Declared values" cell, and any prose beside them.

    A branch-labelled cell ("10.1 `a`, `b` / OVCS `a`, `b`, `c`") keeps the 10.1
    part. A single backticked name is a type, not a finite domain.
    """
    part = cell
    if "/ OVCS" in cell:
        part = cell.split("/ OVCS", 1)[0]
    elif cell.startswith("OVCS") and "/ 10.1" in cell:
        part = cell.split("/ 10.1", 1)[1]
    part = re.sub(r"^10\.1\s*", "", part.strip())
    levels = LEVEL.findall(part)
    if len(levels) < 2:
        return [], ""
    note = LEVEL.sub("", part).replace(",", " ").strip(" ()")
    return levels, re.sub(r"\s+", " ", note)


def relative(source):
    text = str(source).replace("\\", "/")
    marker = text.find("scripts/e2e/robot/")
    return text[marker:] if marker >= 0 else text


_SUITES = {}


def suite_cases(suite_path):
    """Test names and tags in a suite file, read with Robot's own parser."""
    if suite_path not in _SUITES:
        from robot.api import TestSuite

        path = ROOT / suite_path
        if not path.is_file():
            _SUITES[suite_path] = None
        else:
            suite = TestSuite.from_file_system(str(path))
            _SUITES[suite_path] = {t.name: [str(tag) for tag in t.tags] for t in suite.all_tests}
    return _SUITES[suite_path]


def read_outputs(outputs):
    """Verdicts per (suite, case), and how many tests each output really executed.

    A --dryrun output marks tests PASS while every keyword is NOT RUN; such a
    test counts as NOT RUN. An output Robot cannot read, such as one cut off
    when its run died, holds the reading error instead of a count.
    """
    from robot.api import ExecutionResult
    from robot.errors import DataError

    verdicts, executed = {}, {}
    for output in outputs:
        try:
            result = ExecutionResult(str(output))
        except DataError as error:
            executed[str(output)] = str(error).splitlines()[0][:300]
            continue
        count = 0
        for test in result.suite.all_tests:
            steps = [test.setup, *test.body, test.teardown]
            status = test.status if any_leaf_ran(steps) else "NOT RUN"
            count += status in ("PASS", "FAIL", "SKIP")
            verdicts[(relative(test.source), test.name)] = status
        executed[str(output)] = count
    return verdicts, executed


def any_leaf_ran(items):
    """Whether any library keyword below these steps really ran.

    In a --dryrun output user keywords and control structures report PASS while
    every library keyword below them is NOT RUN; statements such as RETURN
    report PASS too, so only keyword calls count.
    """
    for item in items:
        if not item or not hasattr(item, "status"):
            continue
        children = [child for child in getattr(item, "body", []) if hasattr(child, "status")]
        if children:
            if any_leaf_ran(children):
                return True
        elif getattr(item, "type", "") in KEYWORD_TYPES and item.status in ("PASS", "FAIL", "SKIP"):
            return True
    return False


def output_lane(path):
    name = Path(path).parent.name
    return name if name in LANES else None


def output_problems(outputs, executed, scope):
    problems = []
    if not outputs:
        problems.append("No Robot output.xml was given, so no case can be verified")
    for output, count in executed.items():
        if isinstance(count, str):
            problems.append(
                f"Lane {output_lane(output) or 'unknown'}: {output} is unreadable, "
                f"probably cut off when its run died ({count})"
            )
        elif count == 0:
            problems.append(f"{output} holds no executed test (empty or --dryrun)")
    present = {output_lane(output) for output in outputs}
    for lane in scope.lanes:
        if lane not in present:
            problems.append(f"Lane {lane} was required in this run but has no output.xml")
    return problems


def case_of(suite, case, verdicts, scope):
    if not suite or not case:
        return None
    cases = suite_cases(suite)
    if cases is None or case not in cases:
        return Case("MISSING", in_scope=True)
    tags = cases[case]
    verdict = verdicts.get((suite, case), "NOT RUN")
    return Case(verdict, tags, scope.includes(tags) or verdict != "NOT RUN")


def load_evidence(base=BATTERY):
    entries, errors = [], []
    for path in sorted(base.glob("*/evidence.json")):
        try:
            data = json.loads(path.read_text())
        except json.JSONDecodeError as error:
            errors.append(f"{relative(path)}: not JSON ({error})")
            continue
        if not isinstance(data, list):
            errors.append(f"{relative(path)}: must be a JSON list")
            continue
        entries += [dict(entry, origin=f"{relative(path)}#{n}") for n, entry in enumerate(data)]
    return entries, errors


def entry_errors(entry, known):
    where = entry["origin"]
    errors = [f"{where}: {key} must be text" for key in
              ("scope", "field", "value", "layer", "state", "kind", "rationale")
              if not isinstance(entry.get(key), str)]  # fmt: skip
    if errors:
        return errors
    if (entry["scope"], entry["field"]) not in known:
        errors.append(f"{where}: {entry['scope']}.{entry['field']} is not a 10.1 index row")
    if entry["layer"] not in LAYERS:
        errors.append(f"{where}: unknown layer {entry['layer']}")
    if entry["state"] not in STATES:
        errors.append(f"{where}: unknown state {entry['state']}")
    if entry["kind"] not in KINDS:
        errors.append(f"{where}: unknown kind {entry['kind']}")
    if entry["state"] == "unreachable" and not SOURCE_LINE.search(entry["rationale"]):
        errors.append(f"{where}: an unreachable entry needs a file:line rationale")
    if entry["state"] != "unreachable" and not (entry.get("suite") and entry.get("case")):
        errors.append(f"{where}: {entry['state']} needs a suite and a case")
    return errors


def entry_class(entry):
    """The class one evidence entry gives its row."""
    if entry["state"] == "unreachable":
        return "unreachable"
    case = entry.get("case_result")
    if entry["state"] not in CASE_STATES or case is None:
        return "no entry"
    if case.verdict == "MISSING":
        return "missing case"
    if not case.in_scope:
        return "outside run scope"
    if case.verdict == "PASS":
        return "known defect" if case.known_defect else "verified"
    if case.verdict == "FAIL":
        return "known defect" if case.known_defect else "failed"
    if case.verdict == "SKIP":
        return "skipped"
    return "not run in scope"


def row_class(entries):
    classes = {entry_class(entry) for entry in entries}
    return next((name for name in ROW_CLASSES if name in classes), "no entry")


def check_family(path, verdicts, scope):
    """Five real factors, all feasible pairs in rows, matched controls, four corners."""
    errors, failures, where = [], [], relative(path)
    try:
        family = json.loads(path.read_text())
    except json.JSONDecodeError as error:
        return {"family": where, "errors": [f"{where}: not JSON ({error})"], "failures": []}
    factors = family.get("factors") or []
    names = [factor.get("name") for factor in factors]
    if len(factors) != 5 or len(set(names)) != 5:
        errors.append(f"{where}: a family needs exactly five distinct factors")
    levels = {f.get("name"): [json.dumps(level) for level in f.get("levels") or []] for f in factors}
    for name, values in levels.items():
        if len(values) < 2:
            errors.append(f"{where}: factor {name} needs at least two levels")
    if not family.get("fixed_intention"):
        errors.append(f"{where}: missing fixed_intention")
    suite = family.get("suite")
    rows = {row.get("id"): row for row in family.get("rows") or []}
    settings, row_verdicts = {}, {}

    def require(kind, identifier, case_suite, case):
        result = case_of(case_suite, case, verdicts, scope)
        if result is None or result.verdict == "MISSING":
            errors.append(f"{where}: {kind} {identifier} names no existing case")
            return "MISSING"
        if result.in_scope and result.verdict != "PASS":
            failures.append(f"{where}: {kind} {identifier} ({case}) is {result.verdict}")
        return result.verdict if result.in_scope else "NOT RUN (outside run scope)"

    for identifier, row in rows.items():
        given = row.get("settings") or {}
        if set(given) != set(names):
            errors.append(f"{where}: row {identifier} must set every factor")
        settings[identifier] = {k: json.dumps(v) for k, v in given.items()}
        for name, value in settings[identifier].items():
            if name in levels and value not in levels[name]:
                errors.append(f"{where}: row {identifier} uses undeclared level {value} of {name}")
        if not row.get("expected"):
            errors.append(f"{where}: row {identifier} has no literal expected outcome")
        if row.get("state") not in ("configured", "read back", "observed", "unreachable"):
            errors.append(f"{where}: row {identifier} has state {row.get('state')!r}")
        row_verdicts[identifier] = require("row", identifier, row.get("suite", suite), row.get("case"))
    open_settings, open_rules = {}, []
    for row in family.get("open_rules") or []:
        identifier, given = row.get("id"), row.get("settings") or {}
        if identifier in rows or identifier in open_settings:
            errors.append(f"{where}: open rule {identifier} repeats a row id")
        if set(given) != set(names):
            errors.append(f"{where}: open rule {identifier} must set every factor")
        open_settings[identifier] = {k: json.dumps(v) for k, v in given.items()}
        case = case_of(row.get("suite", suite), row.get("case"), verdicts, scope)
        if case is None or case.verdict == "MISSING":
            errors.append(f"{where}: open rule {identifier} names no existing case")
        verdict = "MISSING" if case is None else case.verdict if case.in_scope else "NOT RUN (outside run scope)"
        question = row.get("question") or row.get("expected") or ""
        open_rules.append(dict(id=identifier, case=row.get("case"), question=question, verdict=verdict))
    infeasible = [
        {k: json.dumps(v) for k, v in item.get("factors", {}).items()}
        for item in family.get("infeasible_pairs") or []
        if item.get("reason")
    ]
    pairs = []
    for first, second in itertools.combinations(names, 2):
        for a, b in itertools.product(levels.get(first, []), levels.get(second, [])):
            present = sorted(
                (i for i, s in settings.items() if s.get(first) == a and s.get(second) == b),
                key=lambda i: (len(i), i),
            )
            excused = {first: a, second: b} in infeasible
            undecided = sorted(
                i for i, s in open_settings.items() if s.get(first) == a and s.get(second) == b
            )
            pairs.append(dict(factors=[first, second], levels=[a, b], rows=present,
                              open_rules=undecided, infeasible=excused))  # fmt: skip
            if not present and not excused and not undecided:
                errors.append(f"{where}: pair {first}={a}, {second}={b} is in no row")
    for control in family.get("matched_controls") or []:
        one, two = settings.get(control.get("row")), settings.get(control.get("partner"))
        if {control.get("row"), control.get("partner")} & set(open_settings):
            errors.append(f"{where}: matched control {control.get('row')} uses an open-rule row")
            continue
        if one is None or two is None:
            errors.append(f"{where}: matched control {control} names unknown rows")
            continue
        different = sorted(k for k in names if one.get(k) != two.get(k))
        if different != [control.get("factor")]:
            errors.append(f"{where}: rows {control['row']} and {control['partner']} differ in {different}")
        if not control.get("must_differ") or not control.get("must_equal"):
            errors.append(f"{where}: matched control {control['row']} needs must_differ and must_equal")
    if not family.get("four_corners"):
        errors.append(f"{where}: no four-corner interaction")
    for corner in family.get("four_corners") or []:
        pair, ids = corner.get("factors") or [], corner.get("rows") or []
        chosen = [settings.get(i) for i in ids]
        if len(pair) != 2 or len(ids) != 4 or None in chosen:
            errors.append(f"{where}: four-corner {corner} needs two factors and four known rows")
            continue
        others = {json.dumps({k: v for k, v in s.items() if k not in pair}, sort_keys=True) for s in chosen}
        corners = {(s[pair[0]], s[pair[1]]) for s in chosen}
        if len(others) != 1 or len(corners) != 4:
            errors.append(f"{where}: four-corner on {pair} must vary only those two factors over four cells")
    refusals = []
    for refusal in family.get("refusals") or []:
        verdict = require("refusal", refusal.get("case"), refusal.get("suite", suite), refusal.get("case"))
        refusals.append(dict(refusal, verdict=verdict))
    return {
        "family": where, "name": family.get("name"), "factors": names, "errors": errors,
        "failures": failures, "rows": row_verdicts, "pairs": pairs, "refusals": refusals,
        "open_rules": open_rules,
    }  # fmt: skip


def build_report(outputs, scope, base=BATTERY):
    excluded = {}
    rows = index_rows(excluded=excluded)
    known = {(row["scope"], row["field"]) for row in rows}
    scopes = {row["scope"] for row in rows}
    problems, failures = [], []
    domains = [row for row in rows if row["discrete"]]
    levels = sum(len(row["discrete"]) for row in domains)
    if (len(rows), len(scopes), len(domains), levels) != (
        EXPECTED_ROWS, EXPECTED_SCOPES, EXPECTED_DOMAINS, EXPECTED_LEVELS
    ):  # fmt: skip
        problems.append(
            f"The reviewed index now has {len(rows)} rows in {len(scopes)} scopes with "
            f"{len(domains)} finite domains and {levels} levels, not {EXPECTED_ROWS}, "
            f"{EXPECTED_SCOPES}, {EXPECTED_DOMAINS} and {EXPECTED_LEVELS}"
        )
    verdicts, executed = read_outputs(outputs)
    failures += output_problems(outputs, executed, scope)
    entries, errors = load_evidence(base)
    problems += errors
    by_row = defaultdict(list)
    for entry in entries:
        entry_problems = entry_errors(entry, known)
        problems += entry_problems
        if entry_problems:
            continue
        entry["case_result"] = case_of(entry.get("suite"), entry.get("case"), verdicts, scope)
        entry["class"] = entry_class(entry)
        if entry["class"] == "missing case":
            problems.append(f"{entry['origin']}: case {entry['case']!r} is not in {entry['suite']}")
        elif entry["class"] in ("failed", "skipped", "not run in scope", "known defect"):
            failures.append(f"{entry['origin']}: {entry['case']!r} is {entry['case_result'].verdict}")
        by_row[(entry["scope"], entry["field"])].append(entry)
    report_rows = []
    for row in rows:
        mine = by_row.get((row["scope"], row["field"]), [])
        name = f"{row['scope']}.{row['field']}"
        row["class"] = row_class(mine)
        if not any(e["state"] in CASE_STATES | {"unreachable"} for e in mine):
            problems.append(f"{name}: no observed, read-back or unreachable entry")
        elif row["class"] not in ("verified", "unreachable", "outside run scope"):
            failures.append(f"{name}: not verified ({row['class']})")
        field_unreachable = any(e["state"] == "unreachable" and e["value"] in ("", "*") for e in mine)
        values = {}
        for value in row["discrete"]:
            matching = [e for e in mine if e["value"] == value]
            values[value] = "unreachable" if field_unreachable else row_class(matching)
            if values[value] == "no entry":
                problems.append(f"{name}: value {value} has no case, refusal or rationale")
            elif values[value] not in ("verified", "unreachable", "outside run scope"):
                failures.append(f"{name}: value {value} not verified ({values[value]})")
        report_rows.append(dict(row, entries=mine, value_classes=values))
    families = [check_family(path, verdicts, scope) for path in sorted(base.glob("*/family.json"))]
    for family in families:
        problems += family["errors"]
        failures += family["failures"]
    report = summarize(report_rows, families, problems, failures, outputs, scope)
    report["index"] = {
        "path": str(INDEX.relative_to(ROOT)),
        "release_rows": len(rows),
        "release_scopes": len(scopes),
        "finite_domains": len(domains),
        "release_levels": levels,
        "expected": {"rows": EXPECTED_ROWS, "scopes": EXPECTED_SCOPES,
                     "domains": EXPECTED_DOMAINS, "levels": EXPECTED_LEVELS},  # fmt: skip
        "excluded_ovcs_only_rows": sum(excluded.values()),
        "rows_per_scope": dict(sorted(Counter(row["scope"] for row in rows).items())),
    }
    report["outputs"] = {str(path): executed.get(str(path), 0) for path in outputs}
    return report


def summarize(rows, families, problems, failures, outputs, scope):
    by_class = Counter(row["class"] for row in rows)
    by_scope = defaultdict(Counter)
    by_state = {state: Counter() for state in STATES}
    by_layer = {layer: Counter() for layer in sorted(LAYERS)}
    defects = []
    for row in rows:
        by_scope[row["scope"]]["rows"] += 1
        by_scope[row["scope"]][row["class"]] += 1
        for entry in row["entries"]:
            case = entry.get("case_result")
            if case is None:
                verdict = "no case"
            elif case.in_scope:
                verdict = case.verdict
            else:
                verdict = "outside run scope"
            by_state[entry["state"]][verdict] += 1
            by_layer[entry["layer"]][verdict] += 1
            if case is not None and case.known_defect and case.verdict == "FAIL":
                defects.append(entry)
    totals = {
        "has a case": sum(
            1 for r in rows
            if any(e.get("case_result") and e["case_result"].verdict != "MISSING" for e in r["entries"])
        ),
        "case executed": sum(
            1 for r in rows
            if any(e.get("case_result") and e["case_result"].verdict in ("PASS", "FAIL", "SKIP")
                   for e in r["entries"])
        ),
        "verified (case passed)": by_class["verified"],
        "unreachable (rationale only)": by_class["unreachable"],
    }  # fmt: skip
    return {
        "denominator": len(rows),
        "scope": scope.label(),
        "totals": totals,
        "rows_by_class": {name: by_class.get(name, 0) for name in ROW_CLASSES},
        "entries_by_state_and_verdict": {state: dict(c) for state, c in by_state.items()},
        "entries_by_layer_and_verdict": {layer: dict(c) for layer, c in by_layer.items()},
        "scopes": {s: dict(c) for s, c in sorted(by_scope.items())},
        "known_defects": [{k: e[k] for k in ("scope", "field", "value", "suite", "case")} for e in defects],
        "open_rules": [dict(r, family=f["family"]) for f in families for r in f.get("open_rules", [])],
        "rows": rows,
        "families": families,
        "problems": problems,
        "failures": failures,
    }


def markdown(report):
    index = report["index"]
    lines = [
        "# Configuration battery coverage", "",
        f"Denominator: **{report['denominator']}** release/10.1 rows in {index['release_scopes']} scopes, "
        f"with **{index['finite_domains']}** finite domains and **{index['release_levels']}** release "
        f"levels, read at run time from `{index['path']}` (pinned {index['expected']['rows']} / "
        f"{index['expected']['scopes']} / {index['expected']['domains']} / {index['expected']['levels']}; "
        f"{index['excluded_ovcs_only_rows']} OVCS-only rows excluded). "
        "Evidence entries never form a denominator.", "",
        f"Run scope: **{report['scope']}**. Cases outside it are NOT RUN in their own column.", "",
        "Robot outputs (executed tests): "
        + (", ".join(f"`{p}` ({n})" for p, n in report["outputs"].items()) or "none") + ".", "",
        "| " + " | ".join(report["totals"]) + " |",
        "| --- " * len(report["totals"]) + "|",
        "| " + " | ".join(str(v) for v in report["totals"].values()) + " |", "",
        "A row is verified only by a passing observed or read-back case; unreachable rows are "
        "counted apart and never verified.", "",
        "## Rows by class", "",
        "| " + " | ".join(ROW_CLASSES) + " |", "| --- " * len(ROW_CLASSES) + "|",
        "| " + " | ".join(str(report["rows_by_class"][c]) for c in ROW_CLASSES) + " |", "",
        "## Evidence entries by declared state and verdict", "",
    ]  # fmt: skip
    columns = (*VERDICTS, "outside run scope", "no case")
    lines += ["| State | " + " | ".join(columns) + " |", "| --- " * (len(columns) + 1) + "|"]
    for state, counts in report["entries_by_state_and_verdict"].items():
        lines.append(f"| {state} | " + " | ".join(str(counts.get(c, 0)) for c in columns) + " |")
    lines += ["", "## Evidence entries by layer and verdict", "",
              "| Layer | " + " | ".join(columns) + " |", "| --- " * (len(columns) + 1) + "|"]  # fmt: skip
    for layer, counts in report["entries_by_layer_and_verdict"].items():
        lines.append(f"| {layer} | " + " | ".join(str(counts.get(c, 0)) for c in columns) + " |")
    lines += ["", "## Scopes", "", "| Scope | Rows | " + " | ".join(ROW_CLASSES) + " |",
              "| --- " * (len(ROW_CLASSES) + 2) + "|"]  # fmt: skip
    for scope, counts in report["scopes"].items():
        cells = [str(counts.get("rows", 0))] + [str(counts.get(c, 0)) for c in ROW_CLASSES]
        lines.append(f"| `{scope}` | " + " | ".join(cells) + " |")
    if report["known_defects"]:
        lines += ["", "## Known functional defects (failing, not coverage)", ""]
        lines += [f"- `{d['scope']}.{d['field']}` = {d['value']}: {d['case']} ({d['suite']})"
                  for d in report["known_defects"]]  # fmt: skip
    lines += ["", "## Fields", "",
              "| Scope | Field | Row class | Value | Layer | State | Verdict | Robot case or rationale |",
              "| --- | --- | --- | --- | --- | --- | --- | --- |"]  # fmt: skip
    for row in report["rows"]:
        head = f"| `{row['scope']}` | `{row['field']}` | {row['class']} "
        if not row["entries"]:
            lines.append(head + "| | | | | |")
        for entry in row["entries"]:
            case = entry.get("case_result")
            verdict = "" if case is None else (case.verdict if case.in_scope else "NOT RUN (outside run scope)")
            detail = entry["rationale"] if entry["state"] == "unreachable" else entry.get("case", "")
            lines.append(
                head + f"| {entry['value']} | {entry['layer']} | {entry['state']} | {verdict} | {detail} |"
            )
        for value, value_class in row["value_classes"].items():
            if value_class not in ("verified", "unreachable"):
                lines.append(head + f"| {value} | | | {value_class} | declared value |")
    for family in report["families"]:
        lines += ["", f"## Family {family.get('name') or family['family']}", "",
                  "A pair listed with rows only co-occurs there; matched controls and four corners "
                  "carry the effect evidence.", ""]  # fmt: skip
        lines += [f"- Row {row}: {verdict}" for row, verdict in family.get("rows", {}).items()]
        for pair in family.get("pairs", []):
            if pair["rows"]:
                where = ", ".join(pair["rows"])
            elif pair["open_rules"]:
                where = "present, open rule (" + ", ".join(pair["open_rules"]) + ")"
            else:
                where = "infeasible" if pair["infeasible"] else "absent"
            lines.append(f"- Pair {pair['factors'][0]}={pair['levels'][0]} with "
                         f"{pair['factors'][1]}={pair['levels'][1]}: {where}")  # fmt: skip
        lines += [f"- Refusal: {r.get('case')}: {r['verdict']}" for r in family.get("refusals", [])]
        if family.get("open_rules"):
            lines += ["", "Needs a product decision (open rules: recorded behaviour, never coverage):", ""]
            lines += [f"- {r['id']}: {r['question']} (case {r['case']!r}: {r['verdict']})"
                      for r in family["open_rules"]]  # fmt: skip
    lines += ["", f"## Structural problems ({len(report['problems'])})", ""]
    lines += [f"- {problem}" for problem in report["problems"]] or ["None."]
    lines += ["", f"## Not verified in this run's scope ({len(report['failures'])})", ""]
    lines += [f"- {failure}" for failure in report["failures"]] or ["None."]
    return "\n".join(lines) + "\n"


def serializable(value):
    if isinstance(value, Case):
        return {"verdict": value.verdict, "in_scope": value.in_scope, "known_defect": value.known_defect}
    return str(value)


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--strict", action="store_true")
    mode.add_argument("--report-only", action="store_true")
    parser.add_argument("--report-dir", type=Path, required=True)
    parser.add_argument("--robot-output", type=Path, action="append", default=[])
    parser.add_argument("--require-lanes", default=",".join(LANES),
                        help="comma-separated lanes this run executed: core, stack, browser")  # fmt: skip
    parser.add_argument("--browser-set", choices=("pr", "all"), default="all")
    options = parser.parse_args(arguments)
    lanes = tuple(lane for lane in options.require_lanes.split(",") if lane)
    unknown = set(lanes) - set(LANES)
    if unknown:
        parser.error(f"unknown lanes {sorted(unknown)}")
    scope = RunScope(lanes, options.browser_set)
    report = build_report([p for p in options.robot_output if p.is_file()], scope)
    options.report_dir.mkdir(parents=True, exist_ok=True)
    (options.report_dir / "coverage.json").write_text(json.dumps(report, indent=2, default=serializable))
    (options.report_dir / "coverage.md").write_text(markdown(report))
    totals = report["totals"]
    print(
        f"Coverage of {report['denominator']} rows ({report['scope']}): "
        + ", ".join(f"{value} {name}" for name, value in totals.items())
        + f"; {len(report['problems'])} structural problems, {len(report['failures'])} not verified, "
        f"{len(report['open_rules'])} open rules awaiting a product decision. "
        f"Report: {options.report_dir / 'coverage.md'}"
    )
    index = report["index"]
    actual = (index["release_rows"], index["release_scopes"], index["finite_domains"], index["release_levels"])
    if actual != (EXPECTED_ROWS, EXPECTED_SCOPES, EXPECTED_DOMAINS, EXPECTED_LEVELS):
        print(f"The reviewed index drifted: {index}", file=sys.stderr)
        return 1
    if options.strict and (report["problems"] or report["failures"]):
        for line in report["problems"] + report["failures"]:
            print(line, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
