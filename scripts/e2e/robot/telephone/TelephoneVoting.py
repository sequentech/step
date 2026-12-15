# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Telephone voters calling the pinned Beyond IVR simulator (opt-in, see README.md).

The calls are placed by the public telephone load test driver,
packages/step-cli/scripts/run_telephone_load_test.py: it writes the phone
configuration, renders one input script per voter and runs the operator's
`ivr-cli --bundle dev`, built from the pinned Beyond revision, against this stack's
Keycloak and Hasura. Nothing here stands in for the client.
"""

import csv
import io
import os
import re
import sys
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.telephone import ivr_fixture

ROOT = Path(__file__).resolve().parents[4]
PUBLIC_DRIVER = ROOT / "packages/step-cli/scripts"
SIMULATOR = "STEP_ROBOT_IVR_CLI"
SECRETS = ("KEYCLOAK_IVR_SERVICE_CLIENT_SECRET", "KEYCLOAK_IVR_VOTING_CLIENT_SECRET")
SERVICE_CLIENT, VOTING_CLIENT = "ivr-service", "ivr-voting"
SYSTEM_NUMBER = "+111111111111"
CALL_TIMEOUT_SECS = 300
FIRST_USERNAME, FIRST_PIN = 9001, 4801


def missing_inputs(env):
    """What the operator has not supplied; empty when the case may run."""
    missing = [name for name in (SIMULATOR, *SECRETS) if not str(env.get(name) or "").strip()]
    if not missing:
        return ""
    return (
        "Opt-in telephone case: set " + ", ".join(missing) + " (the pinned Beyond ivr-cli and the "
        "ivr-service / ivr-voting client secrets this stack's windmill gives imported realms)"
    )


def telephone_voters(count):
    """Synthetic voters a keypad can identify: numeric username and PIN, distinct birth dates."""
    if not 1 <= count <= 31:
        raise ValueError("Between 1 and 31 telephone voters")
    return [
        {
            "username": str(FIRST_USERNAME + i),
            "password": str(FIRST_PIN + i),
            "dateOfBirth": f"1970-01-{i + 1:02d}",
        }
        for i in range(count)
    ]


def census_csv(voters, area, authorized):
    """The voters file for step-cli import-voters, with the columns the public driver reads."""
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["username", "area_name", "email", "email_verified", "password", "dateOfBirth",
                     "authorized-election-ids"])  # fmt: skip
    for voter in voters:
        writer.writerow([voter["username"], area, f"{voter['username']}@example.invalid", "true",
                         voter["password"], voter["dateOfBirth"], authorized])  # fmt: skip
    return out.getvalue()


def candidate_key(name, names):
    """The key of a candidate in a contest ordered alphabetically (contest candidates_order)."""
    ordered = sorted(names)
    if name not in ordered:
        raise ValueError(f"{name!r} is not one of {ordered}")
    return str(ordered.index(name) + 1)


def call_script(candidate):
    """One call's keys, in the steps of the public template (step-cli scripts/dtmf-template.example.txt).

    The battery event carries the same IVR flow as that template's event: two languages,
    date of birth then PIN, a declaration accepted with 2, an election list and an
    election language choice. Its single contest allows one choice, so the candidate's
    key is followed by the confirmation, as in each of the template's contests.
    """
    return "\n".join([
        "// Language select: English", "1",
        "// Authentication: date of birth then PIN", "{{DOB}}", "{{PIN}}",
        "// Eligibility declaration", "2",
        "// The only election on offer", "1",
        "// The election's language: English", "1",
        "// The contest: the chosen candidate, then confirm", candidate, "1",
        "// Ballot summary: submit", "0",
        "// Continue past the ballot receipt", "1",
        "",
    ])  # fmt: skip


def public_driver():
    if str(PUBLIC_DRIVER) not in sys.path:
        sys.path.insert(0, str(PUBLIC_DRIVER))
    import run_telephone_load_test

    return run_telephone_load_test


def _driven(action, *args, **kwargs):
    """The public driver ends the process on an error; report it as the case's failure."""
    try:
        return action(*args, **kwargs)
    except SystemExit as stop:
        raise AssertionError(f"The public telephone driver stopped ({stop.code}); see its messages above") from None


