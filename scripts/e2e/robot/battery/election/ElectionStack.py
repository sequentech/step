# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Election and contest steps on the stack beyond the shared keywords.

Works on the case's BatteryElection instance: the same fixture document,
imported event, step-cli session and outcome that the shared keywords use.
The same keywords serve OVCS and release 10.1; they branch on product() only
where the products differ.
"""

import atexit
import json
import re
import sqlite3
import uuid
from datetime import datetime
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import DO_NOT_SEAL, BatteryElection, Outcome
from scripts.e2e.robot.battery.common.product import is_ovcs, product

STACK_EVENTS = Path(__file__).with_name("stack-events.json")
SHARED = ("event", "elections", "contest", "names", "document", "tag", "electorate", "voters", "overlay")
_IMPORTED = {}
_TALLIED = set()
_FAILED = {}



def stack_configuration(name):
    """The named configuration of stack-events.json for the product under test.

    A configuration may hold `products`: per product, owners (`event`, `election`,
    `contest`, `area`) whose settings are added to the shared ones (a product setting
    replaces a shared setting of the same path) and any other key, such as `slates`,
    that replaces the shared value. The other product's entry is ignored."""
    configured = dict(json.loads(STACK_EVENTS.read_text())[name])
    overlay = (configured.pop("products", None) or {}).get(product()) or {}
    for key, value in overlay.items():
        if isinstance(value, dict) and isinstance(configured.get(key), dict):
            configured[key] = {**configured[key], **value}
        else:
            configured[key] = value
    return configured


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


# Local helper until the shared client offers one; other battery directories import it by name.
RESULTS_DATABASE_TABLES = ("election_event", "election", "contest", "candidate", "area", "area_contest")


DOCUMENT_DOWNLOAD_ROLE = "document-download"


def download_event_document(election, document):
    """The bytes of a document of the case's event, fetched as the admin portal does: fetchDocument
    with the event (harvest routes/fetch_document.rs). Release 10.1 keys an event's document by its
    event (sequent-core services/s3.rs get_document_key), and `step download-document` asks without
    one, so it only reaches documents not tied to an event."""
    token = election.bootstrap.admin_token(election.client.Keycloak())
    url = election.client.Hasura(token=token, role=DOCUMENT_DOWNLOAD_ROLE).query(
        """query ($event: String, $document: String!) {
          fetchDocument(election_event_id: $event, document_id: $document) { url }
        }""",
        {"event": election.event, "document": document},
    )["fetchDocument"]["url"]
    response = election.client.http_get(url)
    if response.status != 200:
        raise AssertionError(f"Downloading document {document} answered HTTP {response.status}")
    return response.body


