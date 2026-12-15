# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The ballot meaning family on the isolated stack, one election per setting row.

A suite builds one event whose elections each carry one row's settings, imports it
once, runs one key ceremony and one publication, lets the fixed voters cast in every
election, closes voting and runs one tally. Each test case then checks one row:
the published ballot, the ballot box and the persisted tally.

Every voter's choice is the selection the voting portal holds for that voter
(ballotSelectionsSlice.ts), encrypted with `step-cli load encrypt` and cast with
InsertCastVote, unopened. Who casts and whether Ed's ballot carries the portal's
whole-ballot blank mark are written in the suite's row table; the library refuses a
decline or a whole-ballot blank mark the published ballot does not offer.
"""

import copy
import json
import subprocess
import uuid

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection

VOTERS = ("Ada", "Bo", "Cy", "Di", "Ed")
CANDIDATES = ("A", "B", "Blank vote", "Invalid vote")
NOT_REPORTED = "not reported"
DOES_NOT_CAST = "does not cast"
WHOLLY_BLANK = "wholly blank"
# Bo marks A and B in a contest of at most one choice. The packed layout of an election
# whose contests allow over-votes has a vote slot per candidate and encodes it; the
# legacy layout has max_votes slots and the encoder refuses it (sequent-core
# ballot_style.rs resolve_multi_contest_encoding_mode, ballot_codec/multi_ballot.rs
# encode_contest).
OVER_VOTE = "votes A and B"
OVER_VOTE_REFUSED = "does not cast: the packed encoder refuses votes for A and B"
VOTE_SLOTS = "Plaintext vector contained more elements than the contest's vote slots"


def casting_voters(actions):
    """The voters whose action is a cast, in the fixed order."""
    return [v for v in VOTERS if not actions[v].startswith(DOES_NOT_CAST)]
SETTINGS = {
    "blank votes": ("contest", "blank_vote_policy"),
    "invalid votes": ("contest", "invalid_vote_policy"),
    "whole blank ballots": ("election", "blank_ballots_policy"),
    "decline": ("election", "decline_to_vote_policy"),
}


CONTEST_SETTING = "Mayor contest "


def _value(text):
    try:
        return json.loads(text)
    except (TypeError, ValueError):
        return text


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(f"{description}: expected {expected!r}, got {actual!r}")


@library(scope="SUITE")
class BallotService:
    def __init__(self):
        self.stack = BatteryElection()
        self.rows = {}
        self.encryption = None
        self.cast_rows = {}
        self.cast_ids = {}
        self.results = {}
        self.refusals = {}

    # Building the event

    def _candidate(self, template, contest, name):
        candidate = copy.deepcopy(template)
        candidate.update(id=str(uuid.uuid4()), contest_id=contest["id"], type=None)
        presentation = {
            key: value
            for key, value in candidate["presentation"].items()
            if key not in ("is_explicit_invalid", "is_explicit_blank", "invalid_vote_position")
        }
        # Every option states both marker flags and that it is no write-in, so the
        # ordinary candidates carry an authored `false` the tally treats as ordinary.
        presentation["is_explicit_blank"] = name == "Blank vote"
        presentation["is_explicit_invalid"] = name == "Invalid vote"
        presentation["is_write_in"] = False
        candidate["presentation"] = presentation
        fixtures.set_name(candidate, name)
        return candidate

    @keyword("one ${encryption} event holds an election for every row")
    def build(self, encryption, **rows):
        """`rows` maps a row name to its settings and cast plan (a dictionary)."""
        stack = self.stack
        stack.new_event(len(VOTERS))
        document = stack.document
        document["election_event"].setdefault("presentation", {})[
            "contest_encryption_policy"
        ] = encryption
        (election_template,) = document["elections"]
        (contest_template,) = document["contests"]
        (link_template,) = document["area_contests"]
        candidate_template = document["candidates"][0]
        elections, contests, links, candidates = [], [], [], []
        for number, (name, row) in enumerate(rows.items(), 1):
            election = copy.deepcopy(election_template)
            election.update(
                id=str(uuid.uuid4()), external_id=f"{election_template['external_id']}-{number}"
            )
            fixtures.set_name(election, name)
            election["presentation"]["blank_ballots_policy"] = row["whole blank ballots"]
            election["presentation"]["decline_to_vote_policy"] = row["decline"]
            contest = copy.deepcopy(contest_template)
            contest.update(
                id=str(uuid.uuid4()), election_id=election["id"], min_votes=0, max_votes=1,
                winning_candidates_num=1, counting_algorithm="plurality-at-large",
                external_id=f"mayor-{number}",
            )  # fmt: skip
            fixtures.set_name(contest, "Mayor")
            contest["presentation"].update(
                blank_vote_policy=row["blank votes"], invalid_vote_policy=row["invalid votes"],
                under_vote_policy="allowed", over_vote_policy="allowed",
            )  # fmt: skip
            for key, value in row.items():
                if key.startswith(CONTEST_SETTING):
                    contest["presentation"][key[len(CONTEST_SETTING):]] = _value(value)
            link = copy.deepcopy(link_template)
            link.update(id=str(uuid.uuid4()), contest_id=contest["id"])
            elections.append(election)
            contests.append(contest)
            links.append(link)
            candidates += [self._candidate(candidate_template, contest, n) for n in CANDIDATES]
            if contest["presentation"].get("allow_writeins"):
                slot = self._candidate(candidate_template, contest, "Write-in")
                slot["presentation"]["is_write_in"] = True
                candidates.append(slot)
        document.update(elections=elections, contests=contests, area_contests=links,
                        candidates=candidates)  # fmt: skip
        self.rows = dict(rows)
        self.encryption = encryption
        stack.overlay.append(("event", "presentation.contest_encryption_policy", encryption))
        logger.info(
            f"One {encryption} event with {len(rows)} elections, one Mayor contest each "
            f"(A, B, an explicit blank and an explicit invalid option, 0 to 1 choice)."
        )

    @keyword("the administrator imports it, completes the key ceremony and publishes every ballot")
    def import_and_publish(self):
        stack = self.stack
        stack.import_event()
        stack.key_ceremony()
        stack.publish()
        count = len(self.rows)
        stack.client.wait_until(
            f"{count} published ballot styles",
            lambda: len(stack.published_styles()) == count, timeout=300,
        )  # fmt: skip
        by_name = {settings.english_name(row): row["id"]
                   for row in stack.stored_rows("election", "id presentation")}  # fmt: skip
        self.election_ids = {name: by_name[name] for name in self.rows}
        stack.step(
            "update-event-voting-status", "--election-event-id", stack.event,
            "--voting-status", "OPEN", "--voting-channel", "ONLINE",
        )  # fmt: skip

    # Casting

    def _style(self, number, row):
        files, _ = self.stack.voter_files(number)
        (file,) = [f for f in files if f["election_id"] == self.election_ids[row]]
        style, _ = self.stack.voting_portal.ballot_style(file)
        return style

    def _selection(self, voter, style, whole_blank, action=None):
        (contest,) = style["contests"]
        names = {c["id"]: settings.english_name(c) for c in contest["candidates"]}
        offered = (
            style["election_event_presentation"].get("contest_encryption_policy")
            == "multiple-contests"
        )
        election = style.get("election_presentation") or {}
        if voter == "Di" and not (offered and election.get("decline_to_vote_policy") == "enabled"):
            raise AssertionError("The published ballot offers no decline; Di cannot decline")
        if whole_blank and not (offered and election.get("blank_ballots_policy") == "enabled"):
            raise AssertionError("The published ballot offers no whole-ballot blank mark")
        over_vote = action in (OVER_VOTE, OVER_VOTE_REFUSED)
        chosen = {"A", "B"} if over_vote else {{"Ada": "A", "Cy": "Blank vote"}.get(voter)}
        return [
            {
                "contest_id": contest["id"],
                "is_explicit_invalid": voter == "Bo" and not over_vote,
                "is_decline_to_vote": voter == "Di",
                "is_blank_ballot": whole_blank,
                "invalid_errors": [],
                "invalid_alerts": [],
                "choices": [
                    {"id": cid, "selected": 0 if name in chosen else -1, "write_in_text": None}
                    for cid, name in names.items()
                ],
            }
        ]

    def _run_encrypt(self, style, selection):
        portal = self.stack.voting_portal
        style_path = portal.cli.directory / "style.json"
        choices_path = portal.cli.directory / "choices.json"
        style_path.write_text(json.dumps(style))
        choices_path.write_text(json.dumps(selection))
        return subprocess.run(
            [str(portal.cli.binary), "load", "encrypt", str(style_path), str(choices_path), "1"],
            capture_output=True, text=True, check=False,
            env={**self.stack.voting.ENV, "HOME": str(portal.cli.directory)},
        )  # fmt: skip

    def _encrypt(self, style, selection):
        result = self._run_encrypt(style, selection)
        if result.returncode != 0:
            raise AssertionError(f"step-cli load encrypt failed: {result.stderr[-500:]}")
        (line,) = result.stdout.strip().splitlines()
        return json.loads(line)

    @keyword("the fixed voters cast as each row says")
    def cast_all(self):
        for row, plan in self.rows.items():
            casting = casting_voters(plan)
            whole_blank = WHOLLY_BLANK in plan["Ed"]
            accepted, ids = [], {}
            for voter in VOTERS:
                if plan[voter] != OVER_VOTE_REFUSED:
                    continue
                style = self._style(VOTERS.index(voter) + 1, row)
                result = self._run_encrypt(style, self._selection(voter, style, False, plan[voter]))
                if result.returncode == 0:
                    raise AssertionError(f"{row}: {voter}'s over-vote was encoded")
                self.refusals.setdefault(row, {})[voter] = result.stderr[-500:]
                logger.info(f"{row}: the encoder refused {voter}'s ballot: {result.stderr[-300:]}")
            for voter in casting:
                number = VOTERS.index(voter) + 1
                style = self._style(number, row)
                ballot = self._encrypt(
                    style,
                    self._selection(voter, style, voter == "Ed" and whole_blank, plan[voter]),
                )
                receipt, errors = self.stack.voting_portal.cast(self.stack.tokens[number], ballot)
                if errors or not receipt or receipt["ballot_id"] != ballot["ballotId"]:
                    raise AssertionError(f"{row}: {voter}'s ballot was not accepted: {errors}")
                accepted.append(voter)
                ids[number] = receipt["ballot_id"]
            self.cast_rows[row] = accepted
            self.cast_ids[row] = ids
            logger.info(f"{row}: accepted ballots from {', '.join(accepted) or 'nobody'}.")

    # Tally

    @keyword("the administrator closes voting and completes one tally")
    def tally(self):
        stack = self.stack
        stack.step(
            "update-event-voting-status", "--election-event-id", stack.event,
            "--voting-status", "CLOSED", "--voting-channel", "ONLINE",
        )  # fmt: skip
        stack.wait_for_ballot_box_seals()
        _, output = stack.step(
            "start-tally", "--election-event-id", stack.event, "--tally-type",
            "ELECTORAL_RESULTS",
        )  # fmt: skip
        session = stack.client.StepCli.last_id(output)
        stack.completed("sequent_backend_tally_session", session, "Electoral results tally", 1800)
        (execution,) = stack.admin.query(
            """query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }""",
            {"session": session},
        )["rows"]
        data = stack.admin.query(
            """query ($result: uuid!) {
              elections: sequent_backend_results_election(where: {results_event_id: {_eq: $result}}) {
                election_id blank_ballots
              }
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}}) {
                election_id contest_id elegible_census total_votes total_valid_votes total_blank_votes
                explicit_blank_votes implicit_blank_votes total_invalid_votes explicit_invalid_votes
                implicit_invalid_votes annotations
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}}) {
                election_id candidate_id cast_votes
              }
            }""",
            {"result": execution["results_event_id"]},
        )
        for row, election_id in self.election_ids.items():
            (contest,) = [c for c in data["contests"] if c["election_id"] == election_id]
            (election,) = [e for e in data["elections"] if e["election_id"] == election_id]
            candidates = {
                stack.names[c["candidate_id"]]: c["cast_votes"]
                for c in data["candidates"]
                if c["election_id"] == election_id
            }
            self.results[row] = dict(contest=contest, election=election, candidates=candidates)

    # Checks, one row per case

    def _published(self, row):
        """The row's ballot style; `published_styles` returns them already parsed."""
        styles = [s for s in self.stack.published_styles()
                  if s["election_id"] == self.election_ids[row]]  # fmt: skip
        if len(styles) != 1:
            raise AssertionError(f"{row}: expected one published ballot style, found {len(styles)}")
        return styles[0]

    @keyword("${row} publishes the ballot it was configured with")
    def check_published(self, row):
        style = self._published(row)
        (contest,) = style["contests"]
        actual = {
            "blank votes": contest["presentation"].get("blank_vote_policy"),
            "invalid votes": contest["presentation"].get("invalid_vote_policy"),
            "whole blank ballots": style["election_presentation"].get("blank_ballots_policy"),
            "decline": style["election_presentation"].get("decline_to_vote_policy"),
            "encryption": style["election_event_presentation"].get("contest_encryption_policy"),
        }
        expected = {key: self.rows[row][key] for key in SETTINGS}
        _equal(actual, {**expected, "encryption": self.encryption}, f"{row} published settings")
        logger.info(f"{row} published: " + "; ".join(f"{k} = {v}" for k, v in actual.items()))

    @keyword("${row} publishes the ${mode} packed layout")
    def check_layout(self, row, mode):
        _equal(self._published(row).get("multi_contest_encoding_mode"), mode,
               f"{row} published multi_contest_encoding_mode")  # fmt: skip

    @keyword("the packed encoder refused ${voter}'s votes for A and B in ${row}")
    def check_refused(self, voter, row):
        refusal = self.refusals.get(row, {}).get(voter)
        if not refusal or VOTE_SLOTS not in refusal or "(2 > 1)" not in refusal:
            raise AssertionError(f"{row}: {voter}'s ballot was not refused for its vote slots: {refusal}")

    @keyword(
        'the published ballot of ${row} carries the Mayor contest setting "${path}" as ${value}'
    )
    def check_contest_setting(self, row, path, value):
        expected = _value(value)
        (stored,) = [c for c in self.stack.stored_rows("contest", "id election_id presentation")
                     if c["election_id"] == self.election_ids[row]]  # fmt: skip
        _equal((stored["presentation"] or {}).get(path), expected, f"{row} stored Mayor {path}")
        (contest,) = self._published(row)["contests"]
        _equal(contest["presentation"].get(path), expected, f"{row} published Mayor {path}")
        logger.info(f"{row}: stored and published Mayor {path} = {json.dumps(expected)}")

    @keyword("${row} stored a ballot from each voter who casts")
    def check_cast(self, row, **actions):
        _equal(actions, {v: self.rows[row][v] for v in VOTERS}, f"{row} voter actions")
        expected = casting_voters(actions)
        _equal(self.cast_rows.get(row), expected, f"{row} accepted ballots")
        # The product's stored ballots (BatteryElection.ballot_box_ballots): OVCS keeps
        # cast votes in each event's ballot box (electoral-log), not in
        # sequent_backend_cast_vote, which it dropped (hasura migration 1791308916074);
        # release 10.1 reads the administrator's valid sequent_backend_cast_vote rows.
        stored = self.stack.ballot_box_ballots(self.election_ids[row])
        _equal(len(stored), len(expected), f"{row} ballots in the ballot box")
        numbers = sorted(VOTERS.index(voter) + 1 for voter in expected)
        _equal(sorted(r["voter"] for r in stored), numbers, f"{row} voters with a stored ballot")
        # Only a ballot ID the box itself returned proves which ballot it stored; a
        # "receipt" row carries the ID recorded at cast (ballot_id_source, common/README.md).
        cast = self.cast_ids.get(row, {})
        boxed = {r["voter"]: r["ballot_id"] for r in stored if r["ballot_id_source"] == "box"}
        _equal(boxed, {n: cast.get(n) for n in boxed}, f"{row} ballot IDs the box returned")
        logger.info(f"{row}: {len(stored)} stored ballots, {len(boxed)} identified by the box.")

    @keyword(
        "${row} counts ${valid} valid (${eb} explicit and ${ib} implicit blank) "
        "and ${invalid} explicit invalid"
    )
    def check_counts(self, row, valid, eb, ib, invalid):
        self.check_counts_with_implicit_invalid(row, valid, eb, ib, invalid, 0)

    @keyword(
        "${row} counts ${valid} valid (${eb} explicit and ${ib} implicit blank), "
        "${invalid} explicit and ${implicit} implicit invalid"
    )
    def check_counts_with_implicit_invalid(self, row, valid, eb, ib, invalid, implicit):
        contest = self.results[row]["contest"]
        actual = {k: contest[k] for k in (
            "elegible_census", "total_votes", "total_valid_votes", "total_blank_votes",
            "explicit_blank_votes", "implicit_blank_votes", "total_invalid_votes",
            "explicit_invalid_votes", "implicit_invalid_votes")}  # fmt: skip
        valid, eb, ib = int(valid), int(eb), int(ib)
        invalid, implicit = int(invalid), int(implicit)
        expected = dict(
            elegible_census=len(VOTERS), total_votes=valid + invalid + implicit,
            total_valid_votes=valid, total_blank_votes=eb + ib, explicit_blank_votes=eb,
            implicit_blank_votes=ib, total_invalid_votes=invalid + implicit,
            explicit_invalid_votes=invalid, implicit_invalid_votes=implicit,
        )  # fmt: skip
        _equal(actual, expected, f"{row} persisted totals")

    @keyword("${row} gives candidate totals")
    def check_candidates(self, row, **expected):
        expected = {name: int(votes) for name, votes in expected.items()}
        _equal(self.results[row]["candidates"], expected, f"{row} persisted candidate totals")

    @keyword("${row} records ${declined} declined and ${blank_ballots} whole blank ballots")
    def check_ballot_marks(self, row, declined, blank_ballots):
        annotations = self.results[row]["contest"]["annotations"] or {}
        if isinstance(annotations, str):
            annotations = json.loads(annotations)
        metrics = annotations.get("extended_metrics") or {}
        _equal(metrics.get("total_declined_to_vote"), int(declined), f"{row} declined ballots")
        stored = self.results[row]["election"]["blank_ballots"]
        expected = None if blank_ballots == NOT_REPORTED else int(blank_ballots)
        _equal(stored, expected, f"{row} whole blank ballots of the election result")

    @keyword("archive the event and remove the local fixture")
    def teardown(self):
        self.stack.archive_and_cleanup()
