# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Fail a run whose selection chose no case in any lane.

The battery runner (run-battery.sh on OVCS, run.sh on release 10.1) calls this after its lanes, and
run-battery.sh also after the lanes' dry runs in --dry-run-only. Robot runs
every lane with --runemptysuite, so a mistyped name, tag or path would otherwise end in success with
nothing run. The count comes from each lane's output.xml statistics; a lane with no case is fine as
long as another lane ran one. Without --require only a run filtered by --test or --include is
checked; with it every run is, and --lanes and --paths name the selection in the message.

    python3 scripts/e2e/selection.py [--require] [--lanes L] [--paths P] --test NAME --include TAG
        --target DIR_OR_SUITE OUTPUT.xml...

With --plan PLAN it instead prints the shards of the CI shard plan (scripts/e2e/battery-shards.json)
that a run selects, one "NAME LANES PATHS" line each (PATHS "-" for the whole battery), and with
--github-output FILE writes the job outputs the workflow derives its matrix and its aggregate from:
matrix (JSON rows: shard, lanes, paths, electorate), shards ("name=lanes ...") and lanes (their
union). A shard runs when it shares a lane with --lanes and a battery family (first directory of its
paths) with --paths; the whole-battery core shard narrows its paths to the families asked for; the
plurality shard ignores paths and runs when its lane is asked for or nothing is filtered. Unknown
lanes or families exit 2, a selection of no shard exits 1 and writes nothing. Every shard leaves out
the cases only the other product line supports (tag product:<other>, see
scripts/e2e/robot/battery/common/product.py), as the battery runner does.
"""

import argparse
import difflib
import importlib.util
import json
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

LANES = ("core", "plurality", "stack", "browser")
BATTERY = Path(__file__).resolve().parent / "robot/battery"
PLAN = Path(__file__).resolve().parent / "battery-shards.json"
DEFAULT_ELECTORATE = 5


def selected(outputs):
    """Cases each output's statistics count, summed over the lanes."""
    total = 0
    for output in outputs:
        stat = ElementTree.parse(output).getroot().find("statistics/total/stat")
        if stat is not None:
            total += sum(int(stat.get(key, 0)) for key in ("pass", "fail", "skip"))
    return total


def electorates(outputs):
    """The Electorate metadata each output's top suite records."""
    found = []
    for output in outputs:
        meta = ElementTree.parse(output).getroot().find("suite/meta[@name='Electorate']")
        found.append(meta.text if meta is not None else None)
    return found


def known(targets):
    """Every case name and tag under the targets, read with Robot's parser when it is available."""
    try:
        from robot.api import TestSuite
    except ImportError:
        return [], []
    names, tags = set(), set()

    def visit(suite):
        for test in suite.tests:
            names.add(test.name)
            tags.update(str(tag) for tag in test.tags)
        for child in suite.suites:
            visit(child)

    for target in targets:
        visit(TestSuite.from_file_system(target))
    return sorted(names), sorted(tags)


def message(tests, includes, targets, lanes="", paths=""):
    typed = [f"--lanes {lanes}"] if lanes else []
    typed += [f"--paths {paths}"] if paths else []
    typed += [f"--test {name!r}" for name in tests] + [f"--include {tag!r}" for tag in includes]
    lines = [f"The selection {' '.join(typed) or '(all cases)'} selected no case in any lane.",
             "Check the spelling and the shell quoting: a --test name must match a whole case name "
             "(case-insensitive; * and ? are wildcards) and --include matches a tag."]  # fmt: skip
    names, tags = known(targets)
    for wanted in tests:
        close = difflib.get_close_matches(wanted, names, n=3, cutoff=0.6)
        if close:
            lines.append(f"Closest case names to {wanted!r}: " + "; ".join(repr(name) for name in close))
    for wanted in includes:
        close = difflib.get_close_matches(wanted, tags, n=3, cutoff=0.6)
        if close:
            lines.append(f"Closest tags to {wanted!r}: " + ", ".join(close))
    return "\n".join(lines)


def plan_shards(plan=PLAN):
    """The shards of the CI shard plan, as written."""
    return json.loads(Path(plan).read_text())["shards"]


ISSUERS = ("none", "test")
BROWSER_SETS = ("all", "pr")
PLURALITY = Path(__file__).resolve().parent / "robot/plurality.robot"
PRODUCT = Path(__file__).resolve().parent / "robot/battery/common/product.py"


