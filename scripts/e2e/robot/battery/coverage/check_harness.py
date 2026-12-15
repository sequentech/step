# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Supplementary harness checks that need no stack.

- Test-support Rust tools are cargo examples of release crates, built with the
  release lock and vendored sources: no Cargo.lock or [workspace] manifest may
  live under scripts/e2e.
- Every battery case carries exactly one lane tag and exactly one
  `layer:<evidence layer>` tag, equal to the layer of every evidence entry
  that names the case, and at most one `product:<product>` tag naming a known
  product (common/product.py); scripts/e2e/product names one of them. An
  evidence entry's optional `product` names a known product too.
- Battery examples of release crates (packages/*/examples/battery_*) are
  rustfmt-clean under each package's own rustfmt.toml.
- No battery library assigns a read-only property of BatteryElection or reads
  an attribute BatteryElection does not define, whether it subclasses the
  library or reaches it through Robot.
- The runner scripts use no Bash 4 syntax: they must run under the Bash 3.2
  that macOS ships.
- The hosted preflight collects every unit-test module under scripts/e2e: the
  workflow runs scripts.e2e.preflight, which finds them by name, and the
  planning directory's own discover step.
- A lane-stack or lane-browser suite imports, directly or through its
  resources, a library that reaches the stack or a browser (journeys client,
  bootstrap or voting, or Playwright), and a lane-core suite imports none.
- For each product, every battery case that product runs (no
  `product:<other>` tag) lands in exactly one CI shard whose lanes include its
  lane tag, every shard selects at least one case, and the aggregate coverage
  job expects exactly the matrix shards with their lanes.
- Temporary files stay under the lane's run root: no library passes its own
  `dir=` to `tempfile` and none copies an executable (journeys/scratch.py links
  them). `--temp-sites` lists every temporary file or directory a library
  makes, with the line that removes it.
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
PRODUCT_TAG = "product:"
# Every runner script: run.sh, build.sh, the battery entry point and the OVCS wrappers.
SCRIPTS = tuple(sorted(HARNESS.glob("*.sh")))
SCRATCH = HARNESS / "journeys/scratch.py"
TEMPFILE = {"mkdtemp", "mkstemp", "TemporaryDirectory", "NamedTemporaryFile", "TemporaryFile",
            "SpooledTemporaryFile"}  # fmt: skip
SELF_CLEANING = {"TemporaryDirectory", "NamedTemporaryFile", "TemporaryFile", "SpooledTemporaryFile"}
COPIES = {"copy", "copy2", "copyfile", "copytree"}
REMOVALS = {"rmtree", "remove", "unlink", "rmdir", "close"}
EXECUTABLE = re.compile(r"bin|binary|executable|step.cli|velvet|battery_", re.IGNORECASE)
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


def products():
    sys.path.insert(0, str(ROOT))
    from scripts.e2e.robot.battery.common import product

    return product.PRODUCTS


def product_problems():
    """scripts/e2e/product (or STEP_E2E_PRODUCT) names a known product."""
    sys.path.insert(0, str(ROOT))
    from scripts.e2e.robot.battery.common import product

    try:
        product.product()
    except ValueError as error:
        return [str(error)]
    return []


def lane_problems(base=BATTERY):
    from robot.api import TestSuite

    if not base.is_dir() or not any(base.rglob("*.robot")):
        return [], []
    sys.path.insert(0, str(ROOT))
    from scripts.e2e.robot.battery.coverage.coverage import LAYERS, relative

    known_products = products()
    claimed = {}
    entry_problems = []
    for path in sorted(base.glob("*/evidence.json")):
        for number, entry in enumerate(json.loads(path.read_text())):
            if "product" in entry and entry["product"] not in known_products:
                entry_problems.append(f"{relative(path)}#{number}: unknown product {entry['product']!r}, "
                                      f"expected one of {', '.join(known_products)}")  # fmt: skip
            if entry.get("suite") and entry.get("case"):
                key = (entry["suite"], entry["case"])
                claimed.setdefault(key, set()).add(entry.get("layer"))
    suite = TestSuite.from_file_system(str(base))
    problems, layer_problems = entry_problems, []

    def visit(suite):
        for test in suite.tests:
            where = f"{relative(suite.source)}: {test.name!r}"
            lanes = LANES.intersection(str(tag) for tag in test.tags)
            if len(lanes) != 1:
                problems.append(f"{where} has lane tags {sorted(lanes)}")
            named = sorted(str(tag)[len(PRODUCT_TAG):] for tag in test.tags if str(tag).startswith(PRODUCT_TAG))
            if len(named) > 1 or not set(named) <= set(known_products):
                problems.append(f"{where} needs at most one product tag naming one of "
                                f"{', '.join(known_products)}, has {named}")  # fmt: skip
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


def _owner(node, parents):
    """The name a temporary path is stored under, e.g. `self.workdir` or `staged`."""
    parent = parents.get(node)
    while parent is not None and not isinstance(parent, (ast.Assign, ast.AnnAssign, ast.withitem, ast.stmt)):
        parent = parents.get(parent)
    if isinstance(parent, ast.withitem):
        return "with"
    targets = getattr(parent, "targets", None) or [getattr(parent, "target", None)]
    target = next((t for t in targets if t is not None), None)
    return ast.unparse(target) if target is not None else None


def temp_sites(base=HARNESS):
    """Each temporary file or directory a library makes, with its removal; problems apart."""
    sites, problems = [], []
    for path in sorted(base.rglob("*.py")):
        if path.name.startswith("test_") or path == SCRATCH:
            continue
        tree = ast.parse(path.read_text())
        parents = {child: node for node in ast.walk(tree) for child in ast.iter_child_nodes(node)}
        calls = [n for n in ast.walk(tree) if isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute)]
        removals = [(n.lineno, ast.unparse(n)) for n in calls if n.func.attr in REMOVALS]
        where = lambda node: f"{relative(path)}:{node.lineno}"  # noqa: E731
        for node in calls:
            module = ast.unparse(node.func.value)
            if module == "tempfile" and node.func.attr in TEMPFILE:
                directory = next((k.value for k in node.keywords if k.arg == "dir"), None)
                if directory is not None and "run_root" not in ast.unparse(directory):
                    problems.append(f"{where(node)}: tempfile.{node.func.attr} with its own dir= "
                                    "outside the run root")  # fmt: skip
                owner = _owner(node, parents)
                if node.func.attr in SELF_CLEANING or owner == "with":
                    cleanup = "removed by its context or on close"
                else:
                    name = (owner or "").split("[")[0]
                    found = [f"line {line}: {text}" for line, text in removals
                             if name and re.search(rf"\b{re.escape(name)}\b", text)]  # fmt: skip
                    cleanup = found[0] if found else "only with the run root at lane end"
                sites.append(f"{where(node)}: tempfile.{node.func.attr} -> {owner or '?'}; {cleanup}")
            if (module == "shutil" and node.func.attr in COPIES) or (module == "os" and node.func.attr == "link"):
                source = ast.unparse(node.args[0]) if node.args else ""
                if EXECUTABLE.search(source):
                    problems.append(f"{where(node)}: {module}.{node.func.attr}({source}) copies an executable; "
                                    "use scratch.link_executable")  # fmt: skip
    return sites, problems


