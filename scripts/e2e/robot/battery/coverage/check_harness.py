# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Supplementary harness checks that need no stack.

- Test-support Rust tools are cargo examples of release crates, built with the
  release lock and vendored sources: no Cargo.lock or [workspace] manifest may
  live under scripts/e2e.
- Every battery case carries exactly one lane tag and exactly one
  `layer:<evidence layer>` tag, equal to the layer of every evidence entry
  that names the case.
- Battery examples of release crates (packages/*/examples/battery_*) are
  rustfmt-clean under each package's own rustfmt.toml.
- The runner scripts use no Bash 4 syntax: they must run under the Bash 3.2
  that macOS ships.

Layer-tag problems are printed always and fail the check with
--require-layer-tags.
"""

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
HARNESS = ROOT / "scripts/e2e"
BATTERY = HARNESS / "robot/battery"
LANES = {"lane-core", "lane-stack", "lane-browser"}
SCRIPTS = (HARNESS / "run.sh", HARNESS / "build.sh")
BASH4 = {
    "mapfile or readarray": re.compile(r"\b(mapfile|readarray)\b"),
    "associative array": re.compile(r"\b(declare|local|typeset)\s+-[a-zA-Z]*A"),
    "name reference": re.compile(r"\b(declare|local|typeset)\s+-[a-zA-Z]*n\b"),
    "case conversion expansion": re.compile(r"\$\{[A-Za-z_][A-Za-z_0-9]*(\[[^]]*\])?(,,?|\^\^?)"),
    "transformation expansion": re.compile(r"\$\{[A-Za-z_][A-Za-z_0-9]*(\[[^]]*\])?@[QEPAaKUuL]\}"),
    "&>> redirection": re.compile(r"&>>"),
    "|& pipe": re.compile(r"\|&"),
    "negative array index": re.compile(r"\[-\d+\]\}"),
    "wait -n": re.compile(r"\bwait\s+-n\b"),
    "[[ -v ]] test": re.compile(r"\[\[\s+-v\b"),
    "coproc": re.compile(r"\bcoproc\b"),
    "globstar or lastpipe": re.compile(r"shopt\s+-s\s+(globstar|lastpipe)"),
}


def stray_workspaces(base=HARNESS):
    problems = [f"{path}: own lock file" for path in base.rglob("Cargo.lock")]
    for manifest in base.rglob("Cargo.toml"):
        if re.search(r"^\s*\[workspace\]", manifest.read_text(), re.MULTILINE):
            problems.append(f"{manifest}: own [workspace]")
        else:
            problems.append(f"{manifest}: standalone crate; use a release crate example")
    return problems


def lane_problems(base=BATTERY):
    from robot.api import TestSuite

    if not base.is_dir() or not any(base.rglob("*.robot")):
        return [], []
    sys.path.insert(0, str(ROOT))
    from scripts.e2e.robot.battery.coverage.coverage import LAYERS, relative

    claimed = {}
    for path in sorted(base.glob("*/evidence.json")):
        for entry in json.loads(path.read_text()):
            if entry.get("suite") and entry.get("case"):
                key = (entry["suite"], entry["case"])
                claimed.setdefault(key, set()).add(entry.get("layer"))
    suite = TestSuite.from_file_system(str(base))
    problems, layer_problems = [], []

    def visit(suite):
        for test in suite.tests:
            where = f"{relative(suite.source)}: {test.name!r}"
            lanes = LANES.intersection(str(tag) for tag in test.tags)
            if len(lanes) != 1:
                problems.append(f"{where} has lane tags {sorted(lanes)}")
            layers = {str(tag)[6:] for tag in test.tags if str(tag).startswith("layer:")}
            if len(layers) != 1 or not layers <= LAYERS:
                layer_problems.append(f"{where} needs exactly one known layer: tag, has {sorted(layers)}")
            evidence = claimed.get((relative(suite.source), test.name), set())
            if evidence and evidence != layers:
                layer_problems.append(f"{where} is tagged {sorted(layers)} but its evidence says {sorted(evidence)}")
        for child in suite.suites:
            visit(child)

    visit(suite)
    return problems, layer_problems


def battery_examples(base=ROOT / "packages"):
    found = []
    for example in sorted(base.glob("*/examples/battery_*")):
        found += sorted(example.rglob("*.rs")) if example.is_dir() else [example]
    return [path for path in found if path.suffix == ".rs"]


def rustfmt_problems(required):
    files = battery_examples()
    rustfmt = os.environ.get("RUSTFMT") or shutil.which("rustfmt")
    if not files:
        return []
    if rustfmt is None:
        return ["rustfmt is not installed"] if required else []
    result = subprocess.run(
        [rustfmt, "--check", "--edition", "2021", *map(str, files)],
        cwd=ROOT, capture_output=True, text=True, check=False,
    )  # fmt: skip
    if result.returncode == 0:
        return []
    changed = sorted(set(re.findall(r"^Diff in (\S+?)(?::\d+)? ", result.stdout, re.MULTILINE)))
    detail = ", ".join(changed) or (result.stderr.strip() or result.stdout.strip())[:500]
    return [f"rustfmt --check fails: {detail}"]


def bash_problems(scripts=SCRIPTS):
    problems = []
    for script in scripts:
        for number, line in enumerate(script.read_text().splitlines(), 1):
            code = line.split(" #", 1)[0]
            if code.lstrip().startswith("#"):
                continue
            problems += [f"{script.relative_to(ROOT) if script.is_relative_to(ROOT) else script}:{number}: "
                         f"{name} needs Bash 4" for name, pattern in BASH4.items() if pattern.search(code)]  # fmt: skip
    return problems


def main():
    arguments = sys.argv[1:]
    lanes, layers = lane_problems()
    problems = stray_workspaces() + lanes + bash_problems() + rustfmt_problems("--require-rustfmt" in arguments)
    for problem in problems + layers:
        print(problem, file=sys.stderr)
    if layers:
        print(f"{len(layers)} layer-tag problems", file=sys.stderr)
    return 1 if problems or (layers and "--require-layer-tags" in arguments) else 0


if __name__ == "__main__":
    sys.exit(main())