def product_exclusion():
    """The tag of the cases only the other product supports: product:<other>."""
    spec = importlib.util.spec_from_file_location("battery_product", PRODUCT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.tag(module.other())


def intersection(shard_path, wanted):
    """The part of a shard path (a family or a suite file; "" for the whole battery) a requested
    path covers, or None."""
    if not shard_path or wanted == shard_path or wanted.startswith(shard_path + "/"):
        return wanted
    if not wanted or shard_path.startswith(wanted + "/"):
        return shard_path
    return None


def issuer_exclusion(issuer):
    """The tag a stack with (test) or without (none) the voter credential issuer leaves out."""
    return "needs-credential-issuer" if issuer == "none" else "needs-no-credential-issuer"


def lane_includes(lane, includes, browser_set):
    """Robot --include patterns of a lane, as the battery runner builds them."""
    if lane == "plurality":
        return list(includes)
    tag = {"core": "lane-core", "stack": "lane-stack"}.get(lane)
    if lane == "browser":
        tag = "lane-browser" if browser_set == "all" else "lane-browserANDpr"
    return [f"{tag}AND{include}" for include in includes] or [tag]


def case_count(targets, includes, excludes, tests):
    """How many cases Robot selects from the targets with these filters."""
    from robot.api import TestSuite

    suite = TestSuite.from_file_system(*[str(target) for target in targets])
    suite.filter(included_tests=tests or None, included_tags=includes or None, excluded_tags=excludes or None)
    return suite.test_count


def chosen_shards(rows, lanes="", paths="", includes=(), excludes=(), tests=(), browser_set="all",
                  battery=BATTERY, plurality=PLURALITY):  # fmt: skip
    """The plan rows a run selects: each narrowed to the request's intersection with its paths, and
    kept only when Robot selects a case there with the shard's lane, issuer and the filters."""
    wanted_lanes = [lane for lane in lanes.split(",") if lane]
    wanted = list(dict.fromkeys(path.strip("/") for path in paths.split(",") if path))
    unknown = [lane for lane in wanted_lanes if lane not in LANES]
    unknown += [path for path in wanted if ".." in path.split("/") or not (Path(battery) / path).exists()]
    if browser_set not in BROWSER_SETS:
        unknown.append(f"browser set {browser_set}")
    if unknown:
        raise ValueError("Unknown lane, battery path or browser set: " + ", ".join(unknown))
    picked = []
    excludes = [*excludes, product_exclusion()]
    for row in rows:
        row_lanes = row["lanes"].split(",")
        issuer = row.get("credential_issuer", "none")
        if issuer not in ISSUERS:
            raise ValueError(f"Shard {row['shard']}: credential_issuer must be none or test")
        if wanted_lanes and not set(wanted_lanes) & set(row_lanes):
            continue
        if row_lanes == ["plurality"]:
            if wanted and "plurality" not in wanted_lanes:
                continue
            parts = {"": Path(plurality)}
        else:
            parts = {}
            for shard_path in row["paths"] or [""]:
                for path in wanted or [""]:
                    part = intersection(shard_path, path)
                    if part is not None:
                        parts.setdefault(part, Path(battery) / part)

        def count(target):
            return sum(case_count([target], lane_includes(lane, includes, browser_set),
                                  [*excludes, issuer_exclusion(issuer)], list(tests)) for lane in row_lanes)  # fmt: skip

        # Only the parts where this shard selects a case; the whole battery stays unnamed.
        counts = {part: count(target) for part, target in parts.items()}
        kept = [part for part, cases in counts.items() if cases]
        if kept:
            picked.append({**row, "paths": [part for part in kept if part], "cases": sum(counts.values())})
    return picked


def github_outputs(picked):
    matrix = [{"shard": row["shard"], "lanes": row["lanes"], "paths": ",".join(row["paths"]),
               "electorate": str(row.get("electorate", DEFAULT_ELECTORATE)),
               "credential_issuer": row.get("credential_issuer", "none")} for row in picked]  # fmt: skip
    union = []
    for row in picked:
        union += [lane for lane in row["lanes"].split(",") if lane not in union]
    return {
        "matrix": json.dumps(matrix, separators=(",", ":")),
        "shards": " ".join(f"{row['shard']}={row['lanes']}" for row in picked),
        "lanes": ",".join(lane for lane in LANES if lane in union),
    }


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--test", action="append", default=[])
    parser.add_argument("--include", action="append", default=[])
    parser.add_argument("--target", action="append", default=[])
    parser.add_argument("--require", action="store_true", help="check even an unfiltered run")
    parser.add_argument("--lanes", default="")
    parser.add_argument("--paths", default="")
    parser.add_argument("--electorate", type=int,
                        help="with --require: every output must record this Electorate metadata")
    parser.add_argument("--plan", type=Path, help="select from this CI shard plan")
    parser.add_argument("--github-output", type=Path, help="with --plan: append the job outputs here")
    parser.add_argument("--exclude", action="append", default=[], help="with --plan: Robot --exclude")
    parser.add_argument("--browser-set", default="all", help="with --plan: all or pr")
    parser.add_argument("--battery", type=Path, default=BATTERY, help=argparse.SUPPRESS)
    parser.add_argument("--plurality", type=Path, default=PLURALITY, help=argparse.SUPPRESS)
    parser.add_argument("outputs", nargs="*")
    options = parser.parse_args(arguments)
    if options.plan:
        try:
            picked = chosen_shards(plan_shards(options.plan), options.lanes, options.paths, options.include,
                                   options.exclude, options.test, options.browser_set, options.battery,
                                   options.plurality)  # fmt: skip
        except ValueError as error:
            print(error, file=sys.stderr)
            return 2
        if not picked:
            typed = [f"--lanes {options.lanes or 'any'}", f"--paths {options.paths or 'any'}"]
            typed += [f"--test {name!r}" for name in options.test] + [f"--include {tag!r}" for tag in options.include]
            typed += [f"--exclude {tag!r}" for tag in options.exclude] + [f"--browser-set {options.browser_set}"]
            print(f"{' '.join(typed)} selects no case in any shard", file=sys.stderr)
            return 1
        for row in picked:
            print(row["shard"], row["lanes"], ",".join(row["paths"]) or "-")
        if options.github_output:
            with options.github_output.open("a") as output:
                for key, value in github_outputs(picked).items():
                    output.write(f"{key}={value}\n")
        return 0
    if options.electorate is not None:
        recorded = electorates(options.outputs)
        if not recorded or any(value != str(options.electorate) for value in recorded):
            print(f"Expected the plurality story with electorate {options.electorate}; "
                  f"the outputs record {recorded or 'none'}", file=sys.stderr)  # fmt: skip
            return 1
    filtered = options.require or options.test or options.include
    if not filtered or selected(options.outputs):
        return 0
    print(message(options.test, options.include, options.target, options.lanes, options.paths),
          file=sys.stderr)  # fmt: skip
    return 1


if __name__ == "__main__":
    sys.exit(main())