def tally_results_database_rows(election, table):
    """Rows of `table` in the newest tally results database of the event, as dicts.

    post_tally uploads the tally's SQLite database as results-<results_event_id>.db and
    records it in the execution's documents.sqlite (windmill tasks/post_tally.rs:393-435);
    the tally fills it from the stored event rows (windmill
    services/ceremonies/velvet_tally.rs:987-1100, sequent-core sqlite/election.rs and
    sqlite/contests.rs). Call it after a completed tally."""
    if table not in RESULTS_DATABASE_TABLES:
        raise ValueError(f"Unknown tally results database table {table!r}")
    executions = election.admin.query(
        """query ($event: uuid!) {
          rows: sequent_backend_tally_session_execution(where: {election_event_id: {_eq: $event},
            results_event_id: {_is_null: false}}, order_by: {created_at: desc}) { documents }
        }""",
        {"event": election.event},
    )["rows"]
    document = next((row["documents"]["sqlite"] for row in executions
                     if (row.get("documents") or {}).get("sqlite")), None)  # fmt: skip
    if document is None:
        raise AssertionError("No tally execution of the event has a tally results database")
    path = Path(election.cli.directory) / f"results-{document}.db"
    path.write_bytes(download_event_document(election, document))
    with sqlite3.connect(path) as database:
        database.row_factory = sqlite3.Row
        return [dict(row) for row in database.execute(f"SELECT * FROM {table}")]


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
        (tasks/import_election_event.rs:252-253). The step that failed follows
        `Error processing election event file: `. On OVCS its cause stays in the chain
        after it (services/import/import_election_event.rs:2994); release 10.1 wraps the
        step with `{err}` and drops the cause, so the line ends with the step
        (import_election_event.rs:2087). Both forms match."""
        outcome = self.election.last_outcome
        if outcome is None or outcome.code != "import-refused":
            raise AssertionError("No import was refused in this case")
        named = re.compile(re.escape(f"Error processing election event file: {step}") + r"(:|$)")
        if not any(named.search(line.rstrip()) for line in outcome.message.splitlines()):
            raise AssertionError(f"No failed import task names the step {step!r}: {outcome.message[:800]}")

    @keyword("the import check should refuse the slate configuration")
    def import_check_refuses_slates(self):
        """harvest checks the bundle before the import task. OVCS answers with the shared
        sequent-core check's summary (election_config/problem.rs:495); release 10.1 with
        the slate check's own message (sequent-core slates/election.rs:44)."""
        if is_ovcs():
            reason = "Error checking import: The election event bundle cannot be imported"
        else:
            reason = "Error checking import: Invalid slate configuration"
        self.election.import_refusal_reports(reason)

    @keyword("the event does not seal its ballot boxes")
    def event_without_seals(self):
        """OVCS seals the ballot boxes at close unless the event says do-not-seal
        (presentation.ballot_box_seal_policy). Release 10.1 has no ballot box seals, so
        the import file keeps no such setting."""
        if is_ovcs():
            self.election.set_fixture_setting("event", "presentation.ballot_box_seal_policy", json.dumps(DO_NOT_SEAL))
            return
        logger.info("Release 10.1 has no ballot box seals: the event needs no seal policy.")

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

    @keyword("the election reader lists ${first} and ${second}")
    def list_as_reader(self, first, second):
        """Read both imported IDs under the real election-read role, with no admin secret."""
        election = self.election
        token = election.bootstrap.admin_token(election.client.Keycloak())
        reader = election.client.Hasura(token=token, role="election-read")
        names = {_IMPORTED[name].election: name for name in (first, second)}
        if len(names) != 2:
            raise AssertionError("The reader needs two distinct elections")
        rows = reader.query(
            """query ($ids: [uuid!]!) {
              rows: sequent_backend_election(where: {id: {_in: $ids}}) { id }
            }""",
            {"ids": list(names)},
        )["rows"]
        self.visible_elections = [names[row["id"]] for row in rows]

    @keyword("the reader should see only ${name}")
    def check_visible_election(self, name):
        _equal(self.visible_elections, [name], "Elections visible to the reader")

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
            configured = stack_configuration(name)
            shared = BatteryElection()
            shared.new_event(1)
            for owner in ("event", "election", "contest", "area"):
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
        if not stack_configuration(name).get("publish"):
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
        election.wait_for_ballot_box_seals()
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
        # A deliberately early attempt must reach the voting-period check while the polls are open.
        if self.election.election_statuses().get("voting_status") == "CLOSED":
            self.election.wait_for_ballot_box_seals()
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

    @keyword("the administrator schedules the election's voting start at ${local} local time without naming a zone")
    def schedule_voting_start(self, local):
        """The election date form's action (admin-portal/src/queries/ManageElectionDates.ts) with a
        wall time and no zone: harvest's /manage-election-dates resolves it in the election's zone
        (windmill services/election_dates.rs:527-531 and resolve_schedule at :143-150, sequent-core
        time_zones.rs:32-47 effective_time_zone). It needs a user token, as the admin portal sends."""
        election = self.election
        token = election.bootstrap.admin_token(election.client.Keycloak())
        answer = election.client.Hasura(token=token).query(
            """mutation ($event: uuid!, $election: uuid, $local: String, $processor: String!,
                         $channels: [VotingStatusChannel!]) {
              manage_election_dates(election_event_id: $event, election_id: $election,
                                    local_date_time: $local, event_processor: $processor,
                                    voting_channels: $channels) {
                error_msg scheduled_date
              }
            }""",
            {"event": election.event, "election": election.election, "local": local,
             "processor": "START_VOTING_PERIOD", "channels": ["ONLINE"]},
        )["manage_election_dates"]  # fmt: skip
        if answer.get("error_msg"):
            raise AssertionError(f"The schedule was refused: {answer['error_msg']}")
        self.scheduled_date = answer["scheduled_date"]
        logger.info(f"The voting start was saved as {self.scheduled_date}.")

    @keyword("the stored voting start of the election should be ${instant} in ${zone}")
    def stored_voting_start(self, instant, zone):
        """The answer's instant and the scheduled event row windmill stored for the election
        (services/election_dates.rs:748-818)."""
        election = self.election
        _equal(self.scheduled_date, instant, "Saved voting start")
        rows = election.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_scheduled_event(where: {election_event_id: {_eq: $event}}) {
                event_processor event_payload cron_config
              }
            }""",
            {"event": election.event},
        )["rows"]
        mine = [row for row in rows if row["event_processor"] == "START_VOTING_PERIOD"
                and (row["event_payload"] or {}).get("election_id") == election.election]  # fmt: skip
        if len(mine) != 1:
            raise AssertionError(f"Expected one stored voting start for the election, found {len(mine)}")
        cron = mine[0]["cron_config"] or {}
        _equal({"scheduled_date": cron.get("scheduled_date"), "timezone": cron.get("timezone")},
               {"scheduled_date": instant, "timezone": zone}, "Stored voting start")  # fmt: skip

    @keyword("the published ballot style should encrypt with the key of the election's keys ceremony")
    def published_key_is_ceremony_key(self):
        """Publication reads the stored election's keys_ceremony_id, takes that ceremony's
        public key (windmill services/ballot_styles/ballot_style.rs:135-147) and the
        builder writes it with the ceremony id and is_demo false (sequent-core
        ballot_style.rs:155-168). Without a ceremony the builder falls back to a demo key.
        Release 10.1 publishes the same key (windmill ballot_style.rs:176-185) but its
        PublicKeyConfig has only public_key and is_demo (sequent-core ballot.rs:82-85), so
        no ceremony id is compared there."""
        election = self.election
        ceremony = election.stored("election", "keys_ceremony_id")
        if not ceremony:
            raise AssertionError("The stored election names no keys ceremony")
        (row,) = election.admin.query(
            """query ($ceremony: uuid!) {
              rows: sequent_backend_keys_ceremony(where: {id: {_eq: $ceremony}}) { id status }
            }""",
            {"ceremony": ceremony},
        )["rows"]
        key = (row["status"] or {}).get("public_key")
        if not key:
            raise AssertionError(f"Keys ceremony {ceremony} has no public key")
        published = election.published_style().get("public_key") or {}
        if not is_ovcs():
            _equal({"public_key": published.get("public_key"), "is_demo": published.get("is_demo")},
                   {"public_key": key, "is_demo": False}, "Published ballot style key")  # fmt: skip
            return
        _equal({"public_key": published.get("public_key"), "is_demo": published.get("is_demo"),
                "keys_ceremony_id": published.get("keys_ceremony_id")},
               {"public_key": key, "is_demo": False, "keys_ceremony_id": ceremony},
               "Published ballot style key")  # fmt: skip

    @keyword("the administrator completes an initialization report")
    def initialization_report(self):
        """An initialization report is a tally session of type INITIALIZATION_REPORT. It
        needs no ballot box seals (windmill services/ceremonies/tally_ceremony.rs:408), and
        when it covers the election's areas windmill sets the election's
        initialization_report_generated (services/initialization_record.rs:304-311)."""
        election = self.election
        _, output = election.step(
            "start-tally", "--election-event-id", election.event,
            "--tally-type", "INITIALIZATION_REPORT",
        )  # fmt: skip
        session = election.client.StepCli.last_id(output)
        election.completed("sequent_backend_tally_session", session, "Initialization report", 900)

    @keyword("the election should have a null permission label in both stores")
    def unlabelled_export(self):
        """The stack administrator cannot run a ceremony for a restricted election."""
        election = self.election
        _equal(election.stored("election", "permission_label"), None, "Imported permission label")
        rows = tally_results_database_rows(election, "election")
        (row,) = [item for item in rows if item["id"] == election.election]
        _equal(row["permission_label"], None, "Exported permission label")

    @keyword('the tally results database should carry the stored ${owner} setting "${path}"')
    def results_database_carries(self, owner, path):
        """The tally copies the stored row into its results database verbatim, JSON columns
        as text (sequent-core sqlite/election.rs:44-60, sqlite/contests.rs:25-39). A storage
        contract: the case shows the copy, not a decision made with the value."""
        election = self.election
        expected = election.stored(owner, path)
        if expected is None or expected is settings.MISSING:
            raise AssertionError(f"The case has no stored {owner} {path} to compare")
        identifier = {"election": election.election, "contest": election.contest}[owner]
        rows = [row for row in tally_results_database_rows(election, owner) if row.get("id") == identifier]
        if len(rows) != 1:
            raise AssertionError(f"Expected one {owner} row in the tally results database, found {len(rows)}")
        column = path.split(".", 1)[0]
        row = dict(rows[0])
        if isinstance(row.get(column), str) and row[column][:1] in ("{", "["):
            row[column] = json.loads(row[column])
        actual = settings.read(row, path)
        if isinstance(expected, bool) and isinstance(actual, int):
            actual = bool(actual)
        _equal(actual, expected, f"Tally results database {owner} {path}")

    @keyword("the configured election event ${name} is imported and tallied")
    def configured_tallied(self, name):
        """One import, one cast ballot and one tally per run for a configuration marked `tally`."""
        if not stack_configuration(name).get("tally"):
            raise ValueError(f"The configured event {name} is not marked to be tallied")
        key = f"{name} tallied"
        if key in _FAILED:
            raise AssertionError(f"The configured event {name} could not be tallied: {_FAILED[key]}")
        self.configured(name)
        if key not in _TALLIED:
            election = self.election
            try:
                election.prepare_and_open()
                election.cast_accepted("1", "Alice")
                election.close_and_tally()
            except Exception as error:
                _FAILED[key] = f"{type(error).__name__}: {str(error)[:300]}"
                raise
            _TALLIED.add(key)

    def _refusal_warnings(self):
        """Warnings of the newest failed task's stored problems. A refused import check keeps
        the whole validation report, warnings included, in the task's annotations
        (harvest routes/insert_election_event.rs:234-243, windmill
        services/tasks_execution.rs:633-658); step-cli prints only the errors."""
        election = self.election
        outcome = election.last_outcome
        if outcome is None or outcome.code != "import-refused":
            raise AssertionError("No import was refused in this case")
        rows = election.admin.query(
            """query ($tenant: uuid!) {
              rows: sequent_backend_tasks_execution(where: {tenant_id: {_eq: $tenant},
                execution_status: {_eq: "FAILED"}}, order_by: {created_at: desc}, limit: 1) { annotations }
            }""",
            {"tenant": election.client.TENANT_ID},
        )["rows"]
        problems = ((rows[0].get("annotations") or {}).get("problems") or []) if rows else []
        return [problem for problem in problems if problem.get("severity") == "warning"]

    @keyword('the refused import should warn "${identifier}" at ${path}')
    def refusal_lists_warning(self, identifier, path):
        warnings = self._refusal_warnings()
        if not any(w.get("id") == identifier and w.get("path") == path for w in warnings):
            raise AssertionError(f"No warning {identifier} at {path}: {warnings}")

    @keyword('the refused import should not warn "${identifier}"')
    def refusal_lists_no_warning(self, identifier):
        warnings = [w for w in self._refusal_warnings() if w.get("id") == identifier]
        if warnings:
            raise AssertionError(f"Unexpected warning {identifier}: {warnings}")

    @keyword("the stored slate configuration should list slates ${ids}")
    def stored_slates(self, ids):
        annotations = self.election.stored("election", "annotations")
        config = json.loads(annotations[SLATES])
        actual = [slate["id"] for slate in config["slates"]]
        expected = [part.strip() for part in ids.replace(" and ", ",").split(",")]
        if actual != expected:
            raise AssertionError(f"Stored slates: expected {expected}, got {actual}")
