# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Event, tenant and candidate configuration keywords on top of BatteryElection.

Read-back suites share the configured events in `configured-events.json`: each
is imported and published once per Robot process and every case only reads it.
Cases that change product state use their own BatteryElection event.

The same file serves both product lines (common/product.py). A configured event's
`product:<name>` block holds the settings only that product declares; they are written
after the shared ones, and only for that product.
"""

import atexit
import json
import re
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common import evidence, settings
from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection, Outcome, file_sha256
from scripts.e2e.robot.battery.common.product import PRODUCTS, TAG_PREFIX, is_ovcs, product

CONFIGURED_EVENTS = Path(__file__).with_name("configured-events.json")
FIXTURE_EVENT_ID = "bdb79900-a46f-4539-8eb6-09c428b5e9c9"
IMPORT_TASK_FAILED = "Import election event task failed"
# windmill services/audit_log_export.rs SQL_MANIFEST_TABLE and sql_footer.
SQL_MANIFEST = re.compile(r"INSERT INTO audit_log_export VALUES \('((?:[^']|'')*)'::jsonb\);")
# hasura/metadata/actions.yaml: export_tenant_logs is granted to this role only.
TENANT_LOGS_EXPORT_ROLE = "tenant-logs-export"
_IMPORTED = {}
_FAILED = {}


def authored_events():
    return json.loads(CONFIGURED_EVENTS.read_text())


def owners(authored, name=None):
    """The fixture owners of one configured event for product `name` (default: this one),
    without its run markers (`tally`): the shared assignments, then those of the event's
    `product:<name>` block, in that order. The other product's block is left out."""
    name = product() if name is None else name
    if name not in PRODUCTS:
        raise ValueError(f"Unknown product {name!r}")
    merged = {}
    for owner, assignments in authored.items():
        if owner != "tally" and not owner.startswith(TAG_PREFIX):
            merged[owner] = dict(assignments)
    for owner, assignments in authored.get(TAG_PREFIX + name, {}).items():
        merged.setdefault(owner, {}).update(assignments)
    return merged


def results_database_value(row, path, expected=None):
    """One setting of a tally results database row. The tally writes JSON columns as text and
    flags as SQLite integers or, for candidates (a CSV import), as text (sequent-core
    sqlite/election_event.rs:43-47, sqlite/candidate.rs:46-50)."""
    column = path.split(".", 1)[0]
    row = dict(row)
    value = row.get(column)
    if isinstance(value, str) and value[:1] in ("{", "["):
        row[column] = json.loads(value)
    actual = settings.read(row, path)
    if isinstance(expected, bool):
        if isinstance(actual, int) and not isinstance(actual, bool):
            return bool(actual)
        if actual in ("true", "false"):
            return actual == "true"
    return actual


def author(election, settings_by_owner):
    """Write each authored setting of one configured event into its fixture."""
    for owner, assignments in owners(settings_by_owner).items():
        for path, value in assignments.items():
            election.set_fixture_setting(owner, path, json.dumps(value))


def _cleanup_imported():
    for election in _IMPORTED.values():
        election.cleanup()


atexit.register(_cleanup_imported)


def sql_export_manifest(text):
    """The manifest a SQL export of an audit log ends with."""
    found = SQL_MANIFEST.findall(text)
    if not found:
        raise AssertionError("The SQL export has no audit_log_export manifest")
    return json.loads(found[-1].replace("''", "'"))


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(
            f"{description}: expected {settings.show(expected)}, got {settings.show(actual)}"
        )


def _messages(logs):
    """The log texts of a task, with quotes unescaped where a log holds a Debug-formatted error."""
    return " ".join(
        entry.get("log_text", "") if isinstance(entry, dict) else str(entry)
        for entry in (logs or [])
    ).replace('\\"', '"')


