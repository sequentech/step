# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Fail a filtered run that selected no case in any lane.

run.sh calls this after the lanes when the caller gave --test or --include. Robot runs every lane with
--runemptysuite, so a mistyped name would otherwise end in success with nothing run. The count comes
from each lane's output.xml statistics; a lane with no case is fine as long as another lane ran one.

    python3 scripts/e2e/selection.py --test NAME --include TAG --target DIR_OR_SUITE OUTPUT.xml...
"""

import argparse
import difflib
import sys
import xml.etree.ElementTree as ElementTree


def selected(outputs):
    """Cases each output's statistics count, summed over the lanes."""
    total = 0
    for output in outputs:
        stat = ElementTree.parse(output).getroot().find("statistics/total/stat")
        if stat is not None:
            total += sum(int(stat.get(key, 0)) for key in ("pass", "fail", "skip"))
    return total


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


def message(tests, includes, targets):
    typed = [f"--test {name!r}" for name in tests] + [f"--include {tag!r}" for tag in includes]
    lines = [f"The filter {' '.join(typed)} selected no case in any lane.",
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


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--test", action="append", default=[])
    parser.add_argument("--include", action="append", default=[])
    parser.add_argument("--target", action="append", default=[])
    parser.add_argument("outputs", nargs="*")
    options = parser.parse_args(arguments)
    if not (options.test or options.include) or selected(options.outputs):
        return 0
    print(message(options.test, options.include, options.target), file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
