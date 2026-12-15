# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Join the reviewed field index, the battery evidence maps and Robot verdicts.

The denominator is every row of election-configuration-fields.md that the
product under test has (common/product.py: OVCS rows link the OVCS revision in
their source cell, release/10.1 rows the 10.1 one), with that branch's levels of
its finite domain, read at run time. Rows only the other branch has are outside
it, and evidence for them is a structural problem. Cases tagged
`product:<the other product>`, and evidence or family entries whose `product` is
the other product, are left out: that product's run checks them. Each evidence entry names a Robot case; its verdict comes from
the executed output.xml files: PASS, FAIL, SKIP, NOT RUN (the case exists but
no output holds it, or no library keyword below it ran, as in a --dryrun
output) or MISSING (no such case).

A row is verified only by a PASS of an observed or read-back case. Unreachable
rows are their own class, never verified. Cases outside the declared run scope
(lanes not run, browser cases not tagged pr on a PR run) are NOT RUN in their
own column.

Every row ends in exactly one state (ROW_STATES): covered by named passing
cases with their lane and observation, unsupported with a reason and a source
line, or a failing state. A configurable value that is only stored and read
back, refused, or passed only in the core lane where integration is required,
is never covered. A shared row whose OVCS reader or writer differs from the
release's needs a passing case that names its OVCS binding.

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
sys.path.insert(0, str(ROOT))
from scripts.e2e.robot.battery.common import product as products  # noqa: E402

INDEX = ROOT / "docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md"
BATTERY = ROOT / "scripts/e2e/robot/battery"
ROOT_INDEX = INDEX
# The product under test, its branch label in the index, and the other product's case tag.
PRODUCT = products.product()
BRANCHES = {"ovcs": "OVCS", "release-10.1": "10.1"}
BRANCH = BRANCHES[PRODUCT]
# Rows, scopes, finite domains and levels of each branch's denominator (the branch's own copy of
# the index: the 10.1 copy reads the same 10.1 numbers).
EXPECTED_BY_PRODUCT = {"ovcs": (246, 38, 113, 260), "release-10.1": (224, 34, 96, 225)}
EXPECTED_DEFAULT = EXPECTED_BY_PRODUCT[PRODUCT]
EXPECTED = EXPECTED_DEFAULT
EXPECTED_ROWS, EXPECTED_SCOPES, EXPECTED_DOMAINS, EXPECTED_LEVELS = EXPECTED_DEFAULT
BRANCH_LINK = re.compile(r"\[(OVCS|10\.1)\]\(https://github\.com/sequentech/step/blob/\w+/([^)#\s]+)(?:#L\d+)?\)")
# A binding under these packages is a portal binding: only a browser case observes it.
PORTAL_PACKAGES = re.compile(r"^packages/(admin-portal|voting-portal|ui-essentials|ui-core)/")
LAYERS = {
    "portal-behaviour", "service-behaviour", "tally-behaviour", "core-library",
    "import-persistence-publication-contract", "admin-authoring", "expected-refusal",
}  # fmt: skip
STATES = ("observed", "read-back", "unreachable", "configured-only")
CASE_STATES = {"observed", "read-back"}
KINDS = {"configurable", "container", "alias", "output", "immutable", "derived"}
# The integration account counts only cases of these lanes, whatever the row's kind.
INTEGRATION_LANES = {"stack", "browser"}
# Why an `unreachable` entry's row or value cannot be observed on the stack or in a portal. Only
# such an entry takes a row or value out of the integration account.
NO_READER = ("no-behaviour-reader", "no-release-reader")
# A storage credit: a case that writes and reads back, or shows that the setting changes nothing.
STORAGE_CREDITS = ("storage", "ignored-path")
# A finite level the product always refuses: its passing refusal is its behaviour, beside an accepted level.
REFUSED_LEVEL = "refused-level"
CREDITS = ("behaviour", REFUSED_LEVEL) + STORAGE_CREDITS
INACCESSIBLE_REASONS = ("no-behaviour-reader", "no-release-reader", "no-release-writer", "not-exposed-on-service-or-portal",
                        "external-system-not-in-stack")  # fmt: skip
EXTERNAL_SYSTEM = "external-system-not-in-stack"
# The systems outside the release stack an `external-system-not-in-stack` entry may name.
EXTERNAL_SYSTEMS = ("telephony provider", "SMS provider", "email provider")
# A family row's `layer`: where its case checks the row. Every row needs one.
FAMILY_LAYERS = ("core", "service", "portal")
# The lane tag a family row's case carries for each layer.
FAMILY_LANES = {"core": "lane-core", "service": "lane-stack", "portal": "lane-browser"}
LANES = ("core", "stack", "browser")
KEYWORD_TYPES = {"KEYWORD", "SETUP", "TEARDOWN"}
STANDARD_LIBRARIES = {"BuiltIn", "Collections", "DateTime", "Dialogs", "OperatingSystem", "Process",
                      "Screenshot", "String", "Telnet", "XML"}  # fmt: skip
# BuiltIn keywords --dryrun executes rather than marking NOT RUN.
DRY_RUN_EXECUTED = re.compile(
    r"^(Run Keyword.*|Run Keywords|Repeat Keyword|Wait Until Keyword Succeeds|Import (Library|Resource|Variables)"
    r"|Set Library Search Order|Keyword Should Exist)$",
    re.I,
)
VERDICTS = ("PASS", "FAIL", "SKIP", "NOT RUN", "MISSING")
ROW_CLASSES = (
    "verified", "unreachable", "known defect", "failed", "skipped", "not run in scope",
    "outside run scope", "missing case", "no entry",
)  # fmt: skip
# What the strongest entry of a row or level shows, strongest first. A refusal, by the
# import or by the core library, shows only that an invalid value is refused.
EVIDENCE_CLASSES = ("behaviour", "admin authoring only", "refusal only", "read-back only", "none")
BEHAVIOUR_LAYERS = {"portal-behaviour", "service-behaviour", "tally-behaviour", "core-library"}
# An import refusal's value is 'refused: "<value>"'; a core-library refusal's is
# 'core-library refusal reason: "<value>"', so it cannot stand for the import's.
REFUSAL_VALUE = re.compile(r"^(refused|core-library refusal reason)\b")
# The one state each row and each finite level ends in. Only the first three never fail.
ROW_STATES = (
    "covered", "storage contract, behaviour unsupported", "storage contract, container",
    "refused, accepted counterpart covered", "outside run scope", "no evidence", "missing case",
    "failed", "known defect", "skipped", "not run in scope", "stored only", "unsupported, no storage case",
    "refusal only", "core only", "value gap", "binding not verified",
)  # fmt: skip
PASSING_STATES = ("covered", "storage contract, behaviour unsupported", "storage contract, container",
                  "refused, accepted counterpart covered", "outside run scope")
