# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Robot keywords for a council election in the isolated backend stack."""

import json
import shutil
import uuid

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.journeys import fixtures


@library(scope="TEST")
class PluralityElection:
    @keyword("a two-seat plurality-at-large election with ${size} eligible voters")
    def create_election(self, size: int):
        # Runtime clients read their service endpoints on import. Robot can
        # discover and dry-run this suite without a running Compose project.
        from scripts.e2e.journeys import bootstrap, client, voting

        if size < 5:
            raise ValueError(
                "The five different voters need at least five census entries"
            )
        self.client = client
        self.bootstrap = bootstrap
        self.admin = client.Hasura.admin()
        self.cli = client.StepCli()
        tag = uuid.uuid4().hex[:12]
        document = fixtures.election_event(
            client.ENV["VOTING_PORTAL_URL"], tag, area_specs=(fixtures.AREA["A"],)
        )
        (election,) = document["elections"]
        election["voting_channels"].update(online=True, kiosk=False, telephone=False)
        (contest,) = document["contests"]
        contest.update(
            counting_algorithm="plurality-at-large",
            max_votes=2,
            winning_candidates_num=2,
        )
        path = self.cli.directory / "event.json"
        path.write_text(json.dumps(document))
        self.event = client.StepCli.last_id(
            self._step("import-election", "--file-path", str(path), "--is-local")
        )
        self.portal = voting.Portal(self.event, self.cli)

        entities = self.admin.query(
            """query ($event: uuid!) {
              elections: sequent_backend_election(where: {election_event_id: {_eq: $event}}) { id }
              contests: sequent_backend_contest(where: {election_event_id: {_eq: $event}}) {
                id counting_algorithm min_votes max_votes winning_candidates_num
              }
              candidates: sequent_backend_candidate(where: {election_event_id: {_eq: $event}}) { id presentation }
            }""",
            {"event": self.event},
        )
        (self.election,) = [row["id"] for row in entities["elections"]]
        (actual,) = entities["contests"]
        self.contest = actual.pop("id")
        expected = dict(
            counting_algorithm="plurality-at-large",
            min_votes=1,
            max_votes=2,
            winning_candidates_num=2,
        )
        self._equal(actual, expected, "Imported contest rules")
        self.names = {
            row["id"]: fixtures.display_name(row) for row in entities["candidates"]
        }
        self._equal(
            sorted(self.names.values()), ["Alice", "Bob", "Carol"], "Candidate roster"
        )

        voters = fixtures.census(tag, {"A": size})
        path = self.cli.directory / "census.csv"
        fixtures.write_census(path, voters, {"A": election["external_id"]})
        self._step(
            "import-voters",
            "--election-event-id",
            self.event,
            "--file-path",
            str(path),
            "--is-local",
        )
        realm = client.event_realm(self.event)
        census_count = client.Keycloak().admin(
            "GET", f"{realm}/users/count?search=e2e-{tag}-a"
        )
        self._equal(census_count, size, "Imported synthetic voters")
        self.voters = voters[:5]
        logger.info(
            f"Imported one election, one contest, two seats and {census_count} synthetic voters."
        )

    def _step(self, *args):
        self.bootstrap.configure_step_cli(self.cli)
        return self.cli.step(*args)

    @staticmethod
    def _equal(actual, expected, description):
        if actual != expected:
            raise AssertionError(
                f"{description}: expected {expected!r}, got {actual!r}"
            )

    def _completed(self, table, identifier, description, timeout):
        query = f"query ($id: uuid!) {{ rows: {table}(where: {{id: {{_eq: $id}}}}) {{ execution_status }} }}"

        def finished():
            (row,) = self.admin.query(query, {"id": identifier})["rows"]
            status = row["execution_status"]
            if status in ("FAILED", "CANCELLED"):
                raise AssertionError(f"{description} ended in {status}")
            return status == "SUCCESS"

        self.client.wait_until(description, finished, timeout=timeout, interval=3)

    @keyword("two trustees complete the automatic key ceremony")
    def generate_keys(self):
        ceremony = self.client.StepCli.last_id(
            self._step(
                "start-key-ceremony",
                "--election-event-id",
                self.event,
                "--threshold",
                "2",
                "--automatic",
            )
        )
        self._completed(
            "sequent_backend_keys_ceremony", ceremony, "Automatic key ceremony", 600
        )
        (row,) = self.admin.query(
            """query ($id: uuid!) {
              keys: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { threshold trustee_ids settings status }
            }""",
            {"id": ceremony},
        )["keys"]
        self._equal(
            (row["threshold"], len(set(row["trustee_ids"])), row["settings"]["policy"]),
            (2, 2, "automated-ceremonies"),
            "Trustee quorum and policy",
        )
        if not row["status"].get("public_key"):
            raise AssertionError("The completed ceremony supplied no public key")

    def _set_voting(self, status):
        self._step(
            "update-event-voting-status",
            "--election-event-id",
            self.event,
            "--voting-status",
            status,
            "--voting-channel",
            "ONLINE",
        )

    @keyword("the administrator publishes the ballot and opens online voting")
    def open_voting(self):
        self._step("publish", "--election-event-id", self.event)
        self._set_voting("OPEN")

    @keyword("five different voters cast these ballots")
    def cast_ballots(self, *ballots):
        self._equal(len(ballots), len(self.voters), "Number of ballots specified")
        receipts = set()
        for voter, choices in zip(self.voters, ballots):
            token = self.portal.login(voter.username)
            (file,) = self.portal.status(token)["get_ballot_files_urls"]["files"]
            style, _ = self.portal.ballot_style(file)
            ballot = self.portal.encrypt(style, {self.contest: choices.split(",")})
            receipt, errors = self.portal.cast(token, ballot)
            if errors or not receipt:
                raise AssertionError(
                    f"Ballot {len(receipts) + 1} was refused: {errors}"
                )
            self._equal(receipt["election_id"], self.election, "Receipt election")
            self._equal(receipt["ballot_id"], ballot["ballotId"], "Receipt ballot")
            receipts.add(receipt["ballot_id"])
        self._equal(len(receipts), len(ballots), "Distinct accepted receipts")
        logger.info(
            f"{len(receipts)} different voters received distinct ballot receipts."
        )

    @keyword("the administrator closes voting and completes the tally")
    def tally(self):
        self._set_voting("CLOSED")
        session = self.client.StepCli.last_id(
            self._step(
                "start-tally",
                "--election-event-id",
                self.event,
                "--tally-type",
                "ELECTORAL_RESULTS",
            )
        )
        self._completed(
            "sequent_backend_tally_session", session, "Electoral results tally", 900
        )
        (execution,) = self.admin.query(
            """query ($session: uuid!) {
              executions: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }""",
            {"session": session},
        )["executions"]
        self.results = self.admin.query(
            """query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                total_votes total_valid_votes total_blank_votes total_invalid_votes
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
            }""",
            {"result": execution["results_event_id"], "contest": self.contest},
        )

    @keyword(
        "there should be ${valid} valid ballots, ${blank} blank ballots and ${invalid} invalid ballots"
    )
    def check_turnout(self, valid: int, blank: int, invalid: int):
        (totals,) = self.results["contests"]
        self._equal(
            totals,
            dict(
                total_votes=valid + blank + invalid,
                total_valid_votes=valid,
                total_blank_votes=blank,
                total_invalid_votes=invalid,
            ),
            "Persisted ballot totals",
        )
        logger.info(f"Actual contest totals: {totals}")

    @keyword("the candidate totals should be")
    def check_candidates(self, **expected: int):
        rows = self.results["candidates"]
        self._equal(len(rows), len(expected), "Candidate result rows")
        totals = {self.names[row["candidate_id"]]: row["cast_votes"] for row in rows}
        self._equal(totals, expected, "Persisted candidate totals")
        logger.info(f"Actual candidate totals: {totals}")

    @keyword("the elected candidates in order should be")
    def check_winners(self, *expected):
        winners = sorted(
            (row["winning_position"], self.names[row["candidate_id"]])
            for row in self.results["candidates"]
            if row["winning_position"] is not None
        )
        self._equal(
            winners, list(enumerate(expected, start=1)), "Persisted winner positions"
        )
        logger.info(f"Actual winner positions: {winners}")

    @keyword("remove the local voter fixture and CLI session")
    def cleanup(self):
        if hasattr(self, "cli"):
            shutil.rmtree(self.cli.directory)
