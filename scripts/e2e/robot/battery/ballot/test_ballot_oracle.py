# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Independent oracle for the ballot meaning family.

The expected outcome of every row is computed here from the rules stated below,
read from OVCS source, and compared with the literal tables of the Robot suites
and with family.json. Nothing here calls the code under test, so a table that
drifts from the stated rule, or a rule that OVCS changes, fails this test.

Rules (OVCS source):
- Voting screen (sequent-core util/voting_screen.rs:19 and :142). The voter must
  change the ballot when a contest has an Explicit error or an error under the
  not-allowed invalid vote policy, or no selection under the not-allowed blank vote
  policy. A warning dialog shows when a contest has errors under a policy other than
  allowed or allowed-with-exclusive-explicit, an explicit invalid mark under
  warn-invalid-implicit-and-explicit, or no selection under the warn blank vote policy.
- Decoded alerts and errors (ballot_codec/checker.rs:153 check_blank_vote_policy,
  :331 check_invalid_vote_policy; called by raw_ballot.rs and multi_ballot.rs). An
  explicit invalid mark gives the Explicit error errors.explicit.notAllowed under
  not-allowed and the alert errors.explicit.alert under
  warn-invalid-implicit-and-explicit. An empty contest without a marker gives
  errors.implicit.blankVote: an error under not-allowed, an alert under warn and
  warn-only-in-review, nothing under allowed. A selected marker option counts as a
  selection. A declined packed ballot skips the selection policies
  (multi_ballot.rs, `if !is_ballot_declined`).
- Explicit invalid in the decode: the packed decoder lists the invalid option among
  the selections (multi_ballot.rs, `explicit_invalid_candidate`); the per-contest
  decoder only sets the mark.
- Voting portal (voting-portal StartScreen.tsx:89 and VotingScreen.tsx:389): decline
  is offered, and an all-empty ballot is marked wholly blank, only when the election
  enables it and contests are packed (multiple-contests).
- Tally (velvet counting_algorithm/utils.rs:81 classify_ballot; generate_reports.rs
  blank_ballots): a declined empty ballot is declined, not counted; an explicit
  invalid mark is an explicit invalid vote; the blank option is an explicit blank
  vote; an empty contest is an implicit blank vote; valid votes include blank ones.
  The election's whole blank ballot count is reported only when whole blank ballots
  are enabled and contests are packed.
- Over-votes in the packed layout (sequent-core ballot_style.rs:211
  resolve_multi_contest_encoding_mode; ballot_codec/multi_ballot.rs get_bases and
  encode_contest). An election is published expanded-capacity when one of its
  contests' over-vote policies is allowed, allowed-with-msg or
  allowed-with-msg-and-alert, else legacy. A contest has one vote slot per ordinary
  candidate under expanded-capacity and max_votes slots under legacy; the encoder
  refuses more ordinary choices than slots. A decoded selection past max_votes
  carries errors.implicit.selectedMax, an implicit invalid vote that adds no
  candidate votes (velvet plurality_at_large.rs counts candidates of valid ballots).
