# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Election and contest steps on the release stack beyond the shared keywords.

Works on the case's BatteryElection instance: the same fixture document,
imported event, step-cli session and outcome that the shared keywords use.
"""

import atexit
import json
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection, Outcome

STACK_EVENTS = Path(__file__).with_name("stack-events.json")
SHARED = ("event", "elections", "contest", "names", "document", "tag", "electorate", "voters", "overlay")
_IMPORTED = {}
_FAILED = {}



def _cleanup_imported():
    for election in _IMPORTED.values():
        election.cleanup()


atexit.register(_cleanup_imported)


def _resolve(document, text):
    """`{Alice}` stands for Alice's candidate id and `{contest}` for the contest id."""
    text = text.replace("{contest}", document["contests"][0]["id"])
    for candidate in document["candidates"]:
        text = text.replace("{" + settings.english_name(candidate) + "}", candidate["id"])
    return text


def _author_slates(document, text):
    (election,) = document["elections"]
    annotations = election.get("annotations") or {}
    annotations[SLATES] = _resolve(document, text)
    election["annotations"] = annotations


TABLES = {"election": "sequent_backend_election", "contest": "sequent_backend_contest"}
SLATES = "sequent.slates"


@library(scope="TEST")
class ElectionStack:
    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    def _record(self, action, status, output):
        refused = status != 0 or "Error!" in output
        outcome = Outcome(action, not refused, "refused" if refused else "", output)
        self.election.last_outcome = outcome
        logger.info(outcome.describe())

    def _ids(self):
        return {name: identifier for identifier, name in self.election.names.items()}

    @keyword('the failed import task should name the step "${step}"')
    def failed_step(self, step):
        """windmill logs `Error processing election event document: {error:#}`
        (tasks/import_election_event.rs:71-73); the chain ends with the step that
        failed, re-wrapped at services/import/import_election_event.rs:2087."""
        outcome = self.election.last_outcome
        if outcome is None or outcome.code != "import-refused":
            raise AssertionError("No import was refused in this case")
        ending = f"Error processing election event file: {step}"
        if not any(line.rstrip().endswith(ending) for line in outcome.message.splitlines()):
            raise AssertionError(f"No failed import task ends with {ending!r}: {outcome.message[:800]}")

    @keyword("no election from this case's import file should be stored")
    def nothing_stored(self):
        """A refused import keeps nothing: no stored election has this case's external id."""
        election = self.election
        external_ids = [item["external_id"] for item in election.document["elections"]]
        rows = election.admin.query(
            """query ($external: [String!]!) {
              rows: sequent_backend_election(where: {external_id: {_in: $external}}) { election_event_id }
            }""",
            {"external": external_ids},
        )["rows"]
        if rows:
            raise AssertionError(f"Elections with external ids {external_ids} were stored: {rows}")

    @keyword("the election slate configuration is")
    def author_slates(self, text):
        """`{Alice}` stands for Alice's candidate id and `{contest}` for the contest id."""
        _author_slates(self.election.document, text)

    @keyword("the configured election event ${name} is imported")
    def configured(self, name):
        """One import per named configuration of stack-events.json, shared by the run.

        A failed import is remembered, so the cases that need it fail at once.
        The case then reads that event like one it imported itself.
        """
        if name in _FAILED:
            raise AssertionError(f"The configured event {name} could not be imported: {_FAILED[name]}")
        if name not in _IMPORTED:
            configured = json.loads(STACK_EVENTS.read_text())[name]
            shared = BatteryElection()
            shared.new_event(1)
            for owner in ("election", "contest"):
                for path, value in configured.get(owner, {}).items():
                    shared.set_fixture_setting(owner, path, json.dumps(value))
            if "slates" in configured:
                _author_slates(shared.document, configured["slates"])
            try:
                shared.import_event()
            except Exception as error:
                _FAILED[name] = f"{type(error).__name__}: {str(error)[:300]}"
                shared.cleanup()
                raise
            _IMPORTED[name] = shared
            logger.info(f"The configured event {name} was imported as {shared.event}.")
        election = self.election
        election._runtime()
        for attribute in SHARED:
            setattr(election, attribute, getattr(_IMPORTED[name], attribute))
        election.voting_portal = election.voting.Portal(election.event, election.cli)
        logger.info(f"Reading the configured event {name}: {election.event}.")

    @keyword("the administrator tries to start the tally")
    def try_tally(self):
        status, output = self.election.step(
            "start-tally", "--election-event-id", self.election.event,
            "--tally-type", "ELECTORAL_RESULTS", check=False,
        )  # fmt: skip
        self._record("Starting the tally", status, output)

    @keyword("the administrator tries to publish the ballot again")
    def try_publish(self):
        status, output = self.election.step(
            "publish", "--election-event-id", self.election.event, check=False
        )
        self._record("Publishing the ballot again", status, output)

    def _update(self, kind, column, value):
        identifier = {"election": self.election.election, "contest": self.election.contest}[kind]
        table = TABLES[kind]
        self.election.admin.query(
            f"""mutation ($id: uuid!, $set: {table}_set_input!) {{
              update_{table}(where: {{id: {{_eq: $id}}}}, _set: $set) {{ affected_rows }}
            }}""",
            {"id": identifier, "set": {column: value}},
        )

    @keyword("the administrator stores ${value} as the contest's ${column}")
    def store_contest_column(self, value, column):
        self._update("contest", column, settings.literal(value))

    @keyword("the administrator stores a slate ${slate} with only ${name}")
    def store_slate_members(self, slate, name):
        annotations = self.election.stored("election", "annotations")
        config = json.loads(annotations[SLATES])
        (entry,) = [s for s in config["slates"] if s["id"] == slate]
        entry["members"] = {self.election.contest: [self._ids()[name]]}
        annotations[SLATES] = json.dumps(config)
        self._update("election", "annotations", annotations)

    @keyword("the stored slate configuration should list slates ${ids}")
    def stored_slates(self, ids):
        annotations = self.election.stored("election", "annotations")
        config = json.loads(annotations[SLATES])
        actual = [slate["id"] for slate in config["slates"]]
        expected = [part.strip() for part in ids.replace(" and ", ",").split(",")]
        if actual != expected:
            raise AssertionError(f"Stored slates: expected {expected}, got {actual}")
