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
- No battery library assigns a read-only property of BatteryElection or reads
  an attribute BatteryElection does not define, whether it subclasses the
  library or reaches it through Robot.
- The runner scripts use no Bash 4 syntax: they must run under the Bash 3.2
  that macOS ships.
"""

import argparse
import ast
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


def rustfmt_problems(required, files=None):
    """rustfmt --check on the battery examples.

    rustup installs a rustfmt proxy even without the rustfmt component; that proxy
    exits non-zero, so usability is probed with --version, without letting rustup
    install the pinned toolchain. An unusable rustfmt skips the check with a note,
    or fails it with --require-rustfmt.
    """
    files = battery_examples() if files is None else files
    if not files:
        return []
    rustfmt = os.environ.get("RUSTFMT") or shutil.which("rustfmt")
    probe = None
    if rustfmt is not None:
        probe = subprocess.run(
            [rustfmt, "--version"], cwd=ROOT, capture_output=True, text=True, check=False,
            env={**os.environ, "RUSTUP_AUTO_INSTALL": "0"},
        )  # fmt: skip
    if probe is None or probe.returncode != 0:
        if probe is None:
            detail = "not installed"
        else:
            said = (probe.stderr.strip() or probe.stdout.strip()).splitlines()
            detail = f"not usable ({rustfmt} --version exits {probe.returncode}"
            detail += f": {said[0][:200]})" if said else ")"
        reason = f"rustfmt is {detail}; the rustfmt component is missing, install it with `rustup component add rustfmt`"
        if required:
            return [reason]
        print(f"Skipping the format check of the battery examples: {reason}", file=sys.stderr)
        return []
    result = subprocess.run(
        [rustfmt, "--check", "--edition", "2021", *map(str, files)],
        cwd=ROOT, capture_output=True, text=True, check=False,
    )  # fmt: skip
    if result.returncode == 0:
        return []
    changed = sorted(set(re.findall(r"^Diff in (\S+?)(?::\d+)? ", result.stdout, re.MULTILINE)))
    detail = ", ".join(changed) or (result.stderr.strip() or result.stdout.strip())[:500]
    return [f"rustfmt --check fails: {detail}"]


LIBRARY = "BatteryElection"


def base_surface(base=BATTERY):
    tree = ast.parse((base / "common/BatteryElection.py").read_text())
    (cls,) = [n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == LIBRARY]
    members, read_only, setters = set(), set(), set()
    for node in cls.body:
        if isinstance(node, ast.FunctionDef):
            members.add(node.name)
            for decorator in node.decorator_list:
                if isinstance(decorator, ast.Name) and decorator.id == "property":
                    read_only.add(node.name)
                if isinstance(decorator, ast.Attribute) and decorator.attr == "setter":
                    setters.add(node.name)
        elif isinstance(node, (ast.Assign, ast.AnnAssign)):
            for target in getattr(node, "targets", [getattr(node, "target", None)]):
                if isinstance(target, ast.Name):
                    members.add(target.id)
    for node in ast.walk(cls):
        if isinstance(node, ast.Attribute) and isinstance(node.ctx, ast.Store):
            if isinstance(node.value, ast.Name) and node.value.id == "self":
                members.add(node.attr)
    return members, read_only - setters


def library_returns(cls):
    """Methods or properties of a user class that return the BatteryElection instance."""
    names = set()
    for node in cls.body:
        if isinstance(node, ast.FunctionDef) and any(
            isinstance(call, ast.Call)
            and isinstance(call.func, ast.Attribute)
            and call.func.attr == "get_library_instance"
            and call.args
            and isinstance(call.args[0], ast.Constant)
            and call.args[0].value == LIBRARY
            for call in ast.walk(node)
        ):
            names.add(node.name)
    return names


def is_self_attr(node, names):
    return isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) \
        and node.value.id == "self" and node.attr in names


def library_problems(base=BATTERY):
    """Attribute breaks between BatteryElection and the libraries that subclass or use it."""
    members, read_only = base_surface(base)
    found = []
    for path in sorted(base.glob("*/*.py")):
        if path.name.startswith("test_") or path.name == "BatteryElection.py":
            continue
        tree = ast.parse(path.read_text())
        for cls in [n for n in tree.body if isinstance(n, ast.ClassDef)]:
            subclass = any(ast.unparse(b) == LIBRARY for b in cls.bases)
            own = {n.name for n in cls.body if isinstance(n, ast.FunctionDef)}
            own |= {n.attr for n in ast.walk(cls) if isinstance(n, ast.Attribute)
                    and isinstance(n.ctx, ast.Store) and isinstance(n.value, ast.Name) and n.value.id == "self"}
            handles = library_returns(cls)
            for function in [n for n in ast.walk(cls) if isinstance(n, ast.FunctionDef)]:
                aliases = set()
                for node in ast.walk(function):
                    if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
                        value = node.value.func if isinstance(node.value, ast.Call) else node.value
                        if is_self_attr(value, handles) or (isinstance(value, ast.Name) and value.id in handles):
                            aliases.add(node.targets[0].id)
                for node in ast.walk(function):
                    if not isinstance(node, ast.Attribute):
                        continue
                    value = node.value.func if isinstance(node.value, ast.Call) else node.value
                    on_library = is_self_attr(value, handles) or (isinstance(value, ast.Name) and value.id in aliases | handles)
                    on_self = subclass and isinstance(value, ast.Name) and value.id == "self"
                    if not (on_library or on_self):
                        continue
                    where = f"{relative(path)}:{node.lineno}"
                    if isinstance(node.ctx, ast.Store) and node.attr in read_only and not (on_self and node.attr in own - members):
                        found.append(f"{where}: assigns {LIBRARY}.{node.attr}, a read-only property")
                    elif isinstance(node.ctx, ast.Load) and node.attr not in members and not (on_self and node.attr in own):
                        found.append(f"{where}: reads {LIBRARY}.{node.attr}, which {LIBRARY} does not define")
    return found


def relative(path):
    path = Path(path)
    return path.relative_to(ROOT) if path.is_relative_to(ROOT) else path


def bash_problems(scripts=SCRIPTS):
    problems = []
    for script in scripts:
        for number, line in enumerate(script.read_text().splitlines(), 1):
            code = line.split(" #", 1)[0]
            if code.lstrip().startswith("#"):
                continue
            problems += [f"{relative(script)}:{number}: "
                         f"{name} needs Bash 4" for name, pattern in BASH4.items() if pattern.search(code)]  # fmt: skip
    return problems


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("--require-rustfmt", action="store_true",
                        help="fail when rustfmt is not installed instead of skipping the format check")
    parser.add_argument("--require-layer-tags", action="store_true",
                        help="kept for older commands: layer-tag problems always fail")  # fmt: skip
    options = parser.parse_args(arguments)
    lanes, layers = lane_problems()
    problems = stray_workspaces() + lanes + layers + bash_problems() + library_problems()
    problems += rustfmt_problems(options.require_rustfmt)
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
