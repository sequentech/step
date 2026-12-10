# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Join the reviewed field index, the battery evidence maps and Robot verdicts.

The denominator is every release/10.1 row of election-configuration-fields.md.
Each evidence entry names a Robot case; its verdict comes from the executed
output.xml files: PASS, FAIL, SKIP, NOT RUN (the case exists but no output
holds it) or MISSING (no such case). Only PASS counts as verified. Observed,
read-back and unreachable are reported apart and never merged.

--strict fails on: denominator drift, schema errors, MISSING cases, index rows
without an observed/read-back/unreachable entry, discrete values without an
entry, and invalid family.json files. NOT RUN alone never fails it.
"""

import argparse
import itertools
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
INDEX = ROOT / "docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md"
BATTERY = ROOT / "scripts/e2e/robot/battery"
EXPECTED_ROWS, EXPECTED_SCOPES = 224, 34
LAYERS = {
    "portal-behaviour", "service-behaviour", "tally-behaviour", "core-library",
    "import-persistence-publication-contract", "admin-authoring", "expected-refusal",
}  # fmt: skip
STATES = ("observed", "read-back", "unreachable", "configured-only")
COUNTING = {"observed", "read-back", "unreachable"}
KINDS = {"configurable", "container", "alias", "output", "immutable"}
VERDICTS = ("PASS", "FAIL", "SKIP", "NOT RUN", "MISSING")
SOURCE_LINE = re.compile(r"[\w./-]+\.\w+:\d+")
DISCRETE = re.compile(r"^`[^`]+`(?:,\s*`[^`]+`)+$")


def index_rows(path=INDEX):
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
            continue
        values = cells[1]
        discrete = re.findall(r"`([^`]+)`", values) if DISCRETE.match(values) else []
        rows.append(dict(scope=scope, field=cells[0].strip("`"), values=values, discrete=discrete))
    return rows


def relative(source):
    text = str(source).replace("\\", "/")
    marker = text.find("scripts/e2e/robot/")
    return text[marker:] if marker >= 0 else text


def suite_cases(suite_path, cache={}):
    """Test names and tags in a suite file, read with Robot's own parser."""
    if suite_path not in cache:
        from robot.api import TestSuite

        path = ROOT / suite_path
        if not path.is_file():
            cache[suite_path] = None
        else:
            suite = TestSuite.from_file_system(str(path))
            cache[suite_path] = {test.name: [str(tag) for tag in test.tags] for test in suite.all_tests}
    return cache[suite_path]


def robot_verdicts(outputs):
    from robot.api import ExecutionResult

    verdicts = {}
    for output in outputs:
        result = ExecutionResult(str(output))
        for test in result.suite.all_tests:
            steps = [item for item in test.body if hasattr(item, "status")]
            dry_run = test.status == "PASS" and steps and all(s.status == "NOT RUN" for s in steps)
            status = "NOT RUN" if dry_run else test.status
            verdicts[(relative(test.source), test.name)] = (status, [str(t) for t in test.tags])
    return verdicts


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
        for number, entry in enumerate(data):
            entry = dict(entry, origin=f"{relative(path)}#{number}")
            entries.append(entry)
    return entries, errors


def entry_errors(entry, known):
    where = entry["origin"]
    errors = []
    for key in ("scope", "field", "value", "layer", "state", "kind", "rationale"):
        if not isinstance(entry.get(key), str):
            errors.append(f"{where}: {key} must be text")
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


def verdict_of(suite, case, verdicts):
    if not suite or not case:
        return "NONE", []
    cases = suite_cases(suite)
    if cases is None or case not in cases:
        return "MISSING", []
    if (suite, case) in verdicts:
        return verdicts[(suite, case)]
    return "NOT RUN", cases[case]