FAILING_CLASSES = ("missing case", "failed", "known defect", "skipped", "not run in scope")
VERDICT_RANK = ("FAIL", "SKIP", "PASS", "NOT RUN")
SUPPLEMENTARY = "coverage/supplementary.json"
SOURCE_LINE = re.compile(r"([\w./-]+\.\w+):(\d+)(?:-(\d+))?")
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
        if not runs_here(tags):
            return False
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


def runs_here(tags):
    """Whether the product under test runs a case with these tags (no product:<other> tag)."""
    return f"{products.TAG_PREFIX}{products.other(PRODUCT)}" not in [str(tag) for tag in tags]


def for_this_product(item):
    """An evidence or family entry without `product`, or naming the product under test."""
    return item.get("product") in (None, PRODUCT)


def index_rows(path=None, excluded=None, branch=None):
    """The rows of one branch (the product under test's by default); rows of the other branch only are
    counted into `excluded`.

    Each row also carries `bindings`, the branch's reader and writer files, and
    `binding_changed`, true for a row of both branches whose files differ.
    """
    rows, scope = [], None
    branch = BRANCH if branch is None else branch
    other = "10.1" if branch == "OVCS" else "OVCS"
    for line in (path or INDEX).read_text().splitlines():
        match = re.match(r"Scope `([^`]+)`", line)
        if match:
            scope = match.group(1)
            continue
        if not line.startswith("| `"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if f"[{branch}]" not in cells[3]:
            if excluded is not None:
                excluded[scope] = excluded.get(scope, 0) + 1
            continue
        values = cells[1]
        discrete, note = branch_levels(values, branch)
        links = BRANCH_LINK.findall(" ".join(cells[4:7]))
        mine = sorted({path for name, path in links if name == branch})
        theirs = sorted({path for name, path in links if name == other})
        shared = f"[{other}]" in cells[3]
        rows.append(dict(scope=scope, field=cells[0].strip("`"), values=values,
                         discrete=discrete, partition_note=note, source=cells[3],
                         bindings=mine, binding_changed=bool(shared and mine and mine != theirs),
                         readers=sorted({path for name, path in BRANCH_LINK.findall(cells[4]) if name == branch})))  # fmt: skip
    return rows


def release_levels(cell):
    """The finite release/10.1 levels of a "Declared values" cell, and any prose beside them."""
    return branch_levels(cell, "10.1")


def branch_levels(cell, branch=None):
    """The finite levels of one branch in a "Declared values" cell, and any prose beside them.

    A branch-labelled cell ("10.1 `a`, `b` / OVCS `a`, `b`, `c`") keeps that
    branch's part. A single backticked name is a type, not a finite domain.
    """
    branch = BRANCH if branch is None else branch
    part = cell
    if "/ OVCS" in cell:
        part = cell.split("/ OVCS", 1)[1 if branch == "OVCS" else 0]
    elif cell.startswith("OVCS") and "/ 10.1" in cell:
        part = cell.split("/ 10.1", 1)[0 if branch == "OVCS" else 1]
    part = re.sub(r"^(10\.1|OVCS)\s*", "", part.strip())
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


def read_outputs(outputs, runs=None):
    """Verdicts per (suite, case), and how many tests each output really executed.

    A --dryrun output marks tests PASS while every keyword is NOT RUN; such a
    test counts as NOT RUN. An output Robot cannot read, such as one cut off
    when its run died, holds the reading error instead of a count. A case found
    in several outputs keeps its worst verdict; `runs`, when given, collects
    the outputs that executed each case.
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
            key = (relative(test.source), test.name)
            if status in ("PASS", "FAIL", "SKIP") and runs is not None:
                runs.setdefault(key, []).append(str(output))
            earlier = verdicts.get(key)
            if earlier is None or VERDICT_RANK.index(status) < VERDICT_RANK.index(earlier):
                verdicts[key] = status
        executed[str(output)] = count
    return verdicts, executed


def any_leaf_ran(items):
    """Whether any library keyword below these steps really ran.

    In a --dryrun output user keywords and control structures report PASS while
    every library keyword below them is NOT RUN; statements such as RETURN
    report PASS too, so only keyword calls count. The dry run does execute the
    Run Keyword family, which then reports PASS without running its argument,
    so those never count, nor do calls of unknown keywords. A standard library
    keyword that passed is not evidence either; one that skipped or failed is,
    because the dry run leaves Skip and Fail NOT RUN.
    """
    for item in items:
        if not item or not hasattr(item, "status"):
            continue
        children = [child for child in getattr(item, "body", []) if hasattr(child, "status")]
        if children:
            if any_leaf_ran(children):
                return True
        elif getattr(item, "type", "") in KEYWORD_TYPES and leaf_ran(item):
            return True
    return False


def leaf_ran(keyword):
    owner = getattr(keyword, "owner", None)
    if not owner or (owner == "BuiltIn" and DRY_RUN_EXECUTED.match(keyword.name or "")):
        return False
    if owner in STANDARD_LIBRARIES:
        return keyword.status in ("FAIL", "SKIP")
    return keyword.status in ("PASS", "FAIL", "SKIP")


def output_lane(path):
    name = Path(path).parent.name
    return name if name in LANES else None


def output_problems(outputs, executed, scope, labels=None):
    problems = []
    if not outputs:
        problems.append("No Robot output.xml was given, so no case can be verified")
    for output, count in executed.items():
        where = (labels or {}).get(output) or f"Lane {output_lane(output) or 'unknown'}"
        if isinstance(count, str):
            problems.append(f"{where}: {output} is unreadable, probably cut off when its run died ({count})")
        elif count == 0:
            problems.append(f"{where}: {output} holds no executed test (empty or --dryrun)")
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


def entry_errors(entry, known, bindings=None):
    where = entry["origin"]
    errors = [f"{where}: {key} must be text" for key in
              ("scope", "field", "value", "layer", "state", "kind", "rationale")
              if not isinstance(entry.get(key), str)]  # fmt: skip
    if errors:
        return errors
    if (entry["scope"], entry["field"]) not in known:
        errors.append(f"{where}: {entry['scope']}.{entry['field']} is not {_an(BRANCH)} index row, so it is "
                      "outside the denominator")  # fmt: skip
    binding = entry.get("binding")
    if binding is not None:
        name = f"{entry['scope']}.{entry['field']}"
        if not isinstance(binding, str) or not (ROOT / binding).is_file():
            errors.append(f"{where}: binding {binding!r} is not a file of the repository")
        elif bindings is not None and binding not in bindings.get((entry["scope"], entry["field"]), ()):
            errors.append(f"{where}: {binding} is not {_an(BRANCH)} binding of {name}")
    if entry["layer"] not in LAYERS:
        errors.append(f"{where}: unknown layer {entry['layer']}")
    if entry["state"] not in STATES:
        errors.append(f"{where}: unknown state {entry['state']}")
    if entry["kind"] not in KINDS:
        errors.append(f"{where}: unknown kind {entry['kind']}")
    credit = entry.get("credit")
    if credit is not None and credit not in CREDITS:
        errors.append(f"{where}: credit {credit!r} is not one of {', '.join(CREDITS)}")
    elif credit == "ignored-path" and (entry["state"] != "observed" or not re.search(r"\w", entry["rationale"])):
        errors.append(f"{where}: an ignored-path entry is an observed case whose rationale says what did not change")
    elif credit == REFUSED_LEVEL and (entry["state"] != "observed" or entry["layer"] != "expected-refusal"
                                      or entry["value"] in ("", "*") or REFUSAL_VALUE.match(entry["value"])):
        errors.append(f"{where}: a refused-level entry is an observed expected-refusal case of one finite level")
    elif credit == "behaviour" and strength(dict(entry, credit=None)) != "behaviour":
        errors.append(f"{where}: claims behaviour from a storage-only case ({entry['state']} {entry['layer']} of a "
                      f"{entry['kind']} value)")  # fmt: skip
    if entry["state"] == "unreachable":
        reason = entry.get("reason")
        if reason == "no-behaviour-reader" and not str(entry.get("reader_search") or "").strip():
            errors.append(f"{where}: a no-behaviour-reader entry needs a reader_search saying what was searched")
        if reason not in INACCESSIBLE_REASONS:
            errors.append(f"{where}: an unreachable entry needs a reason, one of {', '.join(INACCESSIBLE_REASONS)}")
        elif reason == EXTERNAL_SYSTEM:
            if entry.get("system") not in EXTERNAL_SYSTEMS:
                errors.append(f"{where}: an unreachable entry for {EXTERNAL_SYSTEM} names a system, one of "
                              f"{', '.join(EXTERNAL_SYSTEMS)}")  # fmt: skip
            if not re.search(r"\w", entry["rationale"]):
                errors.append(f"{where}: an unreachable entry for {EXTERNAL_SYSTEM} needs a rationale")
        else:
            errors += citation_errors(where, entry["rationale"])
    if entry["state"] != "unreachable" and not (entry.get("suite") and entry.get("case")):
        errors.append(f"{where}: {entry['state']} needs a suite and a case")
    return errors


def _an(branch):
    return f"an {branch}" if branch == "OVCS" else f"a {branch}"


def citation_errors(where, rationale, root=None):
    """Every file:line in an unreachable rationale names a file of the repository and a line in it."""
    root = ROOT if root is None else root
    citations = SOURCE_LINE.findall(rationale)
    if not citations:
        return [f"{where}: an unreachable entry needs a file:line rationale"]
    errors = []
    for path, first, last in citations:
        found = next((c for c in (root / path, root / "packages" / path) if c.is_file()), None)
        if found is None:
            errors.append(f"{where}: cites {path}, which is not a file of the repository")
            continue
        length = len(found.read_text(errors="replace").splitlines())
        if not 1 <= int(first) <= int(last or first) <= length:
            errors.append(f"{where}: cites {path}:{first}{'-' + last if last else ''}, beyond its {length} lines")
    return errors


def evidence_class(entry):
    """What one entry can show about its row, whatever its verdict."""
    if entry["state"] not in CASE_STATES:
        return "none"
    if REFUSAL_VALUE.match(str(entry["value"])) or entry["layer"] == "expected-refusal":
        return "refusal only" if entry["state"] == "observed" else "read-back only"
    if entry["state"] == "observed" and entry["layer"] in BEHAVIOUR_LAYERS:
        return "behaviour"
    if entry["state"] == "observed" and entry["layer"] == "admin-authoring":
        return "admin authoring only"
    return "read-back only"


def integration_entries(entries):
    """Entries whose case runs on the stack or in the browser; a lane-core case never counts."""
    found = []
    for entry in entries:
        case = entry.get("case_result")
        lanes = {tag[5:] for tag in (case.tags if case else []) if tag.startswith("lane-")}
        if lanes & INTEGRATION_LANES:
            found.append(entry)
    return found


def unreachable_conflicts(name, entries):
    """An `unreachable` entry may not stand beside behaviour evidence for its row or value.

    Storage and ignored-path cases belong beside it: they are its storage contract.
    """
    observed = [e for e in entries if e["state"] in CASE_STATES and strength(e) == "behaviour"]
    problems = []
    for entry in entries:
        if entry["state"] != "unreachable":
            continue
        if entry["value"] in ("", "*"):
            if observed:
                problems.append(f"{entry['origin']}: {name} is marked unreachable but has behaviour "
                                "evidence")  # fmt: skip
        elif any(e["value"] == entry["value"] for e in observed):
            problems.append(f"{entry['origin']}: {name} value {entry['value']} is marked unreachable but has "
                            "behaviour evidence")  # fmt: skip
    return problems


def inaccessible(entries, value=None):
    """The `unreachable` entry with a known reason that takes a row (or one value) out of the account."""
    for entry in entries:
        if entry["state"] != "unreachable" or entry.get("reason") not in INACCESSIBLE_REASONS:
            continue
        if entry["value"] in ("", "*") or (value is not None and entry["value"] == value):
            return entry
    return None


def inaccessible_label(entry):
    return None if entry is None else f"{entry['reason']}: {entry['rationale']}"


def strongest(entries, passing=False):
    found = {evidence_class(e) for e in entries if not passing or e.get("class") == "verified"}
    return next((name for name in EVIDENCE_CLASSES if name in found), "none")


def referenced_cases(entries, base):
    cases = {(e.get("suite"), e.get("case")) for e in entries if e.get("suite") and e.get("case")}
    for path in base.glob("*/family.json"):
        try:
            family = json.loads(path.read_text())
        except json.JSONDecodeError:
            continue
        for item in (family.get("rows") or []) + (family.get("open_rules") or []) + (family.get("refusals") or []):
            cases.add((item.get("suite", family.get("suite")), item.get("case")))
    return cases


def case_reference_problems(entries, base):
    """Every battery case is named by evidence or a family, or listed as supplementary with a reason."""
    problems = []
    cases = [(relative(p), name) for p in sorted(base.rglob("*.robot")) for name in suite_cases(relative(p)) or {}]
    referenced = referenced_cases(entries, base)
    listed, where = {}, base / SUPPLEMENTARY
    if where.is_file():
        for item in json.loads(where.read_text()):
            key = (item.get("suite"), item.get("case"))
            if not str(item.get("reason", "")).strip():
                problems.append(f"{relative(where)}: {key[1]!r} needs a reason")
            if key in referenced:
                problems.append(f"{relative(where)}: {key[1]!r} is also named by evidence or a family")
            listed[key] = item
    known = set(cases)
    problems += [f"{relative(where)}: {case!r} is not in {suite}" for suite, case in listed if (suite, case) not in known]
    problems += [
        f"{suite}: case {case!r} is named by no evidence or family entry and not listed in {SUPPLEMENTARY}"
        for suite, case in cases
        if (suite, case) not in referenced and (suite, case) not in listed
    ]
    return problems


def case_runs_here(entry):
    """Whether the product under test runs the case an evidence entry names (absent cases count as run)."""
    cases = suite_cases(entry["suite"]) if entry.get("suite") and entry.get("case") else None
    return not cases or entry["case"] not in cases or runs_here(cases[entry["case"]])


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
    # Rows, controls, corners, open rules and refusals of the other product are its run's to check.
    family = dict(family, **{key: [item for item in family.get(key) or [] if for_this_product(item)]
                             for key in ("rows", "open_rules", "matched_controls", "four_corners", "refusals")})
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
        if "layer" not in row:
            errors.append(f"{where}: row {identifier} has no layer, one of {FAMILY_LAYERS}")
        elif row["layer"] not in FAMILY_LAYERS:
            errors.append(f"{where}: row {identifier} has layer {row['layer']!r}, not one of {FAMILY_LAYERS}")
        else:
            case = case_of(row.get("suite", suite), row.get("case"), verdicts, scope)
            lane = FAMILY_LANES[row["layer"]]
            if case is not None and case.verdict != "MISSING" and lane not in case.tags:
                tags = sorted(tag for tag in case.tags if tag.startswith("lane-")) or ["no lane tag"]
                errors.append(f"{where}: row {identifier} has layer {row['layer']!r}, but its case carries "
                              f"{', '.join(tags)}, not {lane}")  # fmt: skip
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
    layer_of = {identifier: row.get("layer") for identifier, row in rows.items()}
    layers = FAMILY_LAYERS
    by_layer = {
        "rows": {name: sum(layer_of[i] == name for i in rows) for name in layers},
        "rows_passing": {name: sum(layer_of[i] == name and row_verdicts[i] == "PASS" for i in rows) for name in layers},
        "pairs": {name: sum(any(layer_of[i] == name for i in p["rows"]) for p in pairs) for name in layers},
        "pairs_passing": {
            name: sum(any(layer_of[i] == name and row_verdicts[i] == "PASS" for i in p["rows"]) for p in pairs)
            for name in layers
        },
        "feasible_pairs": sum(not p["infeasible"] for p in pairs),
        "pairs_only_in_open_rules": sum(not p["rows"] and bool(p["open_rules"]) for p in pairs),
        "infeasible_pairs": sum(p["infeasible"] and not p["rows"] for p in pairs),
        "open_rules": len(open_rules),
    }  # fmt: skip
    refusals = []
    for refusal in family.get("refusals") or []:
        verdict = require("refusal", refusal.get("case"), refusal.get("suite", suite), refusal.get("case"))
        refusals.append(dict(refusal, verdict=verdict))
    return {
        "family": where, "name": family.get("name"), "factors": names, "errors": errors,
        "failures": failures, "rows": row_verdicts, "pairs": pairs, "refusals": refusals,
        "open_rules": open_rules, "by_layer": by_layer,
    }  # fmt: skip


def integration_account(rows):
    """Raw stack and browser evidence per row and value, then the inaccessible ones, then the gaps."""
    total_values = sum(len(r["value_integration"]) for r in rows)
    account = {"rows": len(rows), "values": total_values, "rows_with_integration": {},
               "values_with_integration": {}, "rows_by_evidence": {}, "values_by_evidence": {}, "gaps": {},
               "inaccessible": {"rows": [], "values": []}}  # fmt: skip
    for row in rows:
        name = f"{row['scope']}.{row['field']}"
        if row["integration"]["inaccessible"]:
            account["inaccessible"]["rows"].append([name, row["integration"]["inaccessible"]])
        for value, value_account in row["value_integration"].items():
            if value_account["inaccessible"] and not row["integration"]["inaccessible"]:
                account["inaccessible"]["values"].append([name, value, value_account["inaccessible"]])
    for kind in ("declared", "verified"):
        account["rows_by_evidence"][kind] = {
            c: sum(r["integration"][kind] == c for r in rows) for c in EVIDENCE_CLASSES
        }
        account["values_by_evidence"][kind] = {
            c: sum(v[kind] == c for r in rows for v in r["value_integration"].values()) for c in EVIDENCE_CLASSES
        }
        account["rows_with_integration"][kind] = sum(r["integration"][kind] != "none" for r in rows)
        account["values_with_integration"][kind] = sum(
            v[kind] != "none" for r in rows for v in r["value_integration"].values()
        )
        account["gaps"][kind] = {
            "rows": [f"{r['scope']}.{r['field']}" for r in rows
                     if r["integration"][kind] == "none" and not r["integration"]["inaccessible"]],
            "values": [[f"{r['scope']}.{r['field']}", value] for r in rows
                       for value, v in r["value_integration"].items()
                       if v[kind] == "none" and not v["inaccessible"]],
        }  # fmt: skip
    return account


def entry_lane(entry):
    case = entry.get("case_result")
    return next((tag[5:] for tag in (case.tags if case else []) if tag.startswith("lane-")), None)


def strength(entry):
    """What one entry can show: behaviour, stored (a value written and read back), refusal or nothing.

    A read-back only shows that a value was stored or copied, whatever its
    kind: behaviour needs an observed case in a behaviour layer. An entry
    credited as storage or as an ignored path never shows behaviour.
    """
    if entry["state"] not in CASE_STATES:
        return "none"
    if REFUSAL_VALUE.match(str(entry["value"])) or entry["layer"] == "expected-refusal":
        return "refusal"
    if entry.get("credit") in STORAGE_CREDITS:
        return "stored"
    if entry["state"] == "observed" and entry["layer"] in BEHAVIOUR_LAYERS | {"admin-authoring"}:
        return "behaviour"
    return "stored"


def passes(entry, integration):
    """Whether one entry's case passed in this run, in a lane the account accepts."""
    if entry.get("class") != "verified":
        return False
    return not integration or entry_lane(entry) in INTEGRATION_LANES


def covers(entry, integration):
    """Whether one entry, by itself, covers its row or value's behaviour in this run."""
    return strength(entry) == "behaviour" and passes(entry, integration)


def column(entries, integration, credit):
    """One credit column (`behaviour` or `stored`) over a set of entries, failing evidence first."""
    mine = [entry for entry in entries if strength(entry) == credit]
    classes = {entry.get("class") for entry in mine}
    failing = next((name for name in FAILING_CLASSES if name in classes), None)
    if failing:
        return failing
    if any(passes(entry, integration) for entry in mine):
        return "covered" if credit == "behaviour" else "contract"
    if "outside run scope" in classes:
        return "outside run scope"
    if integration and any(passes(entry, False) for entry in mine):
        return "core only"
    return "open"


def credits(entries, integration, unsupported, container=False):
    """The storage and behaviour columns of a row or level; `unsupported` is its proven-inert record, if any.

    A container or alias has no behaviour of its own: its children carry it.
    """
    storage = column(entries, integration, "stored")
    behaviour = column(entries, integration, "behaviour")
    if behaviour in ("open", "core only") and unsupported is not None:
        behaviour = "unsupported"
    elif behaviour == "open" and any(strength(e) == "refusal" and passes(e, integration) for e in entries):
        behaviour = "refusal only"
    elif behaviour == "open" and container:
        behaviour = "container"
    return storage, behaviour


def combined(storage, behaviour):
    """The one state of a row or level from its two columns."""
    for name in FAILING_CLASSES:
        if name in (behaviour, storage):
            return name
    if behaviour == "covered":
        return "covered"
    if behaviour == "refused":
        return "refused, accepted counterpart covered"
    if behaviour == "container" and storage == "contract":
        return "storage contract, container"
    if behaviour == "unsupported":
        if storage == "contract":
            return "storage contract, behaviour unsupported"
        return "outside run scope" if storage == "outside run scope" else "unsupported, no storage case"
    if "outside run scope" in (behaviour, storage):
        return "outside run scope"
    if "core only" in (behaviour, storage):
        return "core only"
    if storage == "contract":
        return "stored only"
    if behaviour == "refusal only":
        return "refusal only"
    return "no evidence"


def binding_verified(row, entries):
    """A passing integration case names one of the row's OVCS reader or writer files, in a lane that reaches it."""
    for entry in entries:
        if entry.get("binding") not in row["bindings"] or not covers(entry, True):
            continue
        if not PORTAL_PACKAGES.match(entry["binding"]) or entry_lane(entry) == "browser":
            return True
    return False


def row_state(row, entries, integration):
    """One row's state, its columns, its levels' states and columns, and its unsupported reason if any."""
    whole = inaccessible(entries)
    whole = whole if whole is not None and whole["value"] in ("", "*") else None
    container = any(entry["kind"] in ("container", "alias") for entry in entries)
    values, value_credits = {}, {}
    for value in row["discrete"]:
        matching = [entry for entry in entries if entry["value"] == value]
        storage, behaviour = credits(matching, integration, whole or inaccessible(matching, value), container)
        value_credits[value] = {"storage": storage, "behaviour": behaviour}
    # A level the product refuses is credited by its passing refusal only beside an accepted level of
    # the same row whose behaviour is covered: the refusal is then the observable difference.
    accepted = {value for value, c in value_credits.items() if c["behaviour"] == "covered"}
    for value, c in value_credits.items():
        always_refused = any(entry["value"] == value and entry.get("credit") == REFUSED_LEVEL
                             and passes(entry, integration) for entry in entries)  # fmt: skip
        if c["behaviour"] == "refusal only" and always_refused and accepted - {value}:
            c["behaviour"] = "refused"
        values[value] = combined(c["storage"], c["behaviour"])
    every_level_inert = bool(values) and all(c["behaviour"] == "unsupported" for c in value_credits.values())
    unsupported = whole or (inaccessible(entries) if every_level_inert else None)
    storage, behaviour = credits(entries, integration, unsupported, container)
    state = combined(storage, behaviour)
    if state in PASSING_STATES and state != "outside run scope":
        if any(v not in PASSING_STATES for v in values.values()):
            state = "value gap"
        elif "outside run scope" in values.values():
            state = "outside run scope"
        elif state == "covered" and row["binding_changed"] and not binding_verified(row, entries):
            state = "binding not verified"
    columns = {"storage": storage, "behaviour": behaviour, "value_credits": value_credits}
    return state, values, inaccessible_label(unsupported), columns


def reader_conflicts(row, entries):
    """A row whose index entry names an OVCS runtime reader cannot be declared to have none."""
    if not row["readers"]:
        return []
    return [f"{entry['origin']}: {row['scope']}.{row['field']} has {_an(BRANCH)} runtime reader in the field index "
            f"({', '.join(row['readers'])}), so it cannot be recorded as {entry['reason']}"
            for entry in entries if entry["state"] == "unreachable" and entry.get("reason") in NO_READER]  # fmt: skip


def duplicate_problems(entries):
    """The same row, value and case may be claimed once."""
    seen, problems = {}, []
    for entry in entries:
        key = tuple(str(entry.get(k)) for k in ("scope", "field", "value", "suite", "case", "state"))
        if key in seen:
            problems.append(f"{entry['origin']}: repeats {seen[key]} ({entry.get('scope')}.{entry.get('field')} = "
                            f"{entry.get('value')!r}, case {entry.get('case')!r})")  # fmt: skip
        else:
            seen[key] = entry["origin"]
    return problems


def state_record(row, entries, state, values, reason, columns):
    cases = []
    for entry in entries:
        case = entry.get("case_result")
        if case is None:
            continue
        cases.append({"case": entry["case"], "suite": entry["suite"], "lane": entry_lane(entry),
                      "value": entry["value"], "observation": f"{entry['state']} {entry['layer']}",
                      "credit": {"stored": "storage", "behaviour": "behaviour"}.get(strength(entry), strength(entry)),
                      "verdict": case.verdict if case.in_scope else "NOT RUN (outside run scope)"})  # fmt: skip
    record = {"scope": row["scope"], "field": row["field"], "state": state, "storage": columns["storage"],
              "behaviour": columns["behaviour"], "values": values, "value_credits": columns["value_credits"],
              "readers": row["readers"], "bindings": row["bindings"], "binding_changed": row["binding_changed"],
              "cases": cases}  # fmt: skip
    if reason:
        record["reason"] = reason
    return record


def build_report(outputs, scope, base=None, labels=None, missing=(), require_integration=False, index=None,
                 extra_problems=()):  # fmt: skip
    base = BATTERY if base is None else base
    excluded = {}
    rows = index_rows(index, excluded=excluded)
    known = {(row["scope"], row["field"]) for row in rows}
    bindings = {(row["scope"], row["field"]): row["bindings"] for row in rows}
    scopes = {row["scope"] for row in rows}
    problems, failures = list(extra_problems), []
    domains = [row for row in rows if row["discrete"]]
    levels = sum(len(row["discrete"]) for row in domains)
    if (len(rows), len(scopes), len(domains), levels) != tuple(EXPECTED):
        problems.append(
            f"The reviewed index now has {len(rows)} rows in {len(scopes)} scopes with "
            f"{len(domains)} finite domains and {levels} levels, not "
            + ", ".join(str(n) for n in EXPECTED)
        )
    runs = {}
    verdicts, executed = read_outputs(outputs, runs)
    failures += list(missing) + output_problems(outputs, executed, scope, labels)
    failures += [f"{suite}: {case!r} is {verdict}" for (suite, case), verdict in verdicts.items()
                 if verdict in ("FAIL", "SKIP")]  # fmt: skip
    failures += [f"{suite}: {case!r} ran in {len(where)} outputs ({', '.join(where)}); each case belongs to one shard"
                 for (suite, case), where in runs.items() if len(where) > 1]  # fmt: skip
    every_entry, errors = load_evidence(base)
    problems += errors
    # Every product's entries name cases; only this product's entries claim rows of its denominator.
    problems += case_reference_problems(every_entry, base)
    entries = [entry for entry in every_entry if for_this_product(entry) and case_runs_here(entry)]
    problems += duplicate_problems(entries)
    by_row = defaultdict(list)
    for entry in entries:
        entry_problems = entry_errors(entry, known, bindings)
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
    report_rows, row_states = [], []
    for row in rows:
        mine = by_row.get((row["scope"], row["field"]), [])
        name = f"{row['scope']}.{row['field']}"
        state, value_states, reason, columns = row_state(row, mine, require_integration)
        record = state_record(row, mine, state, value_states, reason, columns)
        problems += reader_conflicts(row, mine)
        # What the row would be if every case it names ran and passed: a planning aid, never coverage.
        assumed = [dict(e, **{"class": "verified"}) if e.get("class") in ("not run in scope", "outside run scope",
                   "failed", "skipped", "known defect") else e for e in mine]  # fmt: skip
        projected, projected_values, _, _ = row_state(row, assumed, require_integration)
        record["if_every_named_case_passed"] = {
            "state": projected, "levels": {v: c for v, c in projected_values.items() if c not in PASSING_STATES}}
        row_states.append(record)
        if state == "binding not verified":
            failures.append(f"{name}: no passing stack or browser case of its {BRANCH} binding "
                            f"({', '.join(row['bindings'])}) names it in a `binding` key")  # fmt: skip
        elif state not in PASSING_STATES + ("no evidence", "missing case"):
            failures.append(f"{name}: {state}" + (
                f" ({', '.join(f'{v}: {c}' for v, c in value_states.items() if c not in PASSING_STATES)})"
                if state == "value gap" else ""))
        row["class"] = row_class(mine)
        problems += unreachable_conflicts(name, mine)
        if not any(e["state"] in CASE_STATES | {"unreachable"} for e in mine):
            problems.append(f"{name}: no observed, read-back or unreachable entry")
        elif row["class"] not in ("verified", "unreachable", "outside run scope"):
            failures.append(f"{name}: not verified ({row['class']})")
        field_unreachable = any(e["state"] == "unreachable" and e["value"] in ("", "*") for e in mine)
        values, value_evidence, value_integration = {}, {}, {}
        joined = integration_entries(mine)
        row_inaccessible = inaccessible(mine)
        for value in row["discrete"]:
            matching = [e for e in mine if e["value"] == value]
            values[value] = "unreachable" if field_unreachable else row_class(matching)
            value_evidence[value] = {"declared": strongest(matching), "verified": strongest(matching, True)}
            closed = row_inaccessible or inaccessible(matching, value)
            value_integration[value] = {
                "declared": strongest([e for e in joined if e["value"] == value]),
                "verified": strongest([e for e in joined if e["value"] == value], True),
                "inaccessible": inaccessible_label(closed),
            }
            if values[value] == "no entry":
                problems.append(f"{name}: value {value} has no case, refusal or rationale")
            elif values[value] not in ("verified", "unreachable", "outside run scope"):
                failures.append(f"{name}: value {value} not verified ({values[value]})")
        evidence = {"declared": strongest(mine), "verified": strongest(mine, True)}
        integration = {
            "declared": strongest(joined), "verified": strongest(joined, True),
            "inaccessible": inaccessible_label(row_inaccessible),
        }  # fmt: skip
        report_rows.append(dict(row, entries=mine, value_classes=values, evidence=evidence,
                                value_evidence=value_evidence, integration=integration,
                                value_integration=value_integration))  # fmt: skip
    families = [check_family(path, verdicts, scope) for path in sorted(base.glob("*/family.json"))]
    for family in families:
        problems += family["errors"]
        failures += family["failures"]
    integration = integration_account(report_rows)
    if require_integration:
        unmapped = set(integration["gaps"]["declared"]["rows"])
        failures += [f"{name}: {'has no' if name in unmapped else 'no passing'} stack or browser case (integration)"
                     for name in integration["gaps"]["verified"]["rows"]]  # fmt: skip
        unmapped_values = {tuple(item) for item in integration["gaps"]["declared"]["values"]}
        failures += [f"{name}: value {value} has {'no' if (name, value) in unmapped_values else 'no passing'} "
                     "stack or browser case (integration)"
                     for name, value in integration["gaps"]["verified"]["values"]]  # fmt: skip
    failures = list(dict.fromkeys(failures))
    report = summarize(report_rows, families, problems, failures, outputs, scope)
    report["integration"] = integration
    report["row_states"] = row_states
    report["states"] = dict(Counter(record["state"] for record in row_states))
    credited = Counter(record["state"] for record in row_states)
    report["credit_totals"] = {
        "behaviour covered": credited["covered"],
        "storage contract, behaviour unsupported": credited["storage contract, behaviour unsupported"],
        "storage contract, container": credited["storage contract, container"],
        "open": len(row_states) - credited["covered"] - credited["storage contract, behaviour unsupported"]
        - credited["storage contract, container"],
    }
    report["index"] = {
        "path": str((index or INDEX).relative_to(ROOT)),
        "branch": BRANCH,
        "release_rows": len(rows),
        "release_scopes": len(scopes),
        "finite_domains": len(domains),
        "release_levels": levels,
        "expected": dict(zip(("rows", "scopes", "domains", "levels"), EXPECTED)),
        "excluded_release_only_rows": sum(excluded.values()),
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
        "rows_by_evidence": {
            kind: {name: sum(r["evidence"][kind] == name for r in rows) for name in EVIDENCE_CLASSES}
            for kind in ("declared", "verified")
        },
        "values_by_evidence": {
            kind: {name: sum(v[kind] == name for r in rows for v in r["value_evidence"].values())
                   for name in EVIDENCE_CLASSES}
            for kind in ("declared", "verified")
        },  # fmt: skip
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


def state_lines(report):
    """The per-row table of both credits: the gate's central output."""
    counts, totals = report["states"], report["credit_totals"]
    lines = ["## Row states", "",
             "Each row and finite level has two credits. Storage: a named passing case writes the value and "
             "reads it back, or shows that setting it changes nothing (ignored path). Behaviour: a named passing "
             "case observes its effect, or an `unreachable` record proves there is none (reason, file:line and, "
             "for `no-behaviour-reader`, the reader search). A row passes when its behaviour is covered, or when a "
             "storage contract stands beside proven-absent behaviour; a storage case never counts as behaviour. "
             "Every other state fails strict mode.", "",
             "| " + " | ".join(totals) + " |", "| --- " * len(totals) + "|",
             "| " + " | ".join(str(n) for n in totals.values()) + " |", "",
             "| " + " | ".join(ROW_STATES) + " |", "| --- " * len(ROW_STATES) + "|",
             "| " + " | ".join(str(counts.get(name, 0)) for name in ROW_STATES) + " |", "",
             "| Row | State | Storage | Behaviour | Levels (storage / behaviour) | Binding | "
             "Cases (lane, observation, credit, verdict) and unsupported reason |",
             "| --- | --- | --- | --- | --- | --- | --- |"]  # fmt: skip
    for record in report["row_states"]:
        levels = ", ".join(f"`{v}` {c['storage']} / {c['behaviour']}" for v, c in record["value_credits"].items()) or "—"
        binding = ("moved: " if record["binding_changed"] else "") + (", ".join(
            f"`{b.rsplit('/', 1)[-1]}`" for b in record["bindings"]) or "—")
        detail = "; ".join(
            f"{c['case']}{' = ' + c['value'] if c['value'] else ''} ({c['lane'] or 'no lane'}, {c['observation']}, "
            f"{c['credit']}, {c['verdict']})" for c in record["cases"])
        if record.get("reason"):
            detail = (detail + "; " if detail else "") + "unsupported: " + record["reason"]
        lines.append(f"| `{record['scope']}.{record['field']}` | {record['state']} | {record['storage']} | "
                     f"{record['behaviour']} | {levels} | {binding} | {(detail or '—').replace('|', '/')} |")  # fmt: skip
    return lines + [""]


def markdown(report):
    index = report["index"]
    lines = [
        "# Configuration battery coverage", "",
        f"Denominator: **{report['denominator']}** {index['branch']} rows in {index['release_scopes']} scopes, "
        f"with **{index['finite_domains']}** finite domains and **{index['release_levels']}** "
        f"levels, read at run time from `{index['path']}` (pinned {index['expected']['rows']} / "
        f"{index['expected']['scopes']} / {index['expected']['domains']} / {index['expected']['levels']}; "
        f"{index['excluded_release_only_rows']} rows of the other branch only excluded). "
        "Evidence entries never form a denominator.", "",
        *state_lines(report),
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
        "## Strongest evidence", "",
        "Each row and each finite level is counted once, by its strongest entry: behaviour observed, "
        "admin authoring only, a refused invalid value only (by the import or by the core library), or "
        "a read-back only. Declared counts every entry; passing counts only entries whose case passed "
        "in this run.", "",
        "| | " + " | ".join(EVIDENCE_CLASSES) + " |", "| --- " * (len(EVIDENCE_CLASSES) + 1) + "|",
    ]  # fmt: skip
    for unit in ("rows", "values"):
        for kind in ("declared", "verified"):
            counts = report[f"{unit}_by_evidence"][kind]
            label = "Rows" if unit == "rows" else "Finite levels"
            lines.append(f"| {label}, {kind} | " + " | ".join(str(counts[c]) for c in EVIDENCE_CLASSES) + " |")
    account = report["integration"]
    lines += ["", "## Integration account", "",
              "Only cases of the stack and browser lanes count here; a lane-core pass never does, and a row's "
              "kind never excuses it. The only exception is an `unreachable` entry with a reason ("
              + ", ".join(INACCESSIBLE_REASONS) + ") and a file:line rationale or a named external system.", "",
              f"Raw, before any exception: rows with stack or browser evidence {account['rows_with_integration']['declared']}"
              f"/{account['rows']} declared, {account['rows_with_integration']['verified']}/{account['rows']} passing; "
              f"finite levels {account['values_with_integration']['declared']}/{account['values']} declared, "
              f"{account['values_with_integration']['verified']}/{account['values']} passing.", "",
              "| | Rows, all lanes | Rows, stack and browser | Finite levels, all lanes (native) "
              "| Finite levels, stack and browser (integration) |", "| --- " * 5 + "|"]  # fmt: skip
    for kind in ("declared", "verified"):
        for c in EVIDENCE_CLASSES:
            lines.append(
                f"| {c}, {kind} | {report['rows_by_evidence'][kind][c]} | {account['rows_by_evidence'][kind][c]} "
                f"| {report['values_by_evidence'][kind][c]} | {account['values_by_evidence'][kind][c]} |"
            )
    for kind in ("declared", "verified"):
        gaps = account["gaps"][kind]
        lines += ["", f"Integration gaps, {kind}: {len(gaps['rows'])} rows, {len(gaps['values'])} finite levels", ""]
        lines += [f"- `{name}`" for name in gaps["rows"]]
        lines += [f"- `{name}` = {value}" for name, value in gaps["values"]]
    lines += ["", f"Inaccessible on the stack and in the portals: {len(account['inaccessible']['rows'])} rows, "
              f"{len(account['inaccessible']['values'])} further finite levels", ""]  # fmt: skip
    lines += [f"- `{name}`: {why}" for name, why in account["inaccessible"]["rows"]]
    lines += [f"- `{name}` = {value}: {why}" for name, value, why in account["inaccessible"]["values"]]
    lines += ["", "## Evidence entries by declared state and verdict", ""]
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
        head = f"| `{row['scope']}` | `{row['field']}` | {row['class']} ({row['evidence']['verified']}) "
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
        layered = family.get("by_layer")
        if layered:
            lines += ["| Layer | Rows | Rows passing | Pairs | Pairs passing |", "| --- | --- | --- | --- | --- |"]
            lines += [f"| {name} | {layered['rows'][name]} | {layered['rows_passing'][name]} | "
                      f"{layered['pairs'][name]} | {layered['pairs_passing'][name]} |" for name in layered["rows"]]  # fmt: skip
            lines += ["", f"{layered['feasible_pairs']} feasible pairs; {layered['pairs_only_in_open_rules']} only in "
                      f"open rules and {layered['infeasible_pairs']} infeasible, never counted as coverage; "
                      f"{layered['open_rules']} open rules.", ""]  # fmt: skip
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


def withheld_report(artifact):
    """The scanner rules and files named by a shard's withheld-report summary, or None."""
    marker = artifact / "withheld.json"
    if not marker.is_file():
        return None
    try:
        findings = json.loads(marker.read_text()).get("findings") or []
    except (json.JSONDecodeError, AttributeError):
        return "its summary is unreadable"
    named = "; ".join(f"{item.get('rule')} in {item.get('file')}" for item in findings if isinstance(item, dict))
    return named or "no finding recorded"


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
    parser.add_argument("--require-integration", action="store_true",
                        help="fail when a row or finite value has no passing stack or browser case, "
                             "unless an unreachable entry gives a reason")  # fmt: skip
    parser.add_argument("--shards-dir", type=Path,
                        help="directory holding one downloaded artifact directory per shard")  # fmt: skip
    parser.add_argument("--shard-prefix", default="", help="artifact name before the shard name")
    parser.add_argument("--expect-shard", action="append", default=[], metavar="NAME=LANE[,LANE]",
                        help="a shard whose lanes must each have an output under --shards-dir")  # fmt: skip
    options = parser.parse_args(arguments)
    if options.expect_shard and not options.shards_dir:
        parser.error("--expect-shard needs --shards-dir")
    lanes = tuple(lane for lane in options.require_lanes.split(",") if lane)
    unknown = set(lanes) - set(LANES)
    if unknown:
        parser.error(f"unknown lanes {sorted(unknown)}")
    scope = RunScope(lanes, options.browser_set)
    outputs, labels, missing = [], {}, []
    for path in options.robot_output:
        if path.is_file():
            outputs.append(path)
        else:
            missing.append(f"Robot output {path} does not exist")
    for expected in options.expect_shard:
        name, _, shard_lanes = expected.partition("=")
        if not name or not shard_lanes:
            parser.error(f"--expect-shard {expected!r} is not NAME=LANE[,LANE]")
        withheld = withheld_report(options.shards_dir / f"{options.shard_prefix}{name}")
        if withheld is not None:
            missing.append(f"Shard {name}: the publication scan withheld its report ({withheld}); "
                           "its artifact holds only withheld.md and withheld.json")  # fmt: skip
            continue
        for lane in shard_lanes.split(","):
            path = options.shards_dir / f"{options.shard_prefix}{name}" / "robot" / lane / "output.xml"
            if path.is_file():
                outputs.append(path)
                labels[str(path)] = f"Shard {name}, lane {lane}"
            else:
                missing.append(f"Shard {name}, lane {lane}: no output.xml (expected {path})")
    unexpected = []
    if options.shards_dir and options.shards_dir.is_dir():
        expected = {f"{options.shard_prefix}{item.partition('=')[0]}" for item in options.expect_shard}
        unexpected = [f"Shard artifact {path.name} is not an expected shard; name it with --expect-shard"
                      for path in sorted(options.shards_dir.iterdir())
                      if path.is_dir() and path.name.startswith(options.shard_prefix) and path.name not in expected]  # fmt: skip
    report = build_report(outputs, scope, labels=labels, missing=missing,
                          require_integration=options.require_integration, extra_problems=unexpected)  # fmt: skip
    options.report_dir.mkdir(parents=True, exist_ok=True)
    (options.report_dir / "coverage.json").write_text(json.dumps(report, indent=2, default=serializable))
    (options.report_dir / "coverage.md").write_text(markdown(report))
    states = {"denominator": report["denominator"], "credit_totals": report["credit_totals"],
              "states": report["states"], "rows": report["row_states"]}
    (options.report_dir / "row-states.json").write_text(json.dumps(states, indent=2))
    totals = report["totals"]
    print(
        f"Coverage of {report['denominator']} {BRANCH} rows ({report['scope']}): "
        + ", ".join(f"{report['states'].get(name, 0)} {name}" for name in ROW_STATES if report["states"].get(name))
        + "; "
        + ", ".join(f"{value} {name}" for name, value in totals.items())
        + f"; {len(report['problems'])} structural problems, {len(report['failures'])} not verified, "
        f"{len(report['open_rules'])} open rules awaiting a product decision. "
        f"Report: {options.report_dir / 'coverage.md'}"
    )
    index = report["index"]
    actual = (index["release_rows"], index["release_scopes"], index["finite_domains"], index["release_levels"])
    if actual != tuple(EXPECTED):
        print(f"The reviewed index drifted: {index}", file=sys.stderr)
        return 1
    if options.strict and (report["problems"] or report["failures"]):
        for line in report["problems"] + report["failures"]:
            print(line, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