@library(scope="SUITE")
class EventContracts:
    ROBOT_LISTENER_API_VERSION = 3

    def __init__(self):
        # A library listener: a case that reads a configured event leaves that event's
        # evidence when the lane asks for it (common/evidence.py).
        self.ROBOT_LIBRARY_LISTENER = self
        self.original_tenant = None
        self.used_event = None

    # Configured events shared by read-back suites

    def configured(self, name):
        if name in _FAILED:
            raise AssertionError(f"Configured event {name} could not be prepared: {_FAILED[name]}")
        if name not in _IMPORTED:
            authored = authored_events()
            if name not in authored:
                raise ValueError(f"No configured event {name} in {CONFIGURED_EVENTS.name}")
            election = BatteryElection()
            election.new_event(1)
            author(election, authored[name])
            try:
                election.import_event()
                if authored[name].get("tally"):
                    # One key ceremony, one ballot and one tally per run.
                    election.prepare_and_open()
                    election.cast_accepted("1", "Alice")
                    election.close_and_tally()
                else:
                    # OVCS rejects a demo key on a manual-ceremonies event; release 10.1
                    # publishes it without a key ceremony.
                    presentation = election.document["election_event"]["presentation"]
                    if is_ovcs() and presentation.get("ceremonies_policy") == "manual-ceremonies":
                        election.key_ceremony()
                    election.publish()
            except Exception as error:
                _FAILED[name] = f"{type(error).__name__}: {str(error)[:300]}"
                election.cleanup()
                raise
            _IMPORTED[name] = election
            logger.info(f"Configured event {name} was imported as {election.event} and prepared.")
        self.used_event = _IMPORTED[name].event
        return _IMPORTED[name]

    def _end_test(self, data, result):
        event, self.used_event = self.used_event, None
        evidence.capture_test(data, result, event)

    @keyword("configured event ${name} is imported and published")
    def import_configured(self, name):
        self.configured(name)

    @keyword('in event ${name} the stored ${owner} setting "${path}" should be ${value}')
    def check_configured_stored(self, name, owner, path, value):
        self.configured(name).check_stored(owner, path, value)

    @keyword('in event ${name} the stored ${owner} has no "${path}" setting')
    def check_configured_absent(self, name, owner, path):
        self.configured(name).check_stored_absent(owner, path)

    @keyword('in event ${name} the published ballot style setting "${path}" should be ${value}')
    def check_configured_published(self, name, path, value):
        self.configured(name).check_published(path, value)

    @keyword('in event ${name} the published ballot style has no "${path}" setting')
    def check_configured_published_absent(self, name, path):
        actual = settings.read(self.configured(name).published_style(), path)
        if actual not in (settings.MISSING, None):
            raise AssertionError(f"Published ballot style {path} is {settings.show(actual)}")

    @keyword('in event ${name} the tally results database should carry the stored ${owner} setting "${path}"')
    def check_results_database(self, name, owner, path):
        """A storage contract: the tally copies the stored row into its results database,
        which post_tally uploads (windmill tasks/post_tally.rs:393-435)."""
        from scripts.e2e.robot.battery.election.ElectionStack import tally_results_database_rows

        if not authored_events()[name].get("tally"):
            raise ValueError(f"Configured event {name} is not tallied")
        election = self.configured(name)
        expected = election.stored(owner, path)
        if expected is None or expected is settings.MISSING:
            raise AssertionError(f"Event {name} has no stored {owner} {path} to compare")
        table = "election_event" if owner == "event" else owner.split(" ", 1)[0]
        identifier = election.event if owner == "event" else election.stored_item(owner, "id")["id"]
        rows = [row for row in tally_results_database_rows(election, table) if row.get("id") == identifier]
        if len(rows) != 1:
            raise AssertionError(f"Expected one {owner} row in the tally results database, found {len(rows)}")
        _equal(results_database_value(rows[0], path, expected), expected, f"Tally results database {owner} {path}")

    @keyword("in event ${name} the stored audit event should be the event itself")
    def check_audit_event_is_itself(self, name):
        election = self.configured(name)
        _equal(election.stored("event", "audit_election_event_id"), election.event,
               "Stored audit election event")  # fmt: skip
        if election.event == FIXTURE_EVENT_ID:
            raise AssertionError("The import kept the exported event's own ID")

    @keyword('in event ${name} candidate ${candidate} should belong to contest "${contest}"')
    def check_candidate_contest(self, name, candidate, contest):
        election = self.configured(name)
        stored = election.stored_item(f"candidate {candidate}", "contest_id")["contest_id"]
        contests = [
            row["id"] for row in election.stored_rows("contest", "id presentation")
            if settings.english_name(row) == contest
        ]  # fmt: skip
        _equal([stored], contests, f"Stored contest of {candidate}")
        (published,) = [
            c for c in election.published_style()["contests"]
            if c["id"] == stored
        ]  # fmt: skip
        names = [settings.english_name(c) for c in published["candidates"]]
        if candidate not in names:
            raise AssertionError(f"The published contest {contest} lists {names}")

    # The case's own event (BatteryElection, one per case)

    @staticmethod
    def election():
        return BuiltIn().get_library_instance("BatteryElection")

    def failed_tasks(self, election_event_id):
        """Failed tasks of one event: the case's own, imported in this case."""
        election = self.election()
        election._runtime()
        where = {
            "tenant_id": {"_eq": election.client.TENANT_ID},
            "execution_status": {"_eq": "FAILED"},
            "election_event_id": {"_eq": election_event_id},
        }
        return election.admin.query(
            """query ($where: sequent_backend_tasks_execution_bool_exp!) {
              rows: sequent_backend_tasks_execution(where: $where, order_by: {created_at: desc}, limit: 200) {
                type logs
              }
            }""",
            {"where": where},
        )["rows"]

    @keyword("the import task should have failed")
    def import_task_failed(self):
        """step-cli's answer when the import task ends FAILED (step-cli commands/import_election_event.rs:63)."""
        outcome = self.election().last_outcome
        if not outcome or IMPORT_TASK_FAILED not in outcome.message:
            raise AssertionError(
                "The import was not refused by its task; step-cli said "
                f"{outcome.message[:300] if outcome else 'nothing'}"
            )
        logger.info("step-cli reported that the import task failed.")

    def _stored_elections(self):
        """Elections whose external id is this case file's own (scripts/e2e/journeys/fixtures.py:41)."""
        election = self.election()
        external_id = f"council-{election.tag}"
        rows = election.admin.query(
            """query ($external: String!) {
              rows: sequent_backend_election(where: {external_id: {_eq: $external}}) { election_event_id }
            }""",
            {"external": external_id},
        )["rows"]
        return external_id, rows

    @keyword("no election event from this case should be stored")
    def no_event_stored(self):
        external_id, rows = self._stored_elections()
        _equal(rows, [], f"Stored elections of this case's event ({external_id})")

    @keyword("an election event from this case should be stored")
    def event_stored(self):
        external_id, rows = self._stored_elections()
        _equal([row["election_event_id"] for row in rows], [self.election().event],
               f"Stored elections of this case's event ({external_id})")  # fmt: skip

    @keyword("the administrator tries to publish the ballot")
    def try_publish(self):
        election = self.election()
        status, output = election.step("publish", "--election-event-id", election.event, check=False)
        refused = status != 0 or re.search(r"^Error!", output, re.MULTILINE)
        message = "\n".join(line for line in output.splitlines() if "rror" in line)
        election.last_outcome = Outcome("Publishing the ballot", not refused,
                                        "publication-refused" if refused else "", message)  # fmt: skip
        logger.info(election.last_outcome.describe())

    @keyword("the publication should be refused")
    def publication_refused(self):
        outcome = self.election().last_outcome
        if not outcome or outcome.accepted:
            raise AssertionError(outcome.describe() if outcome else "Nothing was published")

    @keyword("the publication should be accepted")
    def publication_accepted(self):
        election = self.election()
        if not election.last_outcome or not election.last_outcome.accepted:
            raise AssertionError(election.last_outcome.describe())
        election.client.wait_until("the published ballot style", election.published_styles, timeout=300)

    @keyword('the failed ballot generation should report "${reason}"')
    def generation_reported(self, reason):
        election = self.election()
        texts = [_messages(row["logs"]) for row in self.failed_tasks(election.event)]
        found = [text for text in texts if reason in text]
        if not found:
            raise AssertionError(f"No failed task of this event reports {reason!r}: {texts[:3]}")
        logger.info(f"The failed ballot generation reported: {found[0][:800]}")

    @keyword("the administrator asks to ${action:open|close} online voting for the whole event")
    def ask_voting_status(self, action):
        election = self.election()
        wanted = {"open": "OPEN", "close": "CLOSED"}[action]
        status, output = election.step(
            "update-event-voting-status", "--election-event-id", election.event,
            "--voting-status", wanted, "--voting-channel", "ONLINE", check=False,
        )  # fmt: skip
        refused = status != 0 or re.search(r"^Error!", output, re.MULTILINE)
        election.last_outcome = Outcome(f"Setting online voting to {wanted}", not refused, "",
                                        "\n".join(l for l in output.splitlines() if "rror" in l))  # fmt: skip
        logger.info(election.last_outcome.describe())

    @keyword("the administrator without the election label should be refused a key ceremony")
    def require_ceremony_label(self):
        """Ask the action for its error code. A blank ID alone could have many causes."""
        election = self.election()
        _, admin = self.tenant_admin()
        trustees = election.admin.query(
            "query { rows: sequent_backend_trustee { name } }"
        )["rows"]
        names = [row["name"] for row in trustees]
        if len(names) != 2:
            raise AssertionError(f"Expected the two stack trustees, got {len(names)}")
        result = admin.query(
            """mutation ($event: String!, $trustees: [String!]) {
              create_keys_ceremony(object: {election_event_id: $event, threshold: 2,
                trustee_names: $trustees, name: "Harbour keys", is_automatic_ceremony: true}) {
                keys_ceremony_id error_message
              }
            }""",
            {"event": election.event, "trustees": names},
        )["create_keys_ceremony"]
        _equal(result["error_message"], "permission-labels", "Reason for refusing the key ceremony")
        _equal(result["keys_ceremony_id"], "", "Refused key ceremony ID")
        rows = election.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id }
            }""",
            {"event": election.event},
        )["rows"]
        _equal(len(rows), 0, "Stored key ceremonies after refusal")

    @keyword("the administrator archives the election event")
    def archive_event(self):
        """The admin portal's Archive action: an update of the event row as the tenant administrator."""
        election = self.election()
        client, hasura = self.tenant_admin()
        result = hasura.query(
            """mutation ($id: uuid!) {
              update_sequent_backend_election_event(where: {id: {_eq: $id}}, _set: {is_archived: true}) { affected_rows }
            }""",
            {"id": election.event},
        )
        _equal(result["update_sequent_backend_election_event"]["affected_rows"], 1, "Archived events")

    @keyword('the refusal message should be exactly "${text}"')
    def refusal_exactly(self, text):
        outcome = self.election().last_outcome
        if not outcome or outcome.accepted or outcome.message != text:
            raise AssertionError(f"Expected a refusal reading exactly {text!r}; "
                                 f"{outcome.describe() if outcome else 'nothing happened'}")  # fmt: skip

    @keyword("no ballot publication should exist for the event")
    def no_publication(self):
        election = self.election()
        rows = election.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event}}) { id }
            }""",
            {"event": election.event},
        )["rows"]
        _equal(rows, [], "Ballot publications of the event")

    @keyword("the stored online voting status of the event should be ${status}")
    def check_event_voting(self, status):
        election = self.election()
        (row,) = election.stored_rows("event", "status")
        _equal((row["status"] or {}).get("voting_status"), status.upper(), "Event online status")

    @keyword("voter ${number:\\d+} asks for the cast vote log of the election")
    def ask_cast_vote_log(self, number):
        self._ask_cast_vote_log(self.election(), number)

    @keyword("in event ${name} voter ${number:\\d+} asks for the cast vote log of the election")
    def ask_configured_cast_vote_log(self, name, number):
        self.election().last_outcome = self._ask_cast_vote_log(self.configured(name), number)

    def _ask_cast_vote_log(self, election, number):
        if int(number) not in election.tokens:
            election.sign_in(number)
        query = election.voting.portal_query("listCastVoteMessages")
        result = election.client.Hasura(token=election.tokens[int(number)]).execute(
            query,
            {"tenantId": election.client.TENANT_ID, "electionEventId": election.event,
             "electionId": election.election, "ballotId": ""},
        )  # fmt: skip
        errors = result.get("errors")
        listing = (result.get("data") or {}).get("list_cast_vote_messages")
        if errors or listing is None:
            error = (errors or [{}])[0]
            outcome = Outcome("The cast vote log request", False,
                              (error.get("extensions") or {}).get("code", ""), error.get("message", ""))  # fmt: skip
        else:
            outcome = Outcome("The cast vote log request", True)
            logger.info(f"The log listed {listing.get('total')} cast vote messages.")
        election.last_outcome = outcome
        logger.info(outcome.describe())
        return outcome

    @keyword("the request should be accepted")
    def request_accepted(self):
        outcome = self.election().last_outcome
        if not outcome or not outcome.accepted:
            raise AssertionError(outcome.describe() if outcome else "No request")

    @keyword("the request should be refused")
    def request_refused(self):
        outcome = self.election().last_outcome
        if not outcome or outcome.accepted:
            raise AssertionError(outcome.describe() if outcome else "No request")

    def voter_realm(self, name):
        election = self.configured(name)
        realm = election.client.event_realm(election.event)
        return election.client.Keycloak().admin("GET", realm)

    @keyword('in event ${name} the voter sign-in realm should default to the language "${locale}"')
    def check_realm_locale(self, name, locale):
        _equal(self.voter_realm(name).get("defaultLocale"), locale, "Voter realm default locale")

    @keyword('in event ${name} the voter sign-in realm should force the language "${code}"')
    def check_realm_forced(self, name, code):
        attributes = self.voter_realm(name).get("attributes") or {}
        _equal(
            (attributes.get("language_detection_policy"), attributes.get("forced_language_code")),
            ("force-default", code), "Voter realm language attributes",
        )  # fmt: skip

    @keyword("in event ${name} the voter sign-in realm should not force a language")
    def check_realm_not_forced(self, name):
        attributes = self.voter_realm(name).get("attributes") or {}
        _equal(
            (attributes.get("language_detection_policy"), attributes.get("forced_language_code")),
            (None, None), "Voter realm language attributes",
        )  # fmt: skip

    @keyword("refreshing the public results index should report the website is ${status:enabled|disabled}")
    def check_results_index(self, status):
        """Ask the results publication service to rebuild the event's public index. The
        action takes the event id as a uuid on OVCS and as a String on release 10.1
        (hasura/metadata/actions.graphql refreshResultsPublicationIndex)."""
        election = self.election()
        _, admin = self.tenant_admin()
        event_type = "uuid!" if is_ovcs() else "String!"
        result = admin.query(
            f"""mutation ($event: {event_type}) {{
              refreshResultsPublicationIndex(election_event_id: $event) {{
                election_event_id results_enabled
              }}
            }}""",
            {"event": election.event},
        )["refreshResultsPublicationIndex"]
        _equal(result["election_event_id"], election.event, "Results index owner")
        _equal(result["results_enabled"], status == "enabled", "Public results index enabled")

    @keyword("the administrator configures the results website as ${status}, ${access}, ${scope}")
    def configure_results_website(self, status, access, scope):
        election = self.election()
        election.step(
            "configure-results-website", "--election-event-id", election.event,
            "--status", status, "--access", access, "--visibility-scope", scope,
        )  # fmt: skip

    @keyword("the administrator tries to configure the results website as ${status}, ${access}, ${scope}")
    def try_configure_results_website(self, status, access, scope):
        election = self.election()
        code, output = election.step(
            "configure-results-website", "--election-event-id", election.event,
            "--status", status, "--access", access, "--visibility-scope", scope, check=False,
        )  # fmt: skip
        refused = code != 0 or re.search(r"^Error!", output, re.MULTILINE)
        election.last_outcome = Outcome("Configuring the results website", not refused,
                                        "configuration-refused" if refused else "", output[-600:])  # fmt: skip
        logger.info(election.last_outcome.describe())

    @keyword("the configuration should be accepted")
    def configuration_accepted(self):
        outcome = self.election().last_outcome
        if outcome is None or not outcome.accepted:
            raise AssertionError(outcome.describe() if outcome else "Nothing was configured")

    @keyword('the configuration should be refused because "${reason}"')
    def configuration_refused(self, reason):
        outcome = self.election().last_outcome
        if outcome is None or outcome.accepted or reason not in outcome.message:
            raise AssertionError(f"Expected a refusal because {reason!r}; "
                                 f"{outcome.describe() if outcome else 'nothing happened'}")  # fmt: skip

    # Tenant settings, written as the tenant administrator does in the admin portal

    def tenant_admin(self):
        election = self.election()
        election._runtime()
        token = election.bootstrap.admin_token(election.client.Keycloak())
        return election.client, election.client.Hasura(token=token)

    def tenant_row(self, hasura, client):
        (row,) = hasura.query(
            "query ($id: uuid!) { rows: sequent_backend_tenant(where: {id: {_eq: $id}}) { settings annotations } }",
            {"id": client.TENANT_ID},
        )["rows"]
        return row

    @keyword('the tenant administrator saves the tenant ${column} setting "${path}" as ${value}')
    def save_tenant_setting(self, column, path, value):
        if column not in ("settings", "annotations"):
            raise ValueError("The tenant administrator edits settings or annotations")
        client, hasura = self.tenant_admin()
        row = self.tenant_row(hasura, client)
        if self.original_tenant is None:
            self.original_tenant = row
        changed = json.loads(json.dumps(row[column] or {}))
        settings.write(changed, path, settings.literal(value))
        result = hasura.query(
            f"""mutation ($id: uuid!, $value: jsonb!) {{
              update_sequent_backend_tenant(where: {{id: {{_eq: $id}}}}, _set: {{{column}: $value}}) {{ affected_rows }}
            }}""",
            {"id": client.TENANT_ID, "value": changed},
        )
        _equal(result["update_sequent_backend_tenant"]["affected_rows"], 1, "Updated tenant rows")

    @keyword('the stored tenant ${column} setting "${path}" should be ${value}')
    def check_tenant_setting(self, column, path, value):
        client, hasura = self.tenant_admin()
        actual = settings.read(self.tenant_row(hasura, client)[column], path)
        _equal(actual, settings.literal(value), f"Stored tenant {column} {path}")
        logger.info(f"The tenant row holds {column} {path} = {settings.show(actual)}.")

    @keyword("the current tenant settings are kept to be restored")
    def remember_tenant(self):
        client, hasura = self.tenant_admin()
        if self.original_tenant is None:
            self.original_tenant = self.tenant_row(hasura, client)

    @keyword("restore the tenant settings")
    def restore_tenant(self):
        if self.original_tenant is None:
            return
        client, hasura = self.tenant_admin()
        hasura.query(
            """mutation ($id: uuid!, $settings: jsonb, $annotations: jsonb) {
              update_sequent_backend_tenant(where: {id: {_eq: $id}}, _set: {settings: $settings, annotations: $annotations}) { affected_rows }
            }""",
            {"id": client.TENANT_ID, **self.original_tenant},
        )
        self.original_tenant = None

    @keyword('the tenant administrator removes the tenant ${column} setting "${path}"')
    def remove_tenant_setting(self, column, path):
        if column not in ("settings", "annotations"):
            raise ValueError("The tenant administrator edits settings or annotations")
        client, hasura = self.tenant_admin()
        row = self.tenant_row(hasura, client)
        if self.original_tenant is None:
            self.original_tenant = row
        changed = json.loads(json.dumps(row[column] or {}))
        settings.write(changed, path, settings.MISSING)
        hasura.query(
            f"""mutation ($id: uuid!, $value: jsonb!) {{
              update_sequent_backend_tenant(where: {{id: {{_eq: $id}}}}, _set: {{{column}: $value}}) {{ affected_rows }}
            }}""",
            {"id": client.TENANT_ID, "value": changed},
        )

    @keyword("the tenant administrator exports the tenant log as SQL")
    def export_tenant_log(self):
        """The admin portal's tenant log export: the export_tenant_logs action
        (harvest routes/export_tenant_logs.rs), run by the EXPORT_TENANT_LOGS task
        (windmill tasks/export_audit_logs.rs), whose document step-cli downloads.

        Local call: the shared client has no audit log export yet."""
        election = self.election()
        client, _ = self.tenant_admin()
        token = election.bootstrap.admin_token(client.Keycloak())
        result = client.Hasura(token=token, role=TENANT_LOGS_EXPORT_ROLE).query(
            """mutation { export: export_tenant_logs(format: "SQL", scope: "TENANT_LOG") {
                document_id task_execution { id } } }"""
        )["export"]
        election.completed("sequent_backend_tasks_execution", result["task_execution"]["id"],
                           "The tenant log export", 300)  # fmt: skip
        if election.cli is None:
            election._runtime()
        path = election.cli.directory / "tenant-log.sql"
        election.step("download-document", "--document-id", result["document_id"], "--output", str(path))
        self.export_manifest = sql_export_manifest(path.read_text())
        logger.info(f"The export manifest names the time zone {self.export_manifest.get('time_zone')!r}.")

    @keyword('the exported tenant log should show its times in "${zone}"')
    def check_export_zone(self, zone):
        _equal(self.export_manifest.get("time_zone"), zone, "Time zone of the exported tenant log")

    # OVCS ballot box, receipt and voter file policies

    @keyword('the published ballot style should carry a "${path}" setting')
    def check_published_present(self, path):
        actual = settings.read(self.election().published_style(), path)
        if actual in (settings.MISSING, None):
            raise AssertionError(f"The published ballot style carries no {path}")
        logger.info(f"The published ballot style carries {path}.")

    @keyword('the published ballot style carries no "${path}" setting')
    def check_published_absent(self, path):
        actual = settings.read(self.election().published_style(), path)
        if actual not in (settings.MISSING, None):
            raise AssertionError(f"The published ballot style carries {path} = {settings.show(actual)}")

    def _seals(self):
        election = self.election()
        return election.admin.query(
            """query ($election: uuid!) {
              rows: sequent_backend_ballot_box_seal(where: {election_id: {_eq: $election}}) {
                area_id status published_at public_path
              }
            }""",
            {"election": election.election},
        )["rows"]

    @keyword("the election should have ${count:\\d+} ballot box seals")
    def check_seal_count(self, count):
        """Seals are created in the close's own transaction (windmill
        services/ballot_box_seal/mod.rs on_close), so a CLOSED status already shows them."""
        _equal(len(self._seals()), int(count), "Ballot box seals of the election")

    @keyword("every ballot box seal of the election should be published ${how:with|without} a public record")
    def check_seals_published(self, how):
        """windmill seals and publishes each box after its deadline
        (tasks/seal_ballot_boxes.rs); only a public record policy gives the record a
        public path (services/ballot_box_seal/publish.rs record_public_path)."""
        election = self.election()
        seen = {}

        def published():
            seen["rows"] = self._seals()
            return seen["rows"] and all(row["published_at"] for row in seen["rows"])

        try:
            election.client.wait_until("the published ballot box seals", published, timeout=600, interval=5)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Last observed seals: {seen.get('rows')}") from error
        paths = [row["public_path"] for row in seen["rows"]]
        if how == "with" and not all(paths):
            raise AssertionError(f"A published seal has no public record path: {paths}")
        if how == "without" and any(paths):
            raise AssertionError(f"A published seal has a public record path: {paths}")

    @keyword('the publication should fail because "${reason}"')
    def publication_failed_because(self, reason):
        """The reason is in the publish answer or in a failed task of the event."""
        election = self.election()
        outcome = election.last_outcome
        if outcome and reason in (outcome.message or ""):
            return
        found = {}

        def reported():
            texts = [_messages(row["logs"]) for row in self.failed_tasks(election.event)]
            found["texts"] = texts
            return any(reason in text for text in texts)

        try:
            election.client.wait_until(f"a failed task reporting {reason!r}", reported, timeout=300, interval=3)
        except TimeoutError as error:
            raise AssertionError(f"{error}. Failed tasks: {found.get('texts', [])[:3]}") from error

    @keyword('a failed task of the event should report "${reason}"')
    def failed_task_reported(self, reason):
        texts = [_messages(row["logs"]) for row in self.failed_tasks(self.election().event)]
        if not any(reason in text for text in texts):
            raise AssertionError(f"No failed task of this event reports {reason!r}: {texts[:3]}")

    @keyword("the administrator imports the election event without its census")
    def import_without_census(self):
        """Local stand-in, until the shared BatteryElection offers it: the same step-cli
        import as `The administrator imports the election event`, without its census."""
        election = self.election()
        status, output = election._import()
        if status != 0 or re.search(r"^Error!", output, re.MULTILINE):
            raise AssertionError(f"The import was refused: {output[-600:]}")
        election.event = election.client.StepCli.last_id(output)
        election.elections = election.stored_rows("election", "id external_id")

    @keyword("the administrator imports the census ${how:with its SHA-256|without a SHA-256}")
    def import_census(self, how):
        from scripts.e2e.journeys import fixtures

        election = self.election()
        census = election.cli.directory / "census.csv"
        authorized = "|".join(sorted(str(row["external_id"]) for row in election.elections))
        fixtures.write_census(census, election.tag, election.electorate, authorized)
        arguments = ["import-voters", "--election-event-id", election.event, "--file-path", str(census), "--is-local"]
        if how == "with its SHA-256":
            arguments += ["--sha256", file_sha256(census)]
        status, output = election.step(*arguments, check=False)
        refused = status != 0 or re.search(r"^Error!", output, re.MULTILINE)
        election.last_outcome = Outcome("Importing the census", not refused, "census-refused" if refused else "",
                                        "\n".join(line for line in output.splitlines() if "rror" in line))  # fmt: skip
        logger.info(election.last_outcome.describe())

    @keyword("the census import should be ${state:accepted|refused}")
    def census_outcome(self, state):
        outcome = self.election().last_outcome
        if outcome is None or outcome.accepted != (state == "accepted"):
            raise AssertionError(outcome.describe() if outcome else "No census was imported")

    @keyword("the event's voter realm should hold ${count:\\d+} of this case's voters")
    def check_realm_voters(self, count):
        """The census usernames carry the case's tag (scripts/e2e/journeys/fixtures.py write_census)."""
        election = self.election()
        realm = election.client.event_realm(election.event)
        prefix = f"e2e-{election.tag}-"
        users = election.client.Keycloak().admin(
            "GET", f"{realm}/users?briefRepresentation=true&max=1000&search={prefix}"
        )
        names = [user["username"] for user in users or [] if user["username"].startswith(prefix)]
        _equal(len(names), int(count), "Voters of this case in the event's realm")