def check_family(path, verdicts):
    """Five real factors, all feasible pairs in rows, matched controls, four corners."""
    errors, where = [], relative(path)
    try:
        family = json.loads(path.read_text())
    except json.JSONDecodeError as error:
        return {"family": where, "errors": [f"{where}: not JSON ({error})"]}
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
    settings = {}
    row_verdicts = {}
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
        verdict, _ = verdict_of(row.get("suite", suite), row.get("case"), verdicts)
        row_verdicts[identifier] = verdict
        if verdict in ("MISSING", "NONE"):
            errors.append(f"{where}: row {identifier} names no existing case")
    infeasible = [
        {k: json.dumps(v) for k, v in item.get("factors", {}).items()}
        for item in family.get("infeasible_pairs") or []
        if item.get("reason")
    ]
    pairs = []
    for first, second in itertools.combinations(names, 2):
        for a, b in itertools.product(levels.get(first, []), levels.get(second, [])):
            present = sorted(i for i, s in settings.items() if s.get(first) == a and s.get(second) == b)
            excused = {first: a, second: b} in infeasible
            pairs.append(dict(factors=[first, second], levels=[a, b], rows=present, infeasible=excused))
            if not present and not excused:
                errors.append(f"{where}: pair {first}={a}, {second}={b} is in no row")
    for control in family.get("matched_controls") or []:
        one, two = settings.get(control.get("row")), settings.get(control.get("partner"))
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
        verdict, _ = verdict_of(refusal.get("suite", suite), refusal.get("case"), verdicts)
        refusals.append(dict(refusal, verdict=verdict))
        if verdict in ("MISSING", "NONE"):
            errors.append(f"{where}: refusal case {refusal.get('case')!r} does not exist")
    return {
        "family": where, "name": family.get("name"), "factors": names, "errors": errors,
        "rows": row_verdicts, "pairs": pairs, "refusals": refusals,
    }  # fmt: skip


def build_report(outputs):
    rows = index_rows()
    known = {(row["scope"], row["field"]) for row in rows}
    problems = []
    scopes = {row["scope"] for row in rows}
    if (len(rows), len(scopes)) != (EXPECTED_ROWS, EXPECTED_SCOPES):
        problems.append(
            f"The reviewed index now has {len(rows)} rows in {len(scopes)} scopes, "
            f"not {EXPECTED_ROWS} in {EXPECTED_SCOPES}"
        )
    verdicts = robot_verdicts(outputs)
    entries, errors = load_evidence()
    problems += errors
    by_row = defaultdict(list)
    for entry in entries:
        entry_problems = entry_errors(entry, known)
        problems += entry_problems
        if entry_problems:
            continue
        verdict, tags = verdict_of(entry.get("suite"), entry.get("case"), verdicts)
        entry["verdict"] = verdict
        entry["known_defect"] = "known-defect" in tags
        if verdict == "MISSING":
            problems.append(f"{entry['origin']}: case {entry['case']!r} is not in {entry['suite']}")
        by_row[(entry["scope"], entry["field"])].append(entry)
    report_rows = []
    for row in rows:
        mine = by_row.get((row["scope"], row["field"]), [])
        counting = [e for e in mine if e["state"] in COUNTING]
        if not counting:
            problems.append(f"{row['scope']}.{row['field']}: no observed, read-back or unreachable entry")
        field_unreachable = any(e["state"] == "unreachable" and e["value"] in ("", "*") for e in mine)
        uncovered = [
            value for value in row["discrete"]
            if not field_unreachable and not any(e["value"] == value and e["state"] in COUNTING for e in mine)
        ]  # fmt: skip
        for value in uncovered:
            problems.append(f"{row['scope']}.{row['field']}: value {value} has no case, refusal or rationale")
        report_rows.append(dict(row, entries=mine, uncovered_values=uncovered))
    families = [check_family(path, verdicts) for path in sorted(BATTERY.glob("*/family.json"))]
    for family in families:
        problems += family["errors"]
    return summarize(report_rows, families, problems, outputs)


def row_status(row):
    entries = [e for e in row["entries"] if e["state"] in COUNTING]
    return dict(
        has_case=any(e.get("verdict") not in (None, "MISSING", "NONE") for e in entries),
        executed=any(e.get("verdict") in ("PASS", "FAIL", "SKIP") for e in entries),
        passed=any(e.get("verdict") == "PASS" and not e["known_defect"] for e in entries)
        or any(e["state"] == "unreachable" and e.get("verdict") in (None, "NONE", "PASS") for e in entries),
    )


def summarize(rows, families, problems, outputs):
    totals = Counter()
    by_state = {state: Counter() for state in STATES}
    by_scope = defaultdict(Counter)
    defects = []
    for row in rows:
        status = row_status(row)
        row.update(status)
        for key, value in status.items():
            totals[key] += value
            by_scope[row["scope"]][key] += value
        by_scope[row["scope"]]["rows"] += 1
        for entry in row["entries"]:
            by_state[entry["state"]][entry.get("verdict") or "NONE"] += 1
            if entry["known_defect"] and entry.get("verdict") == "FAIL":
                defects.append(entry)
    return {
        "denominator": len(rows),
        "outputs": [str(path) for path in outputs],
        "totals": dict(totals),
        "entries_by_state_and_verdict": {state: dict(counts) for state, counts in by_state.items()},
        "scopes": {scope: dict(counts) for scope, counts in sorted(by_scope.items())},
        "known_defects": [{k: e[k] for k in ("scope", "field", "value", "suite", "case")} for e in defects],
        "rows": rows,
        "families": families,
        "problems": problems,
    }