RUNTIME_MODULES = {"scripts.e2e.journeys.client", "scripts.e2e.journeys.bootstrap", "scripts.e2e.journeys.voting",
                   "playwright"}  # fmt: skip


def _module_file(name, origin):
    """The harness file a Python import names, or None outside scripts/e2e."""
    for candidate in (ROOT / Path(*name.split(".")), origin.parent / Path(*name.split("."))):
        for path in (candidate.with_suffix(".py"), candidate / "__init__.py"):
            if path.is_file() and path.is_relative_to(HARNESS):
                return path
    return None


def _imports(path):
    names = []
    for node in ast.walk(ast.parse(path.read_text())):
        if isinstance(node, ast.Import):
            names += [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom):
            if node.level:
                package = ".".join(path.relative_to(ROOT).parent.parts[: len(path.relative_to(ROOT).parent.parts)
                                                                        - node.level + 1])  # fmt: skip
                base = f"{package}.{node.module}" if node.module else package
            else:
                base = node.module or ""
            names.append(base)
            names += [f"{base}.{alias.name}" for alias in node.names]
    return names


def reaches_runtime(path, seen=None):
    """Whether a Python library imports, at any depth, a module that talks to the stack or a browser."""
    seen = set() if seen is None else seen
    if path in seen:
        return False
    seen.add(path)
    for name in _imports(path):
        if name in RUNTIME_MODULES or name.split(".")[0] == "playwright":
            return True
        found = _module_file(name, path)
        if found is not None and reaches_runtime(found, seen):
            return True
    return False


