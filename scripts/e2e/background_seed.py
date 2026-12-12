# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The seed of the seeded background suites, as run-battery.sh passes it to every lane.

The seed comes from `run-battery.sh --seed N`, else STEP_ROBOT_BACKGROUND_SEED, else 1. It reaches Robot as
`--variable BACKGROUND_SEED:N`, the variable both the core ballot backgrounds and the stack tally
background read, and is recorded in the results directory with the commands that replay it.

    python3 scripts/e2e/background_seed.py [--seed N] [--record FILE]   # prints "N source"
"""

import argparse
import json
import os
import sys
from pathlib import Path

DEFAULT = 1
ENVIRONMENT = "STEP_ROBOT_BACKGROUND_SEED"
ROBOT_VARIABLE = "BACKGROUND_SEED"
STACK_CASE = "A seeded background of five area settings leaves the mayoral tally unchanged"


def resolve(explicit=None, environ=os.environ):
    """(seed, source): an explicit seed wins over the environment, which wins over the default."""
    for value, source in ((explicit, "flag"), (environ.get(ENVIRONMENT), "environment")):
        if value not in (None, ""):
            text = str(value).strip()
            if not text.isdigit():
                raise ValueError(f"A background seed is a non-negative integer, not {value!r}")
            return int(text), source
    return DEFAULT, "default"


def replay(seed):
    """One-line commands that rerun both seeded background suites with this seed from a checkout."""
    return {
        "core": f"scripts/e2e/run-battery.sh --lanes core --paths ballot --seed {seed} "
        "--include family:ballot-background",
        "stack": f"scripts/e2e/run-battery.sh --lanes stack --paths tally --seed {seed} "
        f'--test "{STACK_CASE}"',
    }


def record(path, seed, source):
    Path(path).write_text(json.dumps({"seed": seed, "source": source, "replay": replay(seed)}, indent=2) + "\n")


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seed")
    parser.add_argument("--record", type=Path)
    options = parser.parse_args(arguments)
    try:
        seed, source = resolve(options.seed)
    except ValueError as error:
        print(error, file=sys.stderr)
        return 2
    if options.record:
        record(options.record, seed, source)
    print(seed, source)
    return 0


if __name__ == "__main__":
    sys.exit(main())