def markdown(report):
    totals = report["totals"]
    lines = [
        "# Configuration battery coverage", "",
        f"Denominator: **{report['denominator']}** release/10.1 rows of the reviewed field index.", "",
        f"Robot outputs joined: {len(report['outputs']) or 'none (every case is NOT RUN)'}.", "",
        "| Rows with a case | Case executed | Case passed or unreachable with rationale |",
        "| --- | --- | --- |",
        f"| {totals.get('has_case', 0)} | {totals.get('executed', 0)} | {totals.get('passed', 0)} |", "",
        "Only PASS counts as verified. Unreachable rows need a source rationale, not a run.", "",
        "## Entries by declared state and verdict", "",
        "| State | " + " | ".join(VERDICTS) + " | No case |",
        "| --- |" + " --- |" * (len(VERDICTS) + 1),
    ]  # fmt: skip
    for state, counts in report["entries_by_state_and_verdict"].items():
        cells = [str(counts.get(v, 0)) for v in VERDICTS] + [str(counts.get("NONE", 0))]
        lines.append(f"| {state} | " + " | ".join(cells) + " |")
    lines += ["", "## Scopes", "", "| Scope | Rows | With a case | Executed | Passed |", "| --- | --- | --- | --- | --- |"]
    for scope, counts in report["scopes"].items():
        lines.append(
            f"| `{scope}` | {counts.get('rows', 0)} | {counts.get('has_case', 0)} | "
            f"{counts.get('executed', 0)} | {counts.get('passed', 0)} |"
        )
    if report["known_defects"]:
        lines += ["", "## Known defects (failing, not coverage)", ""]
        lines += [f"- `{d['scope']}.{d['field']}` = {d['value']}: {d['case']} ({d['suite']})" for d in report["known_defects"]]
    lines += ["", "## Fields", "", "| Scope | Field | Value | Layer | State | Verdict | Robot case |", "| --- | --- | --- | --- | --- | --- | --- |"]
    for row in report["rows"]:
        if not row["entries"]:
            lines.append(f"| `{row['scope']}` | `{row['field']}` | | | **no entry** | | |")
        for entry in row["entries"]:
            verdict = entry.get("verdict", "")
            if entry["known_defect"]:
                verdict += " (known defect)"
            lines.append(
                f"| `{row['scope']}` | `{row['field']}` | {entry['value']} | {entry['layer']} | "
                f"{entry['state']} | {verdict} | {entry.get('case', '')} |"
            )
    for family in report["families"]:
        lines += ["", f"## Family {family.get('name') or family['family']}", "",
                  "A pair listed with rows only co-occurs there; matched controls and four corners carry the effect evidence.", ""]
        lines += [f"- Row {row}: {verdict}" for row, verdict in family.get("rows", {}).items()]
        for pair in family.get("pairs", []):
            state = "infeasible" if pair["infeasible"] else (", ".join(pair["rows"]) or "absent")
            lines.append(f"- Pair {pair['factors'][0]}={pair['levels'][0]} with {pair['factors'][1]}={pair['levels'][1]}: {state}")
        lines += [f"- Refusal: {r.get('case')}: {r['verdict']}" for r in family.get("refusals", [])]
    lines += ["", f"## Problems ({len(report['problems'])})", ""]
    lines += [f"- {problem}" for problem in report["problems"]] or ["None."]
    return "\n".join(lines) + "\n"


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--strict", action="store_true")
    mode.add_argument("--report-only", action="store_true")
    parser.add_argument("--report-dir", type=Path, required=True)
    parser.add_argument("--robot-output", type=Path, action="append", default=[])
    options = parser.parse_args(arguments)
    report = build_report([path for path in options.robot_output if path.is_file()])
    options.report_dir.mkdir(parents=True, exist_ok=True)
    (options.report_dir / "coverage.json").write_text(json.dumps(report, indent=2, default=str))
    (options.report_dir / "coverage.md").write_text(markdown(report))
    totals = report["totals"]
    print(
        f"Coverage of {report['denominator']} rows: {totals.get('has_case', 0)} with a case, "
        f"{totals.get('executed', 0)} executed, {totals.get('passed', 0)} passed; "
        f"{len(report['problems'])} problems. Report: {options.report_dir / 'coverage.md'}"
    )
    if options.strict and report["problems"]:
        for problem in report["problems"]:
            print(problem, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
