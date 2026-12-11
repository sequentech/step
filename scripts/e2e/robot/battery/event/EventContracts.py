# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Event, tenant and candidate configuration keywords on top of BatteryElection.

Read-back suites share the configured events in `configured-events.json`: each
is imported and published once per Robot process and every case only reads it.
Cases that change product state use their own BatteryElection event.
"""

import atexit
import json
import re
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection, Outcome

CONFIGURED_EVENTS = Path(__file__).with_name("configured-events.json")
FIXTURE_EVENT_ID = "bdb79900-a46f-4539-8eb6-09c428b5e9c9"
IMPORT_TASK_FAILED = "Import election event task failed"
_IMPORTED = {}
_FAILED = {}


def authored_events():
    return json.loads(CONFIGURED_EVENTS.read_text())


def author(election, settings_by_owner):
    """Write each authored setting of one configured event into its fixture."""
    for owner, assignments in settings_by_owner.items():
        for path, value in assignments.items():
            election.set_fixture_setting(owner, path, json.dumps(value))


def _cleanup_imported():
    for election in _IMPORTED.values():
        election.cleanup()


atexit.register(_cleanup_imported)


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
    def __init__(self):
        self.original_tenant = None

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
                election.publish()
            except Exception as error:
                _FAILED[name] = f"{type(error).__name__}: {str(error)[:300]}"
                election.cleanup()
                raise
            _IMPORTED[name] = election
            logger.info(f"Configured event {name} was imported as {election.event} and published.")
        return _IMPORTED[name]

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

    def failed_tasks(self, election_event_id=None):
        election = self.election()
        election._runtime()
        where = {"tenant_id": {"_eq": election.client.TENANT_ID}, "execution_status": {"_eq": "FAILED"}}
        if election_event_id:
            where["election_event_id"] = {"_eq": election_event_id}
        return election.admin.query(
            """query ($where: sequent_backend_tasks_execution_bool_exp!) {
              rows: sequent_backend_tasks_execution(where: $where, order_by: {created_at: desc}, limit: 200) {
                type logs
              }
            }""",
            {"where": where},
        )["rows"]

    @keyword('the failed import should report "${reason}"')
    def import_reported(self, reason):
        """The reason a refused import gives, in step-cli's answer or its task log."""
        election = self.election()
        if election.last_outcome and reason in election.last_outcome.message.replace('\\"', '"'):
            logger.info(f"step-cli reported: {election.last_outcome.message[:500]}")
            return
        texts = [_messages(row["logs"]) for row in self.failed_tasks()]
        found = [text for text in texts if reason in text]
        if not found:
            raise AssertionError(
                f"No failed task reports {reason!r}; step-cli said "
                f"{election.last_outcome.message[:300] if election.last_outcome else 'nothing'}"
            )
        logger.info(f"The failed import task reported: {found[0][:800]}")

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

    @keyword("the administrator configures the results website as ${status}, ${access}, ${scope}")
    def configure_results_website(self, status, access, scope):
        election = self.election()
        election.step(
            "configure-results-website", "--election-event-id", election.event,
            "--status", status, "--access", access, "--visibility-scope", scope,
        )  # fmt: skip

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
