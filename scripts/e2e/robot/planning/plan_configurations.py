#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

"""List proposed election configurations. This command does not run an election."""

import argparse
import hashlib
import itertools
import json
from pathlib import Path

from readable_stories import describe

MODEL = Path(__file__).with_name("configuration-model.json")


def matches(row, pattern):
    return all(row[name] == level for name, level in pattern.items())


def build_candidates(battery, branch):
    factors = dict(battery["factors"])
    factors.update(battery.get("branch_factors", {}).get(branch, {}))
    for name, levels in factors.items():
        if not levels or len(levels) != len(set(levels)):
            raise ValueError(f"{battery['id']}: empty or duplicate levels for {name}")

    exclusions = battery.get("exclude", []) + battery.get("branch_exclude", {}).get(
        branch, []
    )
    required = {
        case["id"]: case["when"]
        for case in battery.get("must", [])
        if branch in case.get("branches", [branch])
    }
    available_cases = [
        case
        for case in battery.get("must", [])
        if branch in case.get("branches", [branch])
    ]
    if len(required) != len(available_cases):
        raise ValueError(f"{battery['id']}: duplicate required case id")
    for pattern in [*exclusions, *required.values()]:
        if not pattern or any(
            level not in factors.get(name, []) for name, level in pattern.items()
        ):
            raise ValueError(f"{battery['id']}: unknown factor or level in {pattern}")

    candidates = []
    feasible_pairs = set()
    seen_levels = {name: set() for name in factors}
    seen_required = set()
    for levels in itertools.product(*factors.values()):
        row = dict(zip(factors, levels))
        if any(matches(row, pattern) for pattern in exclusions):
            continue
        pairs = set(itertools.combinations(row.items(), 2))
        named = {name for name, pattern in required.items() if matches(row, pattern)}
        obligations = {("pair", pair) for pair in pairs}
        obligations.update(("level", item) for item in row.items())
        obligations.update(("named", name) for name in named)
        candidates.append((row, obligations, named))
        feasible_pairs.update(pairs)
        seen_required.update(named)
        for name, value in row.items():
            seen_levels[name].add(value)

    if not candidates or seen_required != set(required):
        raise ValueError(f"{battery['id']}: infeasible battery or named case")
    if any(seen_levels[name] != set(levels) for name, levels in factors.items()):
        raise ValueError(f"{battery['id']}: excluded every row for a declared level")
    return candidates, len(feasible_pairs), len(required)


def select_rows(candidates):
    remaining = set().union(*(obligations for _, obligations, _ in candidates))
    selected = []
    while remaining:
        # Source order breaks ties, so repeated runs choose the same rows.
        choice = max(candidates, key=lambda entry: len(entry[1] & remaining))
        selected.append(choice)
        remaining.difference_update(choice[1])
    return selected


def main():
    model = json.loads(MODEL.read_text(encoding="utf-8"))
    batteries = {battery["id"]: battery for battery in model["batteries"]}
    if len(batteries) != len(model["batteries"]):
        raise ValueError("Duplicate battery id in configuration model")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch", choices=model["source_revisions"], required=True)
    parser.add_argument(
        "--battery", choices=batteries, help="Limit output to one battery"
    )
    parser.add_argument("--format", choices=["summary", "stories", "jsonl"])
    parser.add_argument(
        "--all", action="store_true", help="List all feasible rows within each battery"
    )
    parser.add_argument(
        "--case",
        help="Replay one stable case ID, including rows outside the reduced plan",
    )
    args = parser.parse_args()
    batteries = {
        name: battery
        for name, battery in batteries.items()
        if args.branch in battery.get("branches", [args.branch])
    }
    if args.battery and args.battery not in batteries:
        parser.error(f"{args.battery} is unavailable on {args.branch}")
    if args.format is None:
        args.format = "stories" if args.case else "summary"
    if args.case and args.format == "summary":
        parser.error("A case can be displayed as stories or jsonl")

    selected_batteries = (
        [batteries[args.battery]] if args.battery else batteries.values()
    )
    if args.format == "summary":
        print("battery\tfeasible_rows\tplanned_rows\tfeasible_pairs\tnamed_obligations")
    for battery in selected_batteries:
        candidates, pairs, named = build_candidates(battery, args.branch)
        selected = candidates if args.all or args.case else select_rows(candidates)
        if args.format == "summary":
            print(battery["id"], len(candidates), len(selected), pairs, named, sep="\t")
            continue
        for row, _, obligations in selected:
            record = {"branch": args.branch, "battery": battery["id"], "factors": row}
            digest = hashlib.sha256(
                json.dumps(record, sort_keys=True).encode()
            ).hexdigest()[:12]
            record.update(
                id=f"{battery['id']}-{digest}", required_cases=sorted(obligations)
            )
            if args.case and args.case != record["id"]:
                continue
            record["story"] = describe(battery["id"], row)
            if args.format == "stories":
                story = record["story"]
                print(f"{story['title']}  [{record['id']}]")
                for step in ("given", "when", "then"):
                    sentence = story[step]
                    if sentence.startswith(
                        (
                            "The ",
                            "An ",
                            "One ",
                            "Two ",
                            "Both ",
                            "No ",
                            "This ",
                            "Only ",
                            "Four ",
                            "Six ",
                        )
                    ):
                        sentence = sentence[0].lower() + sentence[1:]
                    print(f"  {step.title()} {sentence}")
                print()
            else:
                print(json.dumps(record, ensure_ascii=False))
            if args.case:
                return
    if args.case:
        parser.error("No matching case in the selected branch and battery")


if __name__ == "__main__":
    main()
