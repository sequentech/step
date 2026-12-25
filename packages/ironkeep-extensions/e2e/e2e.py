#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
#
# SPDX-License-Identifier: AGPL-3.0-only
"""The same steps against Ironkeep with our modules and against Keycloak with those in Java, and what differs.

    e2e.py [--only ironkeep|keycloak] [--verbose] [FLOW..]

`stack.sh up` starts both. The flows are the functions `flow_*` in flows.py. Each gets fresh users, notes what it sees after each
step, and its notes on both servers are compared: `=` the same, `~` the same but for the wording, `!` something else.
"""

import argparse
import json
import sys
import time
import traceback

import flows
from site_under_test import SERVERS, Notes, Site


def run(server, name):
    notes = Notes()
    started = time.time()
    try:
        getattr(flows, f"flow_{name}")(Site(server), notes)
    except Exception as error:  # whatever stops a flow is a result
        where = traceback.extract_tb(error.__traceback__)
        line = next((f.lineno for f in reversed(where) if f.filename.endswith("flows.py")), 0)
        notes.add("stopped", f"flows.py:{line} {type(error).__name__}: {error}"[:700])
    notes.seconds = time.time() - started
    return notes


def compare(name, ours, theirs, verbose):
    marks = []
    steps = list(dict.fromkeys([*theirs.seen, *ours.seen]))
    for step in steps:
        a, b = ours.seen.get(step), theirs.seen.get(step)
        mark = "=" if a == b else "~" if a and b and a[0] == b[0] else "!"
        marks.append(mark)
        if mark != "=" or verbose:
            print(f"  {mark} {step}")
            if mark == "=":
                print(f"      both      {show(a)}")
            else:
                print(f"      ironkeep  {show(a)}\n      keycloak  {show(b)}")
    return marks


def show(value):
    return "-" if value is None else " | ".join(v if isinstance(v, str) else json.dumps(v, sort_keys=True) for v in value if v not in ("", None))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", choices=[*SERVERS])
    parser.add_argument("--verbose", action="store_true")
    parser.add_argument("flows", nargs="*")
    options = parser.parse_args()
    known = [n.removeprefix("flow_") for n in vars(flows) if n.startswith("flow_")]
    unknown = set(options.flows) - set(known)
    if unknown:
        sys.exit(f"no flow {', '.join(unknown)}; there are: {', '.join(known)}")
    table = []
    for name in options.flows or known:
        print(f"{name}")
        if options.only:
            for step, seen in run(SERVERS[options.only], name).seen.items():
                print(f"    {step}: {show(seen)}")
            continue
        theirs, ours = run(SERVERS["keycloak"], name), run(SERVERS["ironkeep"], name)
        table.append((name, compare(name, ours, theirs, options.verbose)))
    if table:
        print(f"\n{'flow':32} {'same':>5} {'words':>6} {'other':>6}")
        for name, marks in table:
            print(f"{name:32} {marks.count('='):5} {marks.count('~'):6} {marks.count('!'):6}")
    sys.exit(any("!" in marks for _, marks in table))


if __name__ == "__main__":
    main()
