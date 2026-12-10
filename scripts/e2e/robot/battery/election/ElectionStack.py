# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Election and contest steps on the release stack beyond the shared keywords.

Works on the case's BatteryElection instance: the same fixture document,
imported event, step-cli session and outcome that the shared keywords use.
"""

import json

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import Outcome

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

    def _resolve(self, text):
        text = text.replace("{contest}", self.election.document["contests"][0]["id"])
        for candidate in self.election.document["candidates"]:
            text = text.replace(
                "{" + settings.english_name(candidate) + "}", candidate["id"]
            )
        return text

    @keyword("the election slate configuration is")
    def author_slates(self, text):
        """`{Alice}` stands for Alice's candidate id and `{contest}` for the contest id."""
        (election,) = self.election.document["elections"]
        annotations = election.get("annotations") or {}
        annotations[SLATES] = self._resolve(text)
        election["annotations"] = annotations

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