"""

import json
import re
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
FAMILY = json.loads((HERE / "family.json").read_text())
PACKED = "multiple-contests"
SETTING_NAMES = ("blank votes", "invalid votes", "whole blank ballots", "decline", "encryption")


# The oracle


def decline_offered(row):
    return row["decline"] == "enabled" and row["encryption"] == PACKED


def whole_blank_marked(row):
    return row["whole blank ballots"] == "enabled" and row["encryption"] == PACKED


def screen(row, voter):
    if voter == "Di":
        return "not shown"
    if voter == "Bo":
        return {"not-allowed": "must change the ballot",
                "warn-invalid-implicit-and-explicit": "warned"}.get(row["invalid votes"], "continues")  # fmt: skip
    if voter == "Ed":
        return {"not-allowed": "must change the ballot", "warn": "warned"}.get(
            row["blank votes"], "continues"
        )
    return "continues"


def empty_contest(row):
    if row["blank votes"] in ("warn", "warn-only-in-review"):
        return "nothing; alerts: implicit.blankVote"
    return "nothing"


def meaning(row, voter):
    """(voting screen, ballot, Mayor, Council, marks) as the meaning table writes them."""
    shown = screen(row, voter)
    if shown == "must change the ballot":
        return (shown, "-", "-", "-", "-")
    if voter == "Di":
        return (shown, "accepted", "nothing", "nothing", "declined")
    if voter == "Bo":
        mayor = ("Invalid vote" if row["encryption"] == PACKED else "nothing") + " + invalid mark"
        if row["invalid votes"] == "warn-invalid-implicit-and-explicit":
            mayor += "; alerts: explicit.alert"
        return (shown, "accepted", mayor, "Y", "none")
    if voter == "Ed":
        marks = "whole blank" if whole_blank_marked(row) else "none"
        return (shown, "accepted", empty_contest(row), empty_contest(row), marks)
    mayor = {"Ada": "A", "Cy": "Blank vote"}[voter]
    return (shown, "accepted", mayor, "X", "none")


def meaning_voters(row):
    return ["Ada", "Bo", "Cy"] + (["Di"] if decline_offered(row) else []) + ["Ed"]


def service_actions(row):
    bo = ("does not cast: the voting screen refuses the invalid mark"
          if row["invalid votes"] == "not-allowed" else "marks Mayor invalid")  # fmt: skip
    di = "declines" if decline_offered(row) else "does not cast: the ballot offers no decline"
    if row["blank votes"] == "not-allowed":
        ed = "does not cast: the voting screen refuses an empty contest"
    elif whole_blank_marked(row):
        ed = "leaves Mayor empty, ballot marked wholly blank"
    else:
        ed = "leaves Mayor empty"
    return {"Ada": "votes A", "Bo": bo, "Cy": "chooses the blank option", "Di": di, "Ed": ed}


def service_counts(row):
    actions = service_actions(row)
    casts = {v: not a.startswith("does not cast") for v, a in actions.items()}
    if whole_blank_marked(row):
        whole_blank = str(int(casts["Ed"]))
    else:
        whole_blank = "not reported"
    return {
        "valid": str(1 + 1 + int(casts["Ed"])),
        "explicit blank": "1",
        "implicit blank": str(int(casts["Ed"])),
        "explicit invalid": str(int(casts["Bo"])),
        "A": "1",
        "B": "0",
        "Blank vote option": "1",
        "Invalid vote option": str(int(casts["Bo"])),
        "declined": str(int(casts["Di"])),
        "whole blank ballots": whole_blank,
    }


EXPANDING_OVER_VOTE_POLICIES = ("allowed", "allowed-with-msg", "allowed-with-msg-and-alert")
OVER_VOTE_REFUSED = "does not cast: the packed encoder refuses votes for A and B"


def packed_layout(row):
    policy = row["Mayor contest over_vote_policy"]
    return "expanded-capacity" if policy in EXPANDING_OVER_VOTE_POLICIES else "legacy"


def over_vote_outcome(row):
    """Bo marks A and B (two ordinary candidates) in a Mayor contest of max_votes 1."""
    ordinary, max_votes = 2, 1
    slots = ordinary if packed_layout(row) == "expanded-capacity" else max_votes
    encoded = ordinary <= slots
    actions = dict(service_actions(row), Bo="votes A and B" if encoded else OVER_VOTE_REFUSED)
    casts = {v: not a.startswith("does not cast") for v, a in actions.items()}
    counts = {
        "valid": str(1 + 1 + int(casts["Ed"])),
        "explicit blank": "1",
        "implicit blank": str(int(casts["Ed"])),
        "explicit invalid": "0",
        "implicit invalid": str(int(encoded)),
        "A": "1",
        "B": "0",
        "Blank vote": "1",
        "Invalid vote": "0",
        "declined": str(int(casts["Di"])),
        "whole blank ballots": str(int(casts["Ed"])) if whole_blank_marked(row) else "not reported",
    }
    return packed_layout(row), not encoded, actions, counts


# Reading the Robot tables


def robot_sections(path):
    sections, name = {}, None
    for line in path.read_text().splitlines():
        match = re.match(r"^\*\*\* (.+?) \*\*\*", line)
        if match:
            name = match.group(1).split("  ")[0].strip()
            sections[name] = []
        elif name:
            sections[name].append(line)
    return sections


def cells(line):
    return [cell for cell in re.split(r" {2,}|\t", line.strip()) if cell]


def robot_dictionaries(lines):
    """`&{NAME}    k=v ...` with `...` continuations, as {NAME: {k: v}}."""
    result, current = {}, None
    for line in lines:
        parts = cells(line)
        if not parts:
            continue
        if parts[0].startswith("&{"):
            current = parts[0][2:-1]
            result[current] = {}
            parts = parts[1:]
        elif parts[0] == "...":
            parts = parts[1:]
        else:
            current = None
            continue
        for part in parts:
            key, value = part.split("=", 1)
            result[current][key] = value
    return result


def settings_of(dictionary):
    return {key: dictionary[key] for key in SETTING_NAMES if key in dictionary}


class MeaningTable(unittest.TestCase):
    """ballot-meaning.robot: every case equals the oracle; every offered voter has a case."""

    def setUp(self):
        sections = robot_sections(HERE / "ballot-meaning.robot")
        self.rows = {
            name: values
            for name, values in robot_dictionaries(sections["Variables"]).items()
            if name.startswith(("ROW ", "CONTROL "))
        }
        self.cases = []
        for line in sections["Test Cases"]:
            parts = cells(line)
            if len(parts) == 8 and not line.startswith(" "):
                self.cases.append(parts)

    def test_every_case_matches_the_oracle(self):
        self.assertEqual(len(self.cases), 128)
        for name, row, voter, *expected in self.cases:
            settings = self.rows[row[2:-1]]
            with self.subTest(case=name):
                self.assertEqual(tuple(expected), meaning(settings, voter))

    def test_portal_blank_mark_column_follows_the_portal_rule(self):
        for name, settings in self.rows.items():
            with self.subTest(row=name):
                marked = settings["portal marks an empty ballot wholly blank"] == "yes"
                self.assertEqual(marked, whole_blank_marked(settings))

    def test_each_row_lists_exactly_the_voters_the_portal_lets_act(self):
        for name, settings in self.rows.items():
            voters = [voter for _, row, voter, *_ in self.cases if row == "${%s}" % name]
            with self.subTest(row=name):
                self.assertEqual(voters, meaning_voters(settings))


class FamilyRows(unittest.TestCase):
    """family.json rows hold the oracle's expectations and name existing cases."""

    def test_core_rows(self):
        core = [row for row in FAMILY["rows"] if row["layer"] == "core"]
        self.assertEqual(len(core), 128)
        for row in core:
            voter = row["id"].rsplit(" ", 1)[1]
            shown, ballot, mayor, council, marks = meaning(row["settings"], voter)
            expected = (f"voting screen: {shown}; ballot: {ballot}; Mayor: {mayor}; "
                        f"Council: {council}; marks: {marks}")  # fmt: skip
            with self.subTest(row=row["id"]):
                self.assertEqual(row["expected"], expected)

    def test_service_rows(self):
        service = [row for row in FAMILY["rows"] if row["layer"] == "service"]
        self.assertEqual(len(service), 20)
        for row in service:
            actions = "; ".join(f"{v}={a}" for v, a in service_actions(row["settings"]).items())
            counts = service_counts(row["settings"])
            groups = (("valid", "explicit blank", "implicit blank", "explicit invalid"),
                      ("A", "B", "Blank vote option", "Invalid vote option"),
                      ("declined", "whole blank ballots"))  # fmt: skip
            totals = "; ".join("    ".join(f"{k}={counts[k]}" for k in g) for g in groups)
            with self.subTest(row=row["id"]):
                self.assertEqual(row["expected"], f"{actions}; {totals}")