def _suite_libraries(path, seen=None):
    """Python library files a suite or resource imports, following its resource files."""
    from robot.running.builder import ResourceFileBuilder

    seen = set() if seen is None else seen
    if path in seen:
        return []
    seen.add(path)
    model = ResourceFileBuilder().build(str(path)) if path.suffix == ".resource" else None
    imports = model.imports if model is not None else _suite_imports(path)
    found = []
    for item in imports:
        name = str(item.name).replace("${CURDIR}", str(path.parent))
        target = (path.parent / name).resolve()
        if item.type.upper() == "LIBRARY" and target.suffix == ".py" and target.is_file():
            found.append(target)
        elif item.type.upper() == "RESOURCE" and target.is_file():
            found += _suite_libraries(target, seen)
    return found


def _suite_imports(path):
    from robot.api import TestSuite

    return TestSuite.from_file_system(str(path)).resource.imports


def runtime_problems(base=BATTERY):
    """Lane tags agree with the libraries a suite loads."""
    from robot.api import TestSuite

    problems = []
    for path in sorted(base.rglob("*.robot")):
        suite = TestSuite.from_file_system(str(path))
        lanes = {str(tag) for test in suite.tests for tag in test.tags} & LANES
        if not lanes:
            continue
        runtime = [lib for lib in _suite_libraries(path.resolve()) if reaches_runtime(lib)]
        if lanes & {"lane-stack", "lane-browser"} and not runtime:
            problems.append(f"{relative(path)}: {sorted(lanes)} but no library reaches the stack or a browser")
        if "lane-core" in lanes and runtime:
            names = ", ".join(sorted({lib.name for lib in runtime}))
            problems.append(f"{relative(path)}: lane-core but imports {names}, which reach the stack or a browser")
    return problems


WORKFLOW = ROOT / ".github/workflows/robot-election.yml"
PLAN = HARNESS / "battery-shards.json"
PLURALITY = HARNESS / "robot/plurality.robot"
SHARD_LANES = ("core", "plurality", "stack", "browser")
# What the workflow must contain so its matrix and its aggregate derive from the plan job.
DERIVED = {
    "matrix": "include: ${{ fromJSON(needs.plan.outputs.matrix) }}",
    "ROBOT_SHARDS": "ROBOT_SHARDS: ${{ needs.plan.outputs.shards }}",
}