@library(scope="TEST", auto_keywords=False)
class TelephoneVoting:
    def __init__(self):
        self.voters, self.calls, self.valkey = [], 0, None

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    @keyword("the operator has supplied the pinned Beyond telephone simulator")
    def require_simulator(self):
        reason = missing_inputs(os.environ)
        if reason:
            BuiltIn().skip(reason)
        if not os.access(os.environ[SIMULATOR].strip(), os.X_OK):
            raise AssertionError(f"{SIMULATOR} does not name an executable ivr-cli")
        logger.info("Using the operator's ivr-cli.")

    @keyword("${count:\\d+} telephone voters with a date of birth and a PIN join the census")
    def add_voters(self, count):
        election = self.election
        self.voters = telephone_voters(int(count))
        authorized = "|".join(sorted(str(row["external_id"]) for row in election.elections))
        from scripts.e2e.journeys import fixtures

        path = election.cli.directory / "telephone-voters.csv"
        path.write_text(census_csv(self.voters, fixtures.AREA_NAME, authorized))
        election.step("import-voters", "--election-event-id", election.event, "--file-path", str(path), "--is-local")
        self.census = path
        logger.info(f"Imported {count} synthetic telephone voters.")

    def _telephone_status(self, status):
        election = self.election
        election.step(
            "update-event-voting-status", "--election-event-id", election.event,
            "--voting-status", status, "--voting-channel", "TELEPHONE",
        )  # fmt: skip
        stored = election.election_statuses().get("telephone_voting_status")
        if stored != status:
            raise AssertionError(f"The election's telephone voting status is {stored}, not {status}")
        logger.info(f"Telephone voting is {status}.")

    @keyword("the event carries the public telephone fixture's IVR configuration")
    def apply_ivr(self):
        """The service-account user and event IVR annotations of the public telephone fixture
        (ivr_fixture.py), checked field for field against it before the import."""
        from scripts.e2e.journeys import client

        source = ivr_fixture.canonical()
        document = self.election.document
        ivr_fixture.apply_parts(document, source, client.TENANT_ID)
        ivr_fixture.check_parts(document, source, client.TENANT_ID)
        logger.info("The event carries the canonical IVR clients, flow, service account and annotations.")

    @keyword("the ivr-service client should read the election event")
    def probe_event(self):
        """Read the event as the IVR does before any call, so a setup fault fails here with its
        cause, never as a telephone refusal."""
        from scripts.e2e.journeys import client

        election = self.election
        finding = ivr_fixture.probe(
            client.KEYCLOAK_URL, client.event_realm(election.event), SERVICE_CLIENT,
            os.environ[SECRETS[0]], client.HASURA_URL, election.event,
        )  # fmt: skip
        if finding:
            raise AssertionError(f"Telephone setup: {finding}")
        logger.info("The ivr-service client reads the election event.")

    @keyword("the administrator opens telephone voting")
    def open_telephone(self):
        self._telephone_status("OPEN")

    @keyword("the administrator closes telephone voting")
    def close_telephone(self):
        self._telephone_status("CLOSED")

    def _call(self, number, name):
        """Place one call with the public driver; return True when it reached the ballot locator."""
        driver, election = public_driver(), self.election
        number = int(number)
        if not 1 <= number <= len(self.voters):
            raise ValueError(f"There are {len(self.voters)} telephone voters")
        if self.valkey is None:
            self.valkey = _driven(driver.resolve_valkey_url, os.environ.get("VALKEY_URL"), True)
        from scripts.e2e.journeys import client

        self.calls += 1
        work = election.cli.directory / f"telephone-call-{self.calls}"
        work.mkdir()
        summary = work / "event.json"
        summary.write_text(json_text({
            "election_event_id": election.event,
            "keycloak_realm": client.event_realm(election.event),
            "keycloak_url": client.KEYCLOAK_URL,
            "hasura_url": client.HASURA_URL,
            "voters_csv": str(self.census),
            "voting_channel": "TELEPHONE",
        }))  # fmt: skip
        result = _driven(
            driver.place_calls_for_tenant,
            tenant_id=client.TENANT_ID, tenant_summary_json=summary, tenant_out_dir=work / "out",
            template_text=call_script(candidate_key(name, list(election.names.values()))),
            concurrency=1, max_calls=1, voter_offset=number - 1, call_timeout=CALL_TIMEOUT_SECS,
            system_number=SYSTEM_NUMBER,
            success_regex=re.compile(driver.DEFAULT_SUCCESS_REGEX, re.IGNORECASE),
            ivr_cli_bin=_driven(driver.find_ivr_cli, os.environ[SIMULATOR]),
            valkey_url=self.valkey, ivr_service_client_id=SERVICE_CLIENT, ivr_voting_client_id=VOTING_CLIENT,
            ivr_service_client_secret=os.environ[SECRETS[0]], ivr_voting_client_secret=os.environ[SECRETS[1]],
            keycloak_url_override=None, hasura_url_override=None,
        )  # fmt: skip
        reached = result["cast"] == 1
        logger.info(f"Telephone voter {number}'s call {'reached' if reached else 'did not reach'} the ballot "
                    f"locator; its log is {result['logs_dir']}.")  # fmt: skip
        return reached

    @keyword("telephone voter ${number:\\d+} calls and chooses ${name}")
    def call_and_cast(self, number, name):
        if not self._call(number, name):
            raise AssertionError(f"Telephone voter {number}'s call did not reach the ballot locator")

    @keyword("telephone voter ${number:\\d+} calls to choose ${name} and is turned away before the ballot locator")
    def call_turned_away(self, number, name):
        if self._call(number, name):
            raise AssertionError(f"Telephone voter {number}'s call reached the ballot locator")

    @keyword("the event should store ${count:\\d+} ballots, each cast through the ${channel} channel")
    def check_stored(self, count, channel):
        """The product stores the token's channel with each accepted ballot: OVCS in the ballot
        box (`ballot_box_ballot.voting_channel`, electoral-log adapters/ballot_box.rs:139-148, filled
        by windmill insert_cast_vote.rs:1210-1222), release 10.1 in the cast vote's annotations
        (windmill postgres/cast_vote.rs:138-147). Read through BatteryElection's voters per channel
        (OVCS getElectionStats, release 10.1 the administrator's cast votes: distinct voters by the
        channel of their latest ballot); each telephone voter casts once here, so it counts
        ballots. The tally then checks each call's choice."""
        election = self.election
        # The telephone voters sign in with a PIN, not the battery census's username-as-password
        # (journeys/voting.py:50-57), so stored_ballots() (each battery voter's own view) cannot
        # see their ballots; the administrator's per-channel count does, one voter per ballot here.
        channels = stored_channels(election.voters_by_channel(election.election))
        expected = [channel] * int(count)
        if channels != expected:
            raise AssertionError(f"The event stores ballots through {channels}, expected {expected}")
        logger.info(f"The event stores {count} ballot(s), each cast through the {channel} channel.")


def stored_channels(voters_by_channel):
    """One channel name per counted voter, sorted: {"TELEPHONE": 2} reads ["TELEPHONE", "TELEPHONE"].
    A ballot that names no channel (release 10.1 annotations without voting_channel) reads "None"."""
    return sorted(str(name) for name, count in voters_by_channel.items() for _ in range(int(count)))


def json_text(value):
    import json

    return json.dumps(value, indent=1)