class ServiceTables(unittest.TestCase):
    """ballot-service-*.robot: each row's plan and literal counts equal the oracle."""

    def check(self, suite, encryption):
        sections = robot_sections(HERE / suite)
        rows = robot_dictionaries(sections["Variables"])
        cases, current = {}, None
        for line in sections["Test Cases"]:
            parts = cells(line)
            if not parts:
                continue
            if not line.startswith(" "):
                current = parts[0]
                cases[current] = []
            elif parts[0] == "...":
                cases[current] += parts[1:]
            elif re.match(r"Row \d\d$", parts[0]):
                cases[current].append(parts[0])
        # Only the template rows of the family; the over-vote pair has its own check.
        cases = {n: p for n, p in cases.items() if p and re.match(r"Row \d\d$", p[0])}
        self.assertTrue(cases)
        for name, parts in cases.items():
            row, *pairs = parts
            given = dict(pair.split("=", 1) for pair in pairs)
            settings = {**settings_of(rows[row.upper()]), "encryption": encryption}
            with self.subTest(case=name):
                self.assertEqual(rows[row.upper()], {**settings_of(rows[row.upper()]),
                                                     **service_actions(settings)})  # fmt: skip
                self.assertEqual(given, {**service_actions(settings), **service_counts(settings)})

    def test_packed(self):
        self.check("ballot-service-packed.robot", PACKED)

    def test_packed_over_vote_pair(self):
        """Each over-vote case's layout, refusal, casts and counts equal the oracle."""
        sections = robot_sections(HERE / "ballot-service-packed.robot")
        rows = robot_dictionaries(sections["Variables"])
        bodies, current = {}, None
        for line in sections["Test Cases"]:
            if line and not line.startswith(" "):
                current = line.strip() if line.startswith("Over-votes ") else None
                if current:
                    bodies[current] = []
            elif current and cells(line):
                parts = cells(line)
                if parts[0] == "...":
                    bodies[current][-1] += parts[1:]
                else:
                    bodies[current].append(parts)
        # Settings such as [Documentation] and [Tags] are not steps.
        bodies = {n: [p for p in b if not p[0].startswith("[")] for n, b in bodies.items()}
        self.assertEqual(len(bodies), 2)
        layouts = set()
        for name, steps in bodies.items():
            row = rows[name.split(":")[0].upper()]
            with self.subTest(case=name):
                self.assertEqual(settings_of(row)["encryption"] if "encryption" in row else PACKED,
                                 PACKED)  # fmt: skip
                layout, refused, actions, counts = over_vote_outcome(
                    dict(row, encryption=PACKED)
                )
                layouts.add(layout)
                self.assertEqual({v: row[v] for v in actions}, actions)
                text = {step[0].split(" ", 1)[1]: step[1:] for step in steps}
                label = name.split(":")[0]
                self.assertIn(f"{label} publishes the {layout} packed layout", text)
                self.assertEqual(
                    f"the packed encoder refused Bo's votes for A and B in {label}" in text,
                    refused,
                )
                stored = text[f"{label} stored a ballot from each voter who casts"]
                self.assertEqual(dict(p.split("=", 1) for p in stored), actions)
                self.assertIn(
                    f"{label} counts {counts['valid']} valid ({counts['explicit blank']} "
                    f"explicit and {counts['implicit blank']} implicit blank), "
                    f"{counts['explicit invalid']} explicit and {counts['implicit invalid']} "
                    "implicit invalid",
                    text,
                )
                totals = text[f"{label} gives candidate totals"]
                self.assertEqual(dict(p.split("=", 1) for p in totals),
                                 {k: counts[k] for k in ("A", "B", "Blank vote", "Invalid vote")})  # fmt: skip
                self.assertIn(
                    f"{label} records {counts['declined']} declined and "
                    f"{counts['whole blank ballots']} whole blank ballots",
                    text,
                )
        self.assertEqual(layouts, {"expanded-capacity", "legacy"})

    def test_per_contest(self):
        self.check("ballot-service-per-contest.robot", "single-contest")


if __name__ == "__main__":
    unittest.main()