def shard_problems(plan=PLAN, workflow=WORKFLOW, base=BATTERY, plurality=PLURALITY):
    """The CI shard plan partitions the battery: each lane-tagged case runs in exactly one shard
    that runs its lane, every shard selects a case (the plurality shard, the plurality story), and
    the workflow's matrix and expected shards derive from the plan instead of restating it."""
    from robot.api import TestSuite
    from robot.errors import DataError

    if not plan.is_file():
        return [f"{relative(plan)}: no such shard plan"]
    if not workflow.is_file():
        return [f"{relative(workflow)}: no such workflow"]
    shards = json.loads(plan.read_text()).get("shards") or []
    if not shards:
        return [f"{relative(plan)}: no shards"]
    problems, names = [], set()
    for shard in shards:
        name, lanes, paths = shard.get("shard"), str(shard.get("lanes", "")), shard.get("paths")
        if name in names:
            problems.append(f"{relative(plan)}: shard {name} is listed twice")
        names.add(name)
        if not isinstance(paths, list):
            problems.append(f"{relative(plan)}: shard {name}: paths must be a list")
            continue
        unknown = [lane for lane in lanes.split(",") if lane not in SHARD_LANES]
        if unknown or not lanes:
            problems.append(f"{relative(plan)}: shard {name} has an unknown lane: {lanes!r}")
        for path in paths:
            if ".." in path.split("/") or not (base / path).exists():
                problems.append(f"{relative(plan)}: shard {name} runs {path}, which does not exist")
    if problems:
        return problems

    def cases(target):
        found = []

        def visit(suite):
            found.extend((relative(suite.source), test.name, {str(t) for t in test.tags}) for test in suite.tests)
            for child in suite.suites:
                visit(child)

        try:
            visit(TestSuite.from_file_system(str(target)))
        except DataError:  # a suite without cases
            pass
        return found

    known, found, by_product = products(), {}, {}
    for product in known:
        # A product's run leaves out the cases tagged for the other product (run-battery.sh --exclude).
        excluded = {f"{PRODUCT_TAG}{other}" for other in known if other != product}

        def runs(target):
            if target not in found:
                found[target] = cases(target)
            return [case for case in found[target] if not case[2] & excluded]

        every = runs(base)
        placed = {(source, name): [] for source, name, _ in every}
        selected = set()
        for shard in shards:
            lanes = shard["lanes"].split(",")
            if "plurality" in lanes and plurality.is_file() and runs(plurality):
                selected.add(shard["shard"])
            wanted = {f"lane-{lane}" for lane in lanes}
            for target in [base / path for path in shard["paths"]] or [base]:
                for source, name, tags in runs(target):
                    if tags & wanted:
                        placed[(source, name)].append(shard["shard"])
                        selected.add(shard["shard"])
        found_here = []
        for source, name, tags in every:
            lanes = sorted(tag for tag in tags if tag in LANES)
            where = placed[(source, name)]
            if lanes and len(where) != 1:
                found_here.append(f"{source}: {name!r} ({', '.join(lanes)}) runs in {len(where)} shards: {sorted(where)}")
        found_here += [f"{relative(plan)}: shard {shard['shard']} selects no case" for shard in shards
                       if shard["shard"] not in selected]  # fmt: skip
        for problem in found_here:
            by_product.setdefault(problem, []).append(product)
    # A problem of every product's selection is reported once; one of a single product names it.
    for problem, names in by_product.items():
        problems.append(problem if len(names) == len(known) else f"{', '.join(names)} selection: {problem}")
    text = workflow.read_text()
    if re.search(r"^\s*- shard: ", text, re.MULTILINE):
        problems.append(f"{relative(workflow)}: a static shard matrix restates {relative(plan)}; derive it from the plan job")
    for what, expected in DERIVED.items():
        if expected not in text:
            problems.append(f"{relative(workflow)}: the {what} does not derive from the plan job ({expected})")
    if f"--plan {relative(plan) if plan.is_relative_to(ROOT) else plan.name}" not in text:
        problems.append(f"{relative(workflow)}: the plan job does not select from --plan {relative(plan)}")
    return problems


def preflight_problems(workflow=ROOT / ".github/workflows/robot-election.yml"):
    sys.path.insert(0, str(ROOT))
    from scripts.e2e import preflight

    if not workflow.is_file():
        return [f"{relative(workflow)}: no such workflow"]
    text = workflow.read_text()
    problems = [f"{relative(workflow)} does not run {command}" for command in
                ("python3 -m scripts.e2e.preflight", "unittest discover -s scripts/e2e/robot/planning")
                if command not in text]  # fmt: skip
    collected = set(preflight.modules())
    for path in sorted(HARNESS.rglob("test_*.py")):
        name = ".".join(path.relative_to(ROOT).with_suffix("").parts)
        own = any(path.is_relative_to(directory) for directory in preflight.OWN_DISCOVERY)
        if "__pycache__" not in path.parts and not own and name not in collected:
            problems.append(f"{relative(path)}: no preflight step collects this test module")
    return problems


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0], allow_abbrev=False)
    parser.add_argument("--require-rustfmt", action="store_true",
                        help="fail when rustfmt is not installed instead of skipping the format check")
    parser.add_argument("--require-layer-tags", action="store_true",
                        help="kept for older commands: layer-tag problems always fail")  # fmt: skip
    parser.add_argument("--temp-sites", action="store_true",
                        help="list every temporary file or directory a library makes, with its removal")
    options = parser.parse_args(arguments)
    sites, temp_problems = temp_sites()
    if options.temp_sites:
        print("\n".join(sites))
    lanes, layers = lane_problems()
    problems = product_problems() + stray_workspaces() + lanes + layers + bash_problems() + library_problems()
    problems += temp_problems
    problems += preflight_problems() + shard_problems() + runtime_problems()
    problems += rustfmt_problems(options.require_rustfmt)
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
