# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Shared Robot keywords for configuration cases on the isolated product stack.

Each case authors one synthetic election event, imports it through step-cli,
reads the stored and published configuration back from the product and drives
voters and the administrator through the same interfaces the voting portal and
step-cli use. Tokens, passwords and ballot plaintexts are never logged.

The same file serves both product lines (common/product.py). Where they differ, the
library branches on product(): how the stored ballots and their channels are read (OVCS:
each voter's own ballot-box view and the election statistics; release 10.1: the
administrator's sequent_backend_cast_vote rows), the ballot box seals the tally waits for
(OVCS only) and the second area early voting needs (OVCS only).
"""

import base64
import copy
import datetime
import hashlib
import json
import re
import textwrap
import uuid
from dataclasses import dataclass
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.journeys import diagnostics, fixtures
from scripts.e2e.robot.battery.common import evidence, settings
from scripts.e2e.robot.battery.common.product import is_ovcs

def file_sha256(path):
    """The lower-case hex SHA-256 step-cli import-voters --sha256 declares for a file."""
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


KINDS = {
    "event": ("election_event", "sequent_backend_election_event"),
    "election": ("elections", "sequent_backend_election"),
    "contest": ("contests", "sequent_backend_contest"),
    "area": ("areas", "sequent_backend_area"),
    "candidate": ("candidates", "sequent_backend_candidate"),
}
COLUMN = re.compile(r"^[a-z_][a-z0-9_]*$")
STATUSES = ("NOT_STARTED", "OPEN", "PAUSED", "CLOSED")
CHANNEL_NAMES = {"ONLINE": "online", "EARLY_VOTING": "early"}
# Refusal phrase: (GraphQL error code, text the message holds, text it must not hold).
# harvest answers a disabled channel with the bare code as its message.
REFUSALS = {
    "refused": ("", "", ""),
    "refused for the revote limit": ("InsertFailedExceedsAllowedRevotes", "", ""),
    "refused, online channel disabled": ("CheckStatusFailed", "CheckStatusFailed", "Voting Status"),
    "refused, voting not started": ("CheckStatusFailed", "is NOT_STARTED", ""),
    "refused, voting closed": ("CheckStatusFailed", "is CLOSED", ""),
}
# OVCS: the voter's own view of the event's ballot box (harvest get-voter-cast-votes,
# windmill/src/services/ballot_box_reads.rs). OVCS dropped sequent_backend_cast_vote
# (hasura migration 1791308916074) and offers administrators no list of stored ballots.
VOTER_BALLOTS = """query ($event: String!) {
  get_voter_cast_votes(election_event_id: $event) { id election_id area_id ballot_id status }
}"""
# OVCS: the administrator dashboard's statistics (harvest routes/election_stats.rs:43-100): the
# number of voters per voting channel of each voter's latest accepted ballot, counted in
# the ballot box's own column (electoral-log adapters/ballot_box_reads.rs:345-369).
ELECTION_STATS = """query ($object: ElectionStatsInput!) {
  getElectionStats(object: $object) { voters_by_channel { channel count } }
}"""
# OVCS only: `do-not-seal` alone leaves the boxes unsealed; a missing policy seals at close
# (windmill/src/services/ballot_box_seal/mod.rs:102-110).
DO_NOT_SEAL = "do-not-seal"


@dataclass
class Outcome:
    """What the product answered to one voter or administrator request."""

    action: str
    accepted: bool
    code: str = ""
    message: str = ""

    def describe(self):
        if self.accepted:
            return f"{self.action} was accepted"
        return f"{self.action} was refused with {self.code or 'an error'}: {self.message[:300]}"


def _target(text):
    kind, _, name = text.strip().partition(" ")
    if kind not in KINDS:
        raise ValueError(
            f"Unknown setting owner {text!r}; use one of {', '.join(KINDS)}, "
            "optionally followed by an English name"
        )
    return kind, name.strip() or None


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(
            f"{description}: expected {settings.show(expected)}, got {settings.show(actual)}"
        )


@library(scope="TEST")
class BatteryElection:
    """One synthetic election event per case. See README.md beside this file."""

    ROBOT_LISTENER_API_VERSION = 3

    def __init__(self):
        # A library listener: the CLI session goes at the end of every case, even one whose suite
        # has no teardown for it.
        self.ROBOT_LIBRARY_LISTENER = self
        self.document = None
        self.overlay = []
        self.event = None
        self.tokens = {}
        self.last_outcome = None
        self.results = None
        self.cli = None
        self.elections = []
        self.voters = []
        self.receipts = {}

    @property
    def election(self):
        """The id of the event's only election; keywords about "the election" need exactly one."""
        if len(self.elections) != 1:
            raise AssertionError(
                f"The event has {len(self.elections)} elections; this keyword needs exactly one"
            )
        return self.elections[0]["id"]

    # Fixture authoring

    @keyword("a synthetic election event with ${count:\\d+} eligible voters")
    def new_event(self, count):
        """Start from the release's exported event: one election, one contest, one area.

        The contest elects one of Alice, Bob and Carol by plurality. Online voting is
        the only enabled channel and there is no grace period. Every other setting
        keeps the exported fixture's value and is read back after import.
        """
        self.tag = uuid.uuid4().hex[:12]
        self.receipts = {}
        self.document = fixtures.council_event("http://127.0.0.1:3000", self.tag)
        self.electorate = int(count)
        channels = dict(online=True, kiosk=False, telephone=False, early_voting=False)
        for entity in (self.document["election_event"], *self.document["elections"]):
            entity["voting_channels"] = dict(channels)
        self.overlay = [
            ("event", "voting_channels", channels),
            ("election", "voting_channels", channels),
            ("election", "presentation.grace_period_policy", "no-grace-period"),
            ("election", "presentation.grace_period_secs", 0),
        ]

    @keyword("a second area offers early voting to its own voters")
    def add_early_voting_area(self):
        """Keep the census in Council district. OVCS requires an eligible area for an open channel.

        Release 10.1 opens the channel without one, so the event keeps its one area there.
        """
        if not is_ovcs():
            logger.info("Release 10.1 opens early voting without an eligible area: the event keeps one area.")
            return
        area = copy.deepcopy(self.fixture_item("area"))
        area.update(id=str(uuid.uuid4()), name="Early district", external_id="early-district")
        settings.write(area, "presentation.allow_early_voting", "allow_early_voting")
        self.document["areas"].append(area)
        (link,) = self.document["area_contests"]
        self.document["area_contests"].append(dict(link, id=str(uuid.uuid4()), area_id=area["id"]))

    def fixture_item(self, owner):
        kind, name = _target(owner)
        key = KINDS[kind][0]
        items = self.document[key]
        if isinstance(items, dict):
            return items
        if name is None:
            if len(items) != 1:
                raise AssertionError(f"The fixture has {len(items)} {key}; name one")
            return items[0]
        (item,) = [item for item in items if settings.english_name(item) == name]
        return item

    @keyword('the ${owner} setting "${path}" is ${value}')
    def set_fixture_setting(self, owner, path, value):
        value = settings.literal(value)
        settings.write(self.fixture_item(owner), path, value)
        self.overlay.append((owner, path, value))

    @keyword('the fixture leaves out the ${owner} setting "${path}"')
    def remove_fixture_setting(self, owner, path):
        settings.write(self.fixture_item(owner), path, settings.MISSING)
        self.overlay.append((owner, path, settings.MISSING))

    @keyword("apply fixture settings")
    def apply_fixture_settings(self, **assignments):
        """Each name is `owner.path`, for example `election.num_allowed_revotes=2`."""
        for name, value in assignments.items():
            owner, _, path = name.partition(".")
            self.set_fixture_setting(owner.replace(":", " "), path, value)

    def overlay_text(self):
        return "\n".join(
            f"{owner}: {path} = {settings.show(value)}"
            for owner, path, value in self.overlay
        )

    # Import

    def _runtime(self):
        # Runtime clients read their service endpoints on import, so Robot can
        # dry-run the suites without a stack.
        from scripts.e2e.journeys import bootstrap, client, voting

        self.client, self.bootstrap, self.voting = client, bootstrap, voting
        self.admin = client.Hasura.admin()
        if self.cli is None:
            self.cli = client.StepCli()

    def step(self, *args, check=True):
        self.bootstrap.configure_step_cli(self.cli)
        status, output = self.cli.run("step", *args, check=check)
        return status, output

    def _import(self):
        self._runtime()
        logger.info("Authored settings applied to the fixture:\n" + self.overlay_text())
        realm = self.document["keycloak_event_realm"]
        (portal,) = [c for c in realm["clients"] if c["clientId"] == "voting-portal"]
        origin = self.client.ENV["VOTING_PORTAL_URL"].rstrip("/")
        portal.update(
            rootUrl=origin, baseUrl=origin, redirectUris=[f"{origin}/*"], webOrigins=[origin]
        )
        path = self.cli.directory / "event.json"
        path.write_text(json.dumps(self.document))
        return self.step("import-election", "--file-path", str(path), "--is-local", check=False)

    @keyword("the administrator imports the election event")
    def import_event(self):
        status, output = self._import()
        if status != 0 or re.search(r"^Error!", output, re.MULTILINE):
            raise AssertionError(f"The import was refused:\n{diagnostics.summary(output)}")
        self.event = self.client.StepCli.last_id(output)
        self.voting_portal = self.voting.Portal(self.event, self.cli)
        self.elections = self.stored_rows("election", "id external_id")
        contests = self.stored_rows("contest", "id")
        self.contest = contests[0]["id"] if len(contests) == 1 else None
        candidates = self.stored_rows("candidate", "id presentation")
        self.names = {row["id"]: settings.english_name(row) for row in candidates}
        census = self.cli.directory / "census.csv"
        # Every voter may vote in every election; release splits the ids on "|"
        # (MULTIVALUE_USER_ATTRIBUTE_SEPARATOR, sequent-core/src/services/keycloak/user.rs:24).
        authorized = "|".join(sorted(str(row["external_id"]) for row in self.elections))
        self.voters = fixtures.write_census(census, self.tag, self.electorate, authorized)
        presentation = self.document["election_event"].get("presentation") or {}
        digest = ()
        if presentation.get("file_integrity_policy") == "REQUIRED_SHA256":
            digest = ("--sha256", file_sha256(census))
        self.step(
            "import-voters", "--election-event-id", self.event, "--file-path",
            str(census), "--is-local", *digest,
        )  # fmt: skip
        logger.info(
            f"Imported the event with {len(contests)} contest(s), "
            f"{len(self.names)} candidates and {self.electorate} synthetic voters."
        )

    def _tasks(self, where, limit):
        return self.admin.query(
            """query ($where: sequent_backend_tasks_execution_bool_exp!, $limit: Int!) {
              rows: sequent_backend_tasks_execution(
                where: $where, order_by: {created_at: desc}, limit: $limit
              ) { created_at execution_status logs }
            }""",
            {"where": where, "limit": limit},
        )["rows"]

    @keyword("importing the election event should be refused")
    def import_refused(self):
        """step-cli says only that the import task failed; the task's own log holds the reason.

        The import task appends "Error: ..." to its tasks_execution logs when it fails
        (windmill/src/tasks/import_election_event.rs:71-73, services/tasks_execution.rs:464-480).
        Refusals harvest gives before queuing the task are in step-cli's answer.
        """
        self._runtime()
        tenant = {"tenant_id": {"_eq": self.client.TENANT_ID}}
        before = self._tasks(tenant, 1)
        status, output = self._import()
        if status == 0 and not re.search(r"^Error!", output, re.MULTILINE):
            raise AssertionError("The import was accepted")
        lines = diagnostics.error_head(diagnostics.redact(output))
        where = dict(tenant, execution_status={"_eq": "FAILED"})
        if before:
            where["created_at"] = {"_gt": before[0]["created_at"]}
        failed = self._tasks(where, 5)
        reasons = [
            diagnostics.redact(entry.get("log_text", "") if isinstance(entry, dict) else str(entry))
            for row in failed
            for entry in row["logs"] or []
            if "Error" in str(entry)
        ]
        self.last_outcome = Outcome("Import", False, "import-refused", "\n".join(lines + reasons))
        logger.info(f"The import was refused. Found {len(failed)} failed task(s) since it began.")

    @keyword('the import refusal should report "${reason}"')
    def import_refusal_reports(self, reason):
        """The reason from step-cli's answer or the failed import task's log."""
        if self.last_outcome is None or self.last_outcome.code != "import-refused":
            raise AssertionError("No import was refused in this case")
        # harvest logs some schema errors Debug-formatted, with escaped quotes
        # (harvest/src/routes/insert_election_event.rs:278-307).
        message = self.last_outcome.message
        if reason not in message and reason not in message.replace('\\"', '"'):
            raise AssertionError(
                f"The refusal does not report {reason!r}: {textwrap.shorten(message, width=500)}"
            )

        # Only log the checked reason. Cutting the raw response at a character
        # limit can turn a public field name into a credential-shaped fragment.
        logger.info(f"Matched the import refusal: {reason}")

    @keyword('the failed import task should give the cause "${reason}"')
    def failed_import_task_cause(self, reason):
        """The cause of a refused import's failed task: serde's or the step's own reason.

        OVCS keeps the cause in the task log (windmill tasks/import_election_event.rs:253,
        services/import/import_election_event.rs:2994), so the refusal must report it, as
        `the import refusal should report` checks. Release 10.1 re-wraps the failed step with
        Display (services/import/import_election_event.rs:2087), which drops the cause: there
        is none to read, so only the refusal itself is checked.
        """
        if is_ovcs():
            self.import_refusal_reports(reason)
            return
        if self.last_outcome is None or self.last_outcome.code != "import-refused":
            raise AssertionError("No import was refused in this case")
        logger.info(f"Release 10.1 drops the cause of a failed import step; not checking {reason!r}.")

    # Read-back from the product

    def stored_rows(self, kind, fields):
        table = KINDS[kind][1]
        where = "id" if kind == "event" else "election_event_id"
        query = (
            f"query ($event: uuid!) {{ rows: {table}"
            f"(where: {{{where}: {{_eq: $event}}}}) {{ {fields} }} }}"
        )
        return self.admin.query(query, {"event": self.event})["rows"]

    def stored_item(self, owner, column):
        kind, name = _target(owner)
        if not COLUMN.match(column):
            raise ValueError(f"Unreadable column {column!r}")
        extra = {"candidate": "presentation", "election": "presentation",
                 "contest": "presentation", "area": "name"}.get(kind)  # fmt: skip
        fields = " ".join(sorted({column, "id", *([extra] if extra else [])}))
        rows = self.stored_rows(kind, fields)
        if name is not None:
            rows = [row for row in rows if settings.english_name(row) == name]
        if len(rows) != 1:
            raise AssertionError(f"Expected one stored {owner}, found {len(rows)}")
        return rows[0]

    def stored(self, owner, path):
        column = path.split(".", 1)[0].split("[", 1)[0]
        return settings.read(self.stored_item(owner, column), path)

    @keyword('the stored ${owner} setting "${path}" should be ${value}')
    def check_stored(self, owner, path, value):
        actual = self.stored(owner, path)
        _equal(actual, settings.literal(value), f"Stored {owner} {path}")
        logger.info(f"The product stored {owner} {path} = {settings.show(actual)}.")

    @keyword('the stored ${owner} has no "${path}" setting')
    def check_stored_absent(self, owner, path):
        actual = self.stored(owner, path)
        if actual not in (settings.MISSING, None):
            raise AssertionError(f"Stored {owner} {path} is {settings.show(actual)}")

    @keyword("the stored ${owner} settings should be")
    def check_stored_many(self, owner, **expected):
        for path, value in expected.items():
            self.check_stored(owner, path, value)

    @keyword("the effective configuration is recorded in the log")
    def record_configuration(self):
        """Log every stored setting, including the fixture's unauthored defaults."""
        fields = {
            "event": "presentation voting_channels is_archived is_audit status annotations",
            "election": "presentation voting_channels num_allowed_revotes status "
            "is_consolidated_ballot_encoding spoil_ballot_option is_kiosk external_id",
            "contest": "min_votes max_votes winning_candidates_num counting_algorithm "
            "voting_type is_encrypted is_acclaimed tally_configuration presentation",
            "area": "name type parent_id presentation annotations",
        }
        for kind, columns in fields.items():
            for row in self.stored_rows(kind, columns):
                logger.info(
                    f"Effective stored {kind}:\n{json.dumps(row, indent=2, sort_keys=True)}"
                )

    def published_styles(self):
        publications = self.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event},
                is_generated: {_eq: true}, published_at: {_is_null: false}, deleted_at: {_is_null: true}}) { id }
            }""",
            {"event": self.event},
        )["rows"]
        rows = self.admin.query(
            """query ($event: uuid!, $publications: [uuid!]!) {
              rows: sequent_backend_ballot_style(where: {election_event_id: {_eq: $event},
                ballot_publication_id: {_in: $publications}, deleted_at: {_is_null: true}}) {
                election_id area_id ballot_eml
              }
            }""",
            {"event": self.event, "publications": [row["id"] for row in publications]},
        )["rows"]
        return [json.loads(row["ballot_eml"]) for row in rows]

    def published_style(self):
        styles = [s for s in self.published_styles() if s["election_id"] == self.election]
        if len(styles) != 1:
            raise AssertionError(f"Expected one published ballot style, found {len(styles)}")
        return styles[0]

    @keyword('the published ballot style setting "${path}" should be ${value}')
    def check_published(self, path, value):
        actual = settings.read(self.published_style(), path)
        _equal(actual, settings.literal(value), f"Published ballot style {path}")
        logger.info(f"The published ballot style carries {path} = {settings.show(actual)}.")

    @keyword("the published ballot style settings should be")
    def check_published_many(self, **expected):
        for path, value in expected.items():
            self.check_published(path, value)

    # Election lifecycle

    def completed(self, table, identifier, description, timeout):
        query = f"query ($id: uuid!) {{ rows: {table}(where: {{id: {{_eq: $id}}}}) {{ execution_status }} }}"
        last = None

        def finished():
            nonlocal last
            (row,) = self.admin.query(query, {"id": identifier})["rows"]
            if row["execution_status"] != last:
                last = row["execution_status"]
                logger.info(f"{description} reached {last}.")
            if last in ("FAILED", "CANCELLED"):
                raise AssertionError(f"{description} ended in {last}")
            return last == "SUCCESS"

        try:
            self.client.wait_until(description, finished, timeout=timeout, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed status was {last!r}.") from error

    @keyword("the trustees complete the automatic key ceremony")
    def key_ceremony(self):
        _, output = self.step(
            "start-key-ceremony", "--election-event-id", self.event, "--threshold", "2",
            "--automatic",
        )  # fmt: skip
        ceremony = self.client.StepCli.last_id(output)
        self.completed("sequent_backend_keys_ceremony", ceremony, "Automatic key ceremony", 600)

    @keyword("the administrator publishes the ballot")
    def publish(self):
        self.step("publish", "--election-event-id", self.event)
        self.client.wait_until("the published ballot style", self.published_styles, timeout=300)

    def election_statuses(self):
        (row,) = self.stored_rows("election", "status")
        return row["status"] or {}

    @keyword("the administrator sets online voting to ${status}")
    def set_event_voting(self, status):
        status = status.upper()
        if status not in STATUSES:
            raise ValueError(f"Unknown voting status {status}")
        self.step(
            "update-event-voting-status", "--election-event-id", self.event,
            "--voting-status", status, "--voting-channel", "ONLINE",
        )  # fmt: skip
        _equal(self.election_statuses().get("voting_status"), status, "Election online status")

    @keyword("the administrator prepares the election and opens online voting")
    def prepare_and_open(self):
        self.key_ceremony()
        self.publish()
        self.set_event_voting("OPEN")

    def _election_voting(self, status, channel="ONLINE"):
        status = status.upper()
        if status not in STATUSES:
            raise ValueError(f"Unknown voting status {status}")
        code, output = self.step(
            "update-election-voting-status", "--election-event-id", self.event,
            "--election-id", self.election, "--voting-status", status,
            "--voting-channel", channel, check=False,
        )  # fmt: skip
        refused = code != 0 or re.search(r"^Error!", output, re.MULTILINE)
        message = "\n".join(line for line in output.splitlines() if "rror" in line)
        self.last_outcome = Outcome(
            f"Setting {CHANNEL_NAMES[channel]} voting of the election to {status}", not refused,
            "status-change-refused" if refused else "", message,
        )  # fmt: skip
        logger.info(self.last_outcome.describe())
        return self.last_outcome

    @keyword("the administrator sets online voting of the election to ${status}")
    def set_election_voting(self, status):
        outcome = self._election_voting(status)
        if not outcome.accepted:
            raise AssertionError(outcome.describe())
        _equal(self.election_statuses().get("voting_status"), status.upper(), "Election online status")

    @keyword("the administrator tries to set online voting of the election to ${status}")
    def try_election_voting(self, status):
        self._election_voting(status)

    @keyword("the stored online voting status of the election should be ${status}")
    def check_election_voting(self, status):
        _equal(self.election_statuses().get("voting_status"), status.upper(), "Election online status")

    @keyword("the administrator sets early voting of the election to ${status}")
    def set_election_early_voting(self, status):
        outcome = self._election_voting(status, "EARLY_VOTING")
        if not outcome.accepted:
            raise AssertionError(outcome.describe())
        self.check_election_early_voting(status)

    @keyword("the stored early voting status of the election should be ${status}")
    def check_election_early_voting(self, status):
        actual = self.election_statuses().get("early_voting_status")
        _equal(actual, status.upper(), "Election early voting status")

    def voters_by_channel(self, election):
        """{channel: voters} counted from the channel each voter's latest accepted ballot carries.

        OVCS: the administrator's election statistics (see ELECTION_STATS). Release 10.1 has
        none by channel; it stores the channel in each cast vote's annotations
        (windmill postgres/cast_vote.rs), read here from the administrator's
        sequent_backend_cast_vote rows. Channels without voters are absent.
        """
        self._runtime()
        if not is_ovcs():
            latest = {}
            for row in self.admin_cast_votes(election):
                if row["status"] == "valid":
                    key = row["voter_id_string"]
                    if key not in latest or str(row["created_at"]) >= str(latest[key]["created_at"]):
                        latest[key] = row
            counts = {}
            for row in latest.values():
                channel = (row["annotations"] or {}).get("voting_channel")
                counts[channel] = counts.get(channel, 0) + 1
            return counts
        today = datetime.date.today()
        token = self.bootstrap.admin_token(self.client.Keycloak())
        stats = self.client.Hasura(token=token, role="admin-dashboard-view").query(
            ELECTION_STATS,
            {
                "object": {
                    "election_event_id": self.event,
                    "election_id": election,
                    "start_date": (today - datetime.timedelta(days=1)).isoformat(),
                    "end_date": (today + datetime.timedelta(days=1)).isoformat(),
                    "user_timezone": "UTC",
                }
            },
        )["getElectionStats"]
        return {
            row["channel"]: row["count"]
            for row in stats["voters_by_channel"]
            if row["count"]
        }

    @keyword("every stored ballot of the election should be recorded on the ${channel} channel")
    def check_stored_channels(self, channel):
        """The voters with an accepted ballot in the election (their own ballot-box view) are
        exactly the voters the statistics count on `channel`, and no other channel has any.

        Release 10.1: every cast vote row of the election carries `channel` in its annotations.
        """
        if not is_ovcs():
            channels = [(row["annotations"] or {}).get("voting_channel") for row in self.admin_cast_votes(self.election)]
            if not channels:
                raise AssertionError("The election has no stored ballot")
            _equal(sorted(set(channels)), [channel], "Voting channel of the stored ballots")
            logger.info(f"{len(channels)} stored ballot(s), each recorded on the {channel} channel.")
            return
        voters = {row["voter"] for row in self.ballot_box_ballots(self.election)}
        if not voters:
            raise AssertionError("The election has no stored ballot")
        _equal(
            self.voters_by_channel(self.election), {channel: len(voters)},
            "Voters per voting channel of the stored ballots",
        )  # fmt: skip
        logger.info(f"{len(voters)} voter(s) with stored ballots, each on the {channel} channel.")

    @keyword("the status change should be accepted")
    def status_change_accepted(self):
        if not self.last_outcome or not self.last_outcome.accepted:
            raise AssertionError(self.last_outcome.describe() if self.last_outcome else "No status change")

    @keyword("the status change should be refused")
    def status_change_refused(self):
        if not self.last_outcome or self.last_outcome.accepted:
            raise AssertionError(self.last_outcome.describe() if self.last_outcome else "No status change")

    # Voters

    def voter(self, number):
        number = int(number)
        if not 1 <= number <= len(self.voters):
            raise ValueError(f"There are {len(self.voters)} synthetic voters")
        return self.voters[number - 1]

    @keyword("voter ${number:\\d+} signs in")
    def sign_in(self, number):
        self.tokens[int(number)] = self.voting_portal.login(self.voter(number))
        logger.info(f"Voter {number} signed in to the voting portal realm.")

    def voter_files(self, number):
        if int(number) not in self.tokens:
            self.sign_in(number)
        status = self.voting_portal.status(self.tokens[int(number)])
        return status["get_ballot_files_urls"]["files"], status["cast_votes"]

    def cast(self, number, choices):
        """Encrypt with step-cli and send InsertCastVote as the portal does."""
        files, _ = self.voter_files(number)
        mine = [file for file in files if file["election_id"] == self.election]
        if len(mine) != 1:
            raise AssertionError(f"Voter {number} sees {len(mine)} published ballots")
        style, _ = self.voting_portal.ballot_style(mine[0])
        (contest,) = style["contests"]
        names = [name.strip() for name in choices.split(",") if name.strip()]
        ballot = self.voting_portal.encrypt(style, {contest["id"]: names})
        return self.submit_ballot(number, ballot)

    def submit_ballot(self, number, ballot):
        receipt, errors = self.voting_portal.cast(self.tokens[int(number)], ballot)
        action = f"Voter {number}'s ballot"
        if errors or not receipt:
            error = (errors or [{}])[0]
            outcome = Outcome(
                action, False, (error.get("extensions") or {}).get("code", ""),
                error.get("message", ""),
            )  # fmt: skip
        else:
            _equal(receipt["ballot_id"], ballot["ballotId"], "Receipt ballot ID")
            self.receipts.setdefault(int(number), []).append(receipt["ballot_id"])
            outcome = Outcome(action, True)
        self.last_outcome = outcome
        logger.info(outcome.describe())
        return outcome

    @keyword("voter ${number:\\d+} casts a ballot for ${choices}")
    def cast_accepted(self, number, choices):
        outcome = self.cast(number, choices)
        if not outcome.accepted:
            raise AssertionError(outcome.describe())

    @keyword("voter ${number:\\d+} tries to cast a ballot for ${choices}")
    def try_cast(self, number, choices):
        self.cast(number, choices)

    @keyword("the ballot should be accepted")
    def ballot_accepted(self):
        if not self.last_outcome or not self.last_outcome.accepted:
            raise AssertionError(self.last_outcome.describe() if self.last_outcome else "No ballot")

    @keyword('the ballot should be refused with "${code}"')
    def ballot_refused(self, code):
        outcome = self.last_outcome
        if not outcome or outcome.accepted or outcome.code != code:
            raise AssertionError(
                f"Expected a refusal with {code}; {outcome.describe() if outcome else 'no ballot'}"
            )

    @keyword('the refusal should mention "${text}"')
    def refusal_mentions(self, text):
        outcome = self.last_outcome
        if not outcome or outcome.accepted or text not in outcome.message:
            raise AssertionError(
                f"Expected a refusal mentioning {text!r}; "
                f"{outcome.describe() if outcome else 'nothing was refused'}"
            )

    @keyword("the ballot outcome should be ${outcome}")
    def ballot_outcome(self, outcome):
        """`accepted` or one of the refusals named in REFUSALS."""
        self.check_outcome(outcome, "ballot")

    @keyword("the status change outcome should be ${outcome}")
    def status_change_outcome(self, outcome):
        """`accepted` or `refused`."""
        self.check_outcome(outcome, "status change")

    def check_outcome(self, outcome, what):
        actual = self.last_outcome
        if actual is None:
            raise AssertionError(f"No {what} was attempted")
        if outcome == "accepted":
            if not actual.accepted:
                raise AssertionError(actual.describe())
            return
        if outcome not in REFUSALS:
            raise ValueError(f"Unknown outcome {outcome!r}; use accepted or {', '.join(REFUSALS)}")
        code, mentions, avoids = REFUSALS[outcome]
        if (
            actual.accepted
            or (code and actual.code != code)
            or (mentions and mentions not in actual.message)
            or (avoids and avoids in actual.message)
        ):
            raise AssertionError(f"Expected {what} {outcome}; {actual.describe()}")

    @keyword('the ballot voter ${number:\\d+} receives should show "${path}" as ${value}')
    def check_voter_file(self, number, path, value):
        files, _ = self.voter_files(number)
        (mine,) = [file for file in files if file["election_id"] == self.election]
        actual = settings.read(mine, path)
        _equal(actual, settings.literal(value), f"Voter {number}'s ballot file {path}")

    @keyword("voter ${number:\\d+} should have ${count} stored ballot${plural:s?}")
    def check_voter_ballots(self, number, count, plural=""):
        _, votes = self.voter_files(number)
        mine = [vote for vote in votes if vote["election_id"] == self.election]
        _equal(len(mine), int(count), f"Ballots voter {number} sees as stored")

    def stored_ballots(self):
        """Every accepted ("valid") ballot of the event's ballot box, read as each synthetic
        voter sees their own (get_voter_cast_votes), in any order.

        Rows: ballot_id, ballot_id_source, status, election_id, area_id and voter (census
        number). OVCS has no administrator list of stored ballots, so the voters' own
        reads are the product's view; a ballot cast by anyone outside the census is not
        seen. With receipts signed by the ballot box, the box withholds ballot IDs from
        that list (ballot_box_reads.rs:190-195); the row then carries the receipt ID this
        library recorded at cast, matched in cast order, with ballot_id_source "receipt"
        instead of "box". The voter view has no channel: use voters_by_channel.

        Release 10.1 keeps sequent_backend_cast_vote: the rows are the administrator's
        accepted cast votes of the event, each matched to its census voter by the
        voter's account ID (the `sub` of the voter's token), with ballot_id_source "box".
        """
        self._runtime()
        if not is_ovcs():
            return self._release_stored_ballots()
        rows = []
        for number in range(1, len(self.voters) + 1):
            if number not in self.tokens:
                self.sign_in(number)
            votes = self.client.Hasura(token=self.tokens[number]).query(
                VOTER_BALLOTS, {"event": self.event}
            )["get_voter_cast_votes"]
            rows.extend(stored_rows(number, votes, self.receipts.get(number, [])))
        return rows

    def admin_cast_votes(self, election=None):
        """Release 10.1 only: the administrator's sequent_backend_cast_vote rows of the event
        (or of one election), every status. OVCS dropped the table (hasura migration
        1791308916074)."""
        if is_ovcs():
            raise AssertionError("OVCS has no sequent_backend_cast_vote; read stored_ballots() instead")
        self._runtime()
        where = "{election_event_id: {_eq: $event}}"
        variables = {"event": self.event}
        if election is not None:
            where = "{election_event_id: {_eq: $event}, election_id: {_eq: $election}}"
            variables["election"] = election
        declared = "$event: uuid!" + (", $election: uuid!" if election is not None else "")
        return self.admin.query(
            f"""query ({declared}) {{
              rows: sequent_backend_cast_vote(where: {where}, order_by: {{created_at: asc}}) {{
                ballot_id status election_id area_id voter_id_string annotations created_at
              }}
            }}""",
            variables,
        )["rows"]

    def _voter_account(self, number):
        """The account ID (token `sub`) of census voter `number`, who signs in when needed."""
        if number not in self.tokens:
            self.sign_in(number)
        payload = self.tokens[number].split(".")[1]
        claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
        return claims["sub"]

    def _release_stored_ballots(self):
        accounts = {self._voter_account(number): number for number in range(1, len(self.voters) + 1)}
        return [
            dict(
                ballot_id=row["ballot_id"],
                ballot_id_source="box",
                status=row["status"],
                election_id=row["election_id"],
                area_id=row.get("area_id"),
                voter=accounts[row["voter_id_string"]],
            )
            for row in self.admin_cast_votes()
            if row["status"] == "valid" and row["voter_id_string"] in accounts
        ]

    def ballot_box_ballots(self, election):
        """stored_ballots of one election."""
        return [row for row in self.stored_ballots() if row["election_id"] == election]

    @keyword("the ballot box of the election should hold ${count:\\d+} ballot${plural:s?}")
    def check_ballot_box(self, count, plural=""):
        rows = self.ballot_box_ballots(self.election)
        _equal(len(rows), int(count), "Valid ballots stored for the election")

    # Tally

    def seal_policy(self):
        """OVCS only; release 10.1 has no ballot box seals."""
        (row,) = self.stored_rows("event", "presentation")
        return (row["presentation"] or {}).get("ballot_box_seal_policy") or "seal-at-close"

    def wait_for_ballot_box_seals(self, timeout=600):
        """Wait for every votable box, including boxes that received zero votes.
        A style with only acclaimed contests creates no box (windmill
        services/ballot_box_seal/mod.rs expected_ballot_boxes). Failed seals always fail the case.
        Release 10.1 has no ballot box seals: the tally starts at once."""
        if not is_ovcs() or self.seal_policy() == DO_NOT_SEAL:
            return
        boxes = {
            (style["election_id"], style["area_id"])
            for style in self.published_styles()
            if any(contest.get("is_acclaimed") is not True for contest in style["contests"])
        }
        last = None

        def sealed():
            nonlocal last
            rows = self.admin.query(
                """query ($event: uuid!) {
                  rows: sequent_backend_ballot_box_seal(where: {election_event_id: {_eq: $event}}) {
                    election_id area_id status failure_reason
                  }
                }""",
                {"event": self.event},
            )["rows"]
            status = {(row["election_id"], row["area_id"]): row for row in rows}
            failed = [row for row in rows if row["status"] == "failed"]
            if failed:
                raise AssertionError(
                    f"A ballot box seal failed: {failed[0].get('failure_reason') or 'no reason given'}"
                )
            states = sorted((status.get(box) or {}).get("status") or "absent" for box in boxes)
            if states != last:
                last = states
                logger.info(f"Ballot box seals: {', '.join(states) or 'no published box'}.")
            return all(state == "published" for state in states)

        try:
            self.client.wait_until("the ballot box seals on the board", sealed, timeout=timeout, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed seals were {last!r}.") from error

    @keyword("the administrator completes the tally")
    def tally(self):
        self.wait_for_ballot_box_seals()
        _, output = self.step(
            "start-tally", "--election-event-id", self.event, "--tally-type",
            "ELECTORAL_RESULTS",
        )  # fmt: skip
        session = self.client.StepCli.last_id(output)
        self.completed("sequent_backend_tally_session", session, "Electoral results tally", 900)
        (execution,) = self.admin.query(
            """query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }""",
            {"session": session},
        )["rows"]
        self.results = self.admin.query(
            """query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                eligible: elegible_census total_votes total_valid_votes total_blank_votes total_invalid_votes
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
            }""",
            {"result": execution["results_event_id"], "contest": self.contest},
        )

    @keyword("the administrator closes voting and completes the tally")
    def close_and_tally(self):
        if self.election_statuses().get("voting_status") != "CLOSED":
            self.set_event_voting("CLOSED")
        self.tally()

    @keyword(
        "there should be ${valid:\\d+} valid ballots, ${blank:\\d+} blank ballots and ${invalid:\\d+} invalid ballots"
    )
    def check_turnout(self, valid, blank, invalid):
        valid, blank, invalid = int(valid), int(blank), int(invalid)
        (totals,) = self.results["contests"]
        expected = dict(
            eligible=self.electorate, total_votes=valid + invalid, total_valid_votes=valid,
            total_blank_votes=blank, total_invalid_votes=invalid,
        )  # fmt: skip
        _equal(totals, expected, "Persisted ballot totals")

    @keyword("the candidate totals should be")
    def check_candidates(self, **expected):
        expected = {name: int(votes) for name, votes in expected.items()}
        totals = {self.names[row["candidate_id"]]: row["cast_votes"] for row in self.results["candidates"]}
        _equal(totals, expected, "Persisted candidate totals")

    @keyword("the elected candidates in order should be")
    def check_winners(self, *expected):
        winners = sorted(
            (row["winning_position"], self.names[row["candidate_id"]])
            for row in self.results["candidates"]
            if row["winning_position"] is not None
        )
        _equal([name for _, name in winners], list(expected), "Persisted winner order")

    @keyword("archive the election event and remove the local fixture")
    def archive_and_cleanup(self):
        """Teardown for cases that start a key ceremony or a tally they do not wait out.

        The trustees' board review reads only events with is_archived = false
        (windmill/src/postgres/election_event.rs:660-666), so archiving, as the admin
        portal's Archive action does (MenuActions.tsx:150-156), takes this event's
        unfinished work out of later cases' way. Teardown runs after the case's own
        checks. Use it only for an event this case imported itself.
        """
        try:
            if self.event is not None:
                self.admin.query(
                    """mutation ($event: uuid!) {
                      update_sequent_backend_election_event(
                        where: {id: {_eq: $event}}, _set: {is_archived: true}
                      ) { affected_rows }
                    }""",
                    {"event": self.event},
                )
                logger.info("Archived the case's election event.")
        finally:
            self.cleanup()

    def _end_test(self, data, result):
        # The case's evidence for the Election Test Explorer, when the lane asks for it
        # (common/evidence.py); it never changes the result.
        try:
            evidence.capture_test(data, result, self.event)
        finally:
            self.cleanup()

    @keyword("remove the local fixture and CLI session")
    def cleanup(self):
        if self.cli is not None:
            self.cli.close()
            self.cli = None
        self.tokens.clear()


def stored_rows(number, votes, receipts):
    """A voter's accepted ballots as stored_ballots rows; see BatteryElection.stored_ballots."""
    accepted = [vote for vote in votes if vote["status"] == "valid"]
    rows = []
    for index, vote in enumerate(accepted):
        from_receipt = not vote.get("ballot_id") and index < len(receipts)
        rows.append(
            dict(
                ballot_id=receipts[index] if from_receipt else vote.get("ballot_id"),
                # "hidden": the box withholds the ID and this library cast no ballot
                # it could take it from (a browser cast, for example).
                ballot_id_source=(
                    "box" if vote.get("ballot_id") else "receipt" if from_receipt else "hidden"
                ),
                status=vote["status"],
                election_id=vote["election_id"],
                area_id=vote.get("area_id"),
                voter=number,
            )
        )
    return rows
