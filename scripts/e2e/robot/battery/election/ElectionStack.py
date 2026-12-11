# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Election and contest steps on the release stack beyond the shared keywords.

Works on the case's BatteryElection instance: the same fixture document,
imported event, step-cli session and outcome that the shared keywords use.
"""

import atexit
import json
import re
import uuid
from datetime import datetime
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



def _names(text):
    return [part.strip() for part in text.replace(" and ", ",").split(",") if part.strip()]


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(
            f"{description}: expected {settings.show(expected)}, got {settings.show(actual)}"
        )


def _cleanup_imported():
    for election in _IMPORTED.values():
        election.cleanup()


atexit.register(_cleanup_imported)


def _newest(rows):
    """The newest row as windmill orders tally sessions and executions: created_at, then id
    (postgres/tally_session_execution.rs get_last_tally_session_execution)."""
    if not rows:
        raise AssertionError("There is no tally row to choose from")
    return max(rows, key=lambda row: (datetime.fromisoformat(row["created_at"]), uuid.UUID(row["id"])))


def _post_tally_settled(session):
    """windmill completes a tally with is_post_task_completed false (postgres/tally_session.rs:558-573)
    and sets it true in the transaction that stores the post-tally execution (:517-530)."""
    annotations = session.get("annotations") or {}
    return (
        session["execution_status"] == "SUCCESS"
        and session["is_execution_completed"] is True
        and annotations.get("is_post_task_completed") is True
    )


def _execution_facts(execution):
    if not execution:
        return "none"
    keys = ("id", "created_at", "current_message_id", "results_event_id")
    return ", ".join(f"{key}={execution.get(key)}" for key in keys)


def _session_facts(session):
    if not session:
        return "none"
    annotations = session.get("annotations") or {}
    return (f"id={session['id']}, tally_type={session['tally_type']}, execution_status={session['execution_status']}, "
            f"is_execution_completed={session['is_execution_completed']}, "
            f"is_post_task_completed={annotations.get('is_post_task_completed')}")  # fmt: skip


def _redact(text):
    text = re.sub(r"eyJ[\w-]+\.[\w-]+\.[\w-]+", "<token>", text)
    return re.sub(r"(?i)(bearer|password|secret)(\W+)\S+", r"\1\2<redacted>", text)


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

    @keyword('the stored keys ceremony reference should be the stored annotation "${key}", rewritten from ${authored} as a new UUID')
    def rewritten_reference(self, key, authored):
        """Import replaces every UUID in the uploaded document with a fresh v4 id, the
        same one wherever the old id appears (sequent-core services/replace_uuids.rs:12-44)."""
        election = self.election
        reference = election.stored("election", "keys_ceremony_id")
        annotation = election.stored("election", f"annotations.{key}")
        _equal(reference, annotation, f"Stored keys ceremony reference against annotation {key}")
        if reference == authored:
            raise AssertionError(f"The stored keys ceremony reference is still the authored {authored}")
        if uuid.UUID(reference).version != 4:
            raise AssertionError("The stored keys ceremony reference is not a version 4 UUID")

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
        The case then reads that event like one it imported itself. A
        configuration marked `publish` also gets its key ceremony and ballot
        publication, once.
        """
        if name in _FAILED:
            raise AssertionError(f"The configured event {name} could not be imported: {_FAILED[name]}")
        if name not in _IMPORTED:
            configured = json.loads(STACK_EVENTS.read_text())[name]
            shared = BatteryElection()
            shared.new_event(1)
            for owner in ("election", "contest", "area"):
                for path, value in configured.get(owner, {}).items():
                    shared.set_fixture_setting(owner, path, json.dumps(value))
            if "slates" in configured:
                _author_slates(shared.document, configured["slates"])
            try:
                shared.import_event()
                if configured.get("publish"):
                    shared.key_ceremony()
                    shared.publish()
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

    @keyword("the configured election event ${name} is imported and published")
    def configured_published(self, name):
        if not json.loads(STACK_EVENTS.read_text())[name].get("publish"):
            raise ValueError(f"The configured event {name} is not marked to be published")
        self.configured(name)

    def _published_slates(self):
        style = self.election.published_style()
        text = (style.get("election_annotations") or {}).get(SLATES)
        if text is None:
            raise AssertionError("The published ballot style carries no slate configuration")
        return json.loads(text)

    @keyword("the published slate configuration should have ${field} ${value}")
    def published_slate_config(self, field, value):
        actual = self._published_slates().get(field, settings.MISSING)
        _equal(actual, settings.literal(value), f"Published slate configuration {field}")

    @keyword("the published slate ${slate} should have ${path} ${value}")
    def published_slate(self, slate, path, value):
        matches = [s for s in self._published_slates()["slates"] if s["id"] == slate]
        if len(matches) != 1:
            raise AssertionError(f"Expected one published slate {slate}, found {len(matches)}")
        actual = settings.read(matches[0], path)
        _equal(actual, settings.literal(value), f"Published slate {slate} {path}")

    @keyword("the published slate ${slate} should list exactly ${names} in the contest")
    def published_slate_members(self, slate, names):
        """Import gives every candidate a new id, so the names are resolved to the stored ones."""
        ids = self._ids()
        matches = [s for s in self._published_slates()["slates"] if s["id"] == slate]
        if len(matches) != 1:
            raise AssertionError(f"Expected one published slate {slate}, found {len(matches)}")
        expected = {self.election.contest: [ids[name] for name in _names(names)]}
        _equal(matches[0]["members"], expected, f"Published slate {slate} members")

    @keyword("the elected candidates should be exactly ${names}")
    def elected_exactly(self, names):
        elected = sorted(self.election.names[row["candidate_id"]] for row in self.election.results["candidates"]
                         if row["winning_position"] is not None)  # fmt: skip
        _equal(elected, sorted(_names(names)), "Elected candidates")

    @keyword("the contest should report ${eligible:\\d+} eligible voters and ${votes:\\d+} votes")
    def contest_participation(self, eligible, votes):
        (totals,) = self.election.results["contests"]
        _equal({"eligible": totals["eligible"], "total_votes": totals["total_votes"]},
               {"eligible": int(eligible), "total_votes": int(votes)}, "Persisted contest participation")  # fmt: skip

    @keyword('the published ballot style should have no "${path}" setting')
    def published_missing(self, path):
        actual = settings.read(self.election.published_style(), path)
        if actual is not settings.MISSING:
            raise AssertionError(f"The published ballot style carries {path} = {settings.show(actual)}")

    @keyword("the administrator closes voting and starts the tally")
    def close_and_start_tally(self):
        election = self.election
        if election.election_statuses().get("voting_status") != "CLOSED":
            election.set_event_voting("CLOSED")
        _, output = election.step(
            "start-tally", "--election-event-id", election.event, "--tally-type",
            "ELECTORAL_RESULTS",
        )  # fmt: skip
        self.tally_session = election.client.StepCli.last_id(output)

    @keyword("the tally should wait for an administrator tie-break between ${names}")
    def awaits_tie_break(self, names):
        """windmill pauses a tally whose instant-runoff tie needs an external decision
        (tasks/execute_tally_session.rs:1595-1604) and records a pending resolution
        (services/ceremonies/tally_resolution.rs:149-196)."""
        election = self.election
        expected = sorted(self._ids()[name] for name in _names(names))
        query = """query ($session: uuid!) {
          sessions: sequent_backend_tally_session(where: {id: {_eq: $session}}) { execution_status }
          resolutions: sequent_backend_tally_session_resolution(where: {tally_session_id: {_eq: $session}}) {
            resolution_type status resolution_data
          }
        }"""
        seen = {}

        def paused():
            seen.update(election.admin.query(query, {"session": self.tally_session}))
            (session,) = seen["sessions"]
            if session["execution_status"] in ("SUCCESS", "CANCELLED"):
                raise AssertionError(f"The tally ended in {session['execution_status']} without waiting")
            return session["execution_status"] == "AWAITING_INPUT" and seen["resolutions"]

        try:
            election.client.wait_until("Tally awaiting a tie-break", paused, timeout=900, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed: {seen}") from error
        (resolution,) = seen["resolutions"]
        _equal(resolution["resolution_type"], "irv_tie_break", "Resolution type")
        _equal(resolution["status"], "pending", "Resolution status")
        tied = sorted(resolution["resolution_data"]["tied_candidate_ids"])
        _equal(tied, expected, "Tied candidates")

    @keyword("exactly one of ${names} should be elected")
    def one_elected(self, names):
        ids = self._ids()
        allowed = {ids[name] for name in _names(names)}
        elected = [row["candidate_id"] for row in self.election.results["candidates"]
                   if row["winning_position"] is not None]  # fmt: skip
        if len(elected) != 1 or elected[0] not in allowed:
            raise AssertionError(f"Expected exactly one of {sorted(_names(names))} elected, got {elected}")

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

    def _tally_source(self):
        """The case's electoral results tally once windmill has finished with it, and its current execution."""
        election = self.election
        query = """query ($event: uuid!) {
          sessions: sequent_backend_tally_session(where: {election_event_id: {_eq: $event}}) {
            id created_at tally_type execution_status is_execution_completed annotations
          }
        }"""
        seen = {}

        def settled():
            sessions = [s for s in election.admin.query(query, {"event": election.event})["sessions"]
                        if s["tally_type"] in (None, "ELECTORAL_RESULTS")]  # fmt: skip
            if not sessions:
                return False
            seen["session"] = _newest(sessions)
            return _post_tally_settled(seen["session"])

        try:
            election.client.wait_until("the tally's post-tally task", settled, timeout=600, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed session: {_session_facts(seen.get('session'))}") from error
        return seen["session"], self._current_execution(seen["session"]["id"])

    def _current_execution(self, session_id):
        executions = self.election.admin.query(
            """query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}}) {
                id created_at current_message_id results_event_id
              }
            }""",
            {"session": session_id},
        )["rows"]
        return _newest(executions)

    @keyword("the administrator publishes the tally results on the results website")
    def publish_results(self):
        """step-cli configure-results-website and publish-results, the ordinary path to the
        windmill PUBLISH_RESULTS_WEBSITE task (services/results_publication.rs:1764).

        The source is the tally session's current execution, offered only after the post-tally
        task has added its final one (tasks/post_tally.rs:444-475)."""
        election = self.election
        election.step("configure-results-website", "--election-event-id", election.event)
        session, execution = self._tally_source()
        if execution["results_event_id"] is None:
            raise AssertionError(f"The current tally execution has no results: {_execution_facts(execution)}")

        def refused(reason):
            current = self._current_execution(session["id"])
            return AssertionError(
                f"{reason}\nOffered execution: {_execution_facts(execution)}\n"
                f"Current execution now: {_execution_facts(current)}\nSession: {_session_facts(session)}"
            )

        status, output = election.step(
            "publish-results", "--election-event-id", election.event,
            "--tally-session-id", session["id"],
            "--tally-session-execution-id", execution["id"],
            "--results-event-id", execution["results_event_id"],
            "--election-id", election.election, "--contest-id", election.contest,
            check=False,
        )  # fmt: skip
        match = re.search(r"Publication ID:\S*\s+\S*?([0-9a-f]{8}-[0-9a-f-]{27})", output)
        if status != 0 or not match:
            raise refused(f"The results publication was refused: {_redact(output[-600:])}")
        query = """query ($id: uuid!) {
          rows: sequent_backend_tally_results_publication(where: {id: {_eq: $id}}) {
            publication_status error_message manifest
          }
        }"""
        seen = {}

        def published():
            (row,) = election.admin.query(query, {"id": match.group(1)})["rows"]
            seen.update(row)
            if row["publication_status"] == "Failed":
                raise refused(f"The results publication failed: {_redact(row['error_message'] or '')}")
            return row["publication_status"] == "Published"

        try:
            election.client.wait_until("the published results", published, timeout=600, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed: {seen.get('publication_status')!r}") from error
        self.results_manifest = seen["manifest"]

    @keyword("the published results should style the election with ${css}")
    def published_results_css(self, css):
        elections = self.results_manifest["custom_css"]["elections"]
        _equal(elections.get(self.election.election, settings.MISSING), settings.literal(css),
               "Style sheet the published results give the election")  # fmt: skip

    @keyword('the published results should give the election no style sheet and no "${marker}"')
    def published_results_without_css(self, marker):
        elections = self.results_manifest["custom_css"]["elections"]
        _equal(elections.get(self.election.election, settings.MISSING), settings.MISSING,
               "Style sheet the published results give the election")  # fmt: skip
        if marker in json.dumps(self.results_manifest):
            raise AssertionError(f"The published results manifest contains {marker}")

    @keyword("the stored slate configuration should list slates ${ids}")
    def stored_slates(self, ids):
        annotations = self.election.stored("election", "annotations")
        config = json.loads(annotations[SLATES])
        actual = [slate["id"] for slate in config["slates"]]
        expected = [part.strip() for part in ids.replace(" and ", ",").split(",")]
        if actual != expected:
            raise AssertionError(f"Stored slates: expected {expected}, got {actual}")
