# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Areas, paper tally sheets, ceremonies and per-area results on the isolated stack.

Extends the shared battery keywords (../common/BatteryElection.py) with what the
tally cases need: named areas, optionally inside a parent area, a census that
places each voter in an area, ranked ballots, tally sheets entered and reviewed
through `step-cli step tally-sheet`, the tally session's recorded configuration,
and the stored results of each area. Expected figures live in the .robot files.

The same file serves both product lines (common/product.py). It branches on product()
where they differ: the key ceremony status (OVCS native trustees record the joint key's
hash, release 10.1 Braid trustees the joint public key itself, and publication puts that
key in the ballot style instead of naming the ceremony) and the tally session
configuration (release 10.1 has no batch anonymity policy).
"""

import copy
import csv
import json
import re
import subprocess
import uuid

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection, Outcome
from scripts.e2e.robot.battery.common.product import is_ovcs
from scripts.e2e.robot.battery.tally import tally_background, tally_oracles

CANDIDATES = ("Alice", "Bob", "Carol")
CHANNELS = ("PAPER", "POSTAL", "IN_PERSON")
ERROR_LINE = re.compile(r"^Error!.*$", re.MULTILINE)
PLAIN_TEXT_REFUSAL = "not a valid json response from webhook"
# Tally session configuration fields only OVCS records (P5 batch anonymity). Release 10.1
# has no such policy, so its recorded configuration must carry none of them.
OVCS_ONLY_CONFIGURATION = ("batch_anonymity_policy",)
SHARED_STATE = ("event", "elections", "contest", "names", "area_ids", "area_names", "voters", "tag", "document", "overlay")
_SHARED = {}
_SHARED_FAILURES = {}


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(f"{description}: expected {expected!r}, got {actual!r}")


def _counts(pairs):
    if isinstance(pairs, str):
        pairs = dict(item.strip().rsplit(" ", 1) for item in pairs.split(","))
    return {name: int(value) for name, value in pairs.items()}


@library(scope="TEST")
class TallyStack(BatteryElection):
    def __init__(self):
        super().__init__()
        self.area_names = {}
        self.voter_areas = []
        self.vote_weights = {}
        self.delegations = {}
        self.sheets = {}
        self.session = None

    # Fixture authoring

    @keyword("a synthetic mayoral election counted by ${algorithm}")
    def mayoral_election(self, algorithm):
        """The shared fixture with its single area replaced by the case's areas."""
        self.new_event(0)
        self.set_fixture_setting("contest", "counting_algorithm", algorithm)
        if algorithm == "instant-runoff":
            self.set_fixture_setting("contest", "voting_type", "preferential")
            self.set_fixture_setting("contest", "max_votes", "3")
        self.area_template = self.document["areas"][0]
        self.document["areas"] = []
        self.document["area_contests"] = []

    def _add_area(self, name, parent=None):
        area = copy.deepcopy(self.area_template)
        area.update(
            id=str(uuid.uuid4()), name=name, description=f"{name} ward",
            parent_id=self.area_names[parent] if parent else None,
        )  # fmt: skip
        self.document["areas"].append(area)
        (contest,) = self.document["contests"]
        self.document["area_contests"].append(
            dict(id=str(uuid.uuid4()), area_id=area["id"], contest_id=contest["id"])
        )
        self.area_names[name] = area["id"]
        self.overlay.append(("area", "name", name))

    @keyword("the areas North and South stand side by side")
    def flat_areas(self):
        self._add_area("North")
        self._add_area("South")

    @keyword("the areas North and South are children of Region")
    def nested_areas(self):
        """Region is linked to the contest as well; the stack stores only its own result, without the roll-up."""
        self._add_area("Region")
        self._add_area("North", "Region")
        self._add_area("South", "Region")

    def fixture_area(self, name):
        (area,) = [a for a in self.document["areas"] if a["name"] == name]
        return area

    @keyword('the area ${name} setting "${path}" is ${value}')
    def area_setting(self, name, path, value):
        from scripts.e2e.robot.battery.common import settings

        value = settings.literal(value)
        settings.write(self.fixture_area(name), path, value)
        self.overlay.append((f"area {name}", path, value))

    @keyword("${area} carries the area weight ${weight}")
    def area_weight(self, area, weight):
        """Areas-weighted voting with this area's `annotations.weight`."""
        self.set_fixture_setting(
            "event", "presentation.weighted_voting_policy", "areas-weighted-voting"
        )
        self.area_setting(area, "annotations", json.dumps({"weight": int(weight)}))

    @keyword("the voters of ${area} prefer")
    def voters_prefer(self, area, *preferences):
        """One preference order per voter, written `Carol>Bob`; voters are numbered in order."""
        for preference in preferences:
            self.voter_areas.append((area, [n.strip() for n in preference.split(">")]))
        self.electorate = len(self.voter_areas)

    @keyword("the voters of ${area} carry the vote weight ${weight}")
    def voters_weight(self, area, weight):
        """Voter-weighted voting: the census gives each voter of the area this `vote-weight`
        (packages/windmill/src/services/import/import_users.rs:322-323); others weigh 1."""
        self.set_fixture_setting(
            "event", "presentation.weighted_voting_policy", "voters-weighted-voting"
        )
        self.vote_weights[area] = int(weight)
        self.overlay.append((f"voters of {area}", "vote-weight", int(weight)))

    @keyword("one additional voter in ${area} delegates to voter ${number} and does not vote")
    def add_delegator(self, area, number):
        self.voter_areas.append((area, None))
        self.electorate = len(self.voter_areas)
        self.delegations[self.electorate] = int(number)

    # Seeded background

    @keyword("North and South carry the seeded background")
    def seeded_background(self):
        from robot.libraries.BuiltIn import BuiltIn

        seed = int(BuiltIn().get_variable_value(
            "${" + tally_background.SEED_VARIABLE + "}", tally_background.DEFAULT_SEED
        ))  # fmt: skip
        self.background = tally_background.background(seed)
        if self.background.get("presentation.allow_early_voting") == "allow_early_voting":
            self.set_fixture_setting("event", "voting_channels.early_voting", "true")
        for area in ("North", "South"):
            for path, value in self.background.items():
                if value is not None:
                    self.area_setting(area, path, value)
        logger.info(
            f"Background seed {seed}: {tally_background.describe(self.background)}\n"
            f"Replay: {tally_background.replay_command(seed)}"
        )

    @keyword("the stored areas keep the seeded background")
    def stored_background(self):
        from scripts.e2e.robot.battery.common import settings

        rows = self.stored_rows("area", "name type description labels annotations presentation")
        for area in ("North", "South"):
            (row,) = [r for r in rows if r["name"] == area]
            for path, value in self.background.items():
                _equal(settings.read(row, path), settings.literal(value),
                       f"Stored {path} of {area}")  # fmt: skip

    # Events shared by read-only cases of one suite

    def _author_shared(self, name):
        self.mayoral_election("plurality-at-large")
        if name == "authored areas":
            self.flat_areas()
            self.area_setting("North", "type", "ward")
            self.area_setting("North", "labels", '{"district": "north"}')
            self.area_setting("North", "annotations", '{"weight": 3, "tally_operation": "process-ballots-all"}')
            self.area_setting("South", "annotations", '{"tally_operation": "skip-candidate-results"}')
            self.set_fixture_setting("event", "voting_channels.early_voting", "true")
            self.area_setting("North", "presentation.allow_early_voting", "allow_early_voting")
            self.area_setting("South", "presentation.allow_early_voting", "no_early_voting")
            self.set_fixture_setting("contest", "presentation.over_vote_policy", "not-allowed-with-msg-and-disable")
        elif name == "nested areas":
            self.nested_areas()
        elif name == "over-votes allowed":
            self.flat_areas()
            self.set_fixture_setting("contest", "presentation.over_vote_policy", "allowed")
        elif name == "receipts signed by the ballot box":
            self.flat_areas()
            self.set_fixture_setting("event", "presentation.receipts.policy", "signed-by-ballot-box")
        else:
            raise ValueError(f"No shared event named {name!r}")
        return name != "nested areas"

    @keyword('the shared "${name}" event')
    def shared_event(self, name):
        """Import (and, where the cases read a ballot style, publish) one event per configuration and
        suite run; read-only cases reuse it. Every case still runs on its own: the first to ask imports it."""
        if name in _SHARED_FAILURES:
            raise AssertionError(f"The shared {name!r} event could not be prepared: {_SHARED_FAILURES[name]}")
        if name not in _SHARED:
            try:
                publish = self._author_shared(name)
                self.import_event()
                if publish:
                    self.key_ceremony()
                    self.publish()
            except Exception as error:
                _SHARED_FAILURES[name] = f"{type(error).__name__}: {str(error)[:300]}"
                raise
            _SHARED[name] = {key: getattr(self, key) for key in SHARED_STATE}
            logger.info(f"Prepared the shared {name!r} event:\n" + self.overlay_text())
        else:
            self._runtime()
            for key, value in _SHARED[name].items():
                setattr(self, key, value)
            logger.info(f"Reusing the shared {name!r} event:\n" + self.overlay_text())

    # Import with an area-by-area census

    @keyword("the administrator imports the election event")
    def import_event(self):
        if self.delegations:
            tally_oracles.declare_profile_attribute(
                self.document["keycloak_event_realm"], tally_oracles.DELEGATE_COLUMN
            )
        if self.vote_weights:
            tally_oracles.declare_profile_attribute(
                self.document["keycloak_event_realm"], tally_oracles.VOTE_WEIGHT_COLUMN
            )
        status, output = self._import()
        if status != 0 or ERROR_LINE.search(output):
            raise AssertionError(f"The import was refused:\n{output[-1500:]}")
        self.event = self.client.StepCli.last_id(output)
        self.voting_portal = self.voting.Portal(self.event, self.cli)
        self.elections = self.stored_rows("election", "id external_id")
        (election,) = self.elections
        (contest,) = self.stored_rows("contest", "id")
        self.contest = contest["id"]
        candidates = self.stored_rows("candidate", "id presentation")
        from scripts.e2e.robot.battery.common import settings

        self.names = {row["id"]: settings.english_name(row) for row in candidates}
        stored_areas = self.stored_rows("area", "id name")
        self.area_ids = {row["name"]: row["id"] for row in stored_areas}
        _equal(sorted(self.area_ids), sorted(self.area_names), "Imported areas")
        self.voters = []
        if self.voter_areas:
            self._import_census(election["external_id"])

    def _import_census(self, election_external_id):
        path = self.cli.directory / "census.csv"
        header, rows = tally_oracles.census_rows(
            self.tag, self.voter_areas, election_external_id, self.vote_weights, self.delegations
        )
        with path.open("w", newline="") as handle:
            writer = csv.writer(handle)
            writer.writerow(header)
            writer.writerows(rows)
        self.voters = [row[0] for row in rows]
        self.step("import-voters", "--election-event-id", self.event,
                  "--file-path", str(path), "--is-local")  # fmt: skip
        weights = f" with vote weights {self.vote_weights}" if self.vote_weights else ""
        logger.info(f"Imported {len(self.voters)} synthetic voters into their areas{weights}.")

    # Voting

    @keyword("every voter casts their preference")
    def cast_preferences(self):
        ranked = self.stored("contest", "counting_algorithm") == "instant-runoff"
        for number, (_, preference) in enumerate(self.voter_areas, start=1):
            if preference is None:
                continue
            marks = preference if ranked else preference[:1]
            outcome = self._cast_ranked(number, marks)
            if not outcome.accepted:
                raise AssertionError(outcome.describe())
        logger.info(f"{len(self.voter_areas) - len(self.delegations)} voters cast their ballots.")

    def _cast_ranked(self, number, marks):
        files, _ = self.voter_files(number)
        mine = [file for file in files if file["election_id"] == self.election]
        if len(mine) != 1:
            raise AssertionError(f"Voter {number} sees {len(mine)} published ballots")
        style, _ = self.voting_portal.ballot_style(mine[0])
        (contest,) = style["contests"]
        names = {c["id"]: self.voting.candidate_name(c) for c in contest["candidates"]}
        choices = [dict(
            contest_id=contest["id"], is_explicit_invalid=False, is_decline_to_vote=False,
            is_blank_ballot=False, invalid_errors=[], invalid_alerts=[],
            choices=[dict(id=cid, selected=marks.index(name) if name in marks else -1,
                          write_in_text=None) for cid, name in names.items()],
        )]  # fmt: skip
        style_path = self.cli.directory / "style.json"
        choices_path = self.cli.directory / "choices.json"
        style_path.write_text(json.dumps(style))
        choices_path.write_text(json.dumps(choices))
        result = subprocess.run(
            [str(self.cli.binary), "load", "encrypt", str(style_path), str(choices_path), "1"],
            capture_output=True, text=True, timeout=300, check=False,
            env={**self.client.ENV, "HOME": str(self.cli.directory)},
        )  # fmt: skip
        if result.returncode != 0:
            raise AssertionError(f"Encrypting voter {number}'s ballot failed:\n{result.stderr[-800:]}")
        ballot = self._final_record(result.stdout, number)
        receipt, errors = self.voting_portal.cast(self.tokens[int(number)], ballot)
        if errors or not receipt:
            return Outcome(f"Voter {number}'s ballot", False, "", json.dumps(errors)[:300])
        return Outcome(f"Voter {number}'s ballot", True)

    @staticmethod
    def _final_record(stdout, number):
        """step-cli load encrypt has no output file; its ballot is the last line it prints."""
        lines = stdout.strip().splitlines()
        try:
            ballot = json.loads(lines[-1]) if lines else None
        except json.JSONDecodeError:
            ballot = None
        if not isinstance(ballot, dict):
            raise AssertionError(f"Encrypting voter {number}'s ballot printed no ballot record")
        return ballot

    # Tally sheets

    def _sheet_content(self, area, votes):
        total = sum(votes.values())
        by_name = {name: cid for cid, name in self.names.items()}
        return dict(
            area_id=self.area_ids[area], contest_id=self.contest, total_votes=total,
            total_valid_votes=total,
            invalid_votes=dict(total_invalid=0, implicit_invalid=0, explicit_invalid=0),
            total_blank_votes=0, census=total,
            candidate_results={by_name[n]: dict(candidate_id=by_name[n], total_votes=v)
                               for n, v in votes.items()},
        )  # fmt: skip

    def _enter_sheet(self, label, area, channel, content):
        path = self.cli.directory / f"sheet-{label}.json"
        path.write_text(json.dumps(content))
        before = {row["id"] for row in self.stored_sheets()}
        status, output = self.step(
            "tally-sheet", "create", "--election-event-id", self.event,
            "--area-id", self.area_ids[area], "--contest-id", self.contest,
            "--channel", channel, "--content-file", str(path), check=False,
        )  # fmt: skip
        failure = ERROR_LINE.search(output)
        if status != 0 or failure:
            self.last_outcome = Outcome(f"Tally sheet {label}", False, "", output[-600:])
            return None
        (new,) = [row for row in self.stored_sheets() if row["id"] not in before]
        self.sheets[label] = new["id"]
        self.last_outcome = Outcome(f"Tally sheet {label}", True)
        return new["id"]

    @keyword("the contest and its candidates carry external ids for paper count imports")
    def import_external_ids(self):
        """The import resolves a contest and its candidates by external id
        (packages/windmill/src/services/tally_sheet_import/application.rs:734-830)."""
        from scripts.e2e.robot.battery.common import settings

        (contest,) = self.document["contests"]
        contest["external_id"] = "mayor"
        for candidate in self.document["candidates"]:
            candidate["external_id"] = settings.english_name(candidate).lower()
        self.overlay.append(("contest and candidates", "external_id", "mayor; alice, bob, carol"))

    @keyword("a clerk previews a ${channel} paper count import for ${area} of ${ballots} ballots marking")
    def preview_import(self, channel, area, ballots, **marks):
        """`step-cli step tally-sheet import-preview` of a canonical CSV count; the preview is kept."""
        path = self.cli.directory / "paper-count.csv"
        path.write_text(tally_oracles.import_csv(
            channel, area, "mayor", {name.lower(): int(v) for name, v in marks.items()}, int(ballots)
        ))  # fmt: skip
        _, output = self.step(
            "tally-sheet", "import-preview", "--election-event-id", self.event, "--file-path", str(path),
            "--source-format", "CANONICAL_CSV", "--selected-channel", channel, "--is-local",
        )  # fmt: skip
        self.preview = tally_oracles.preview_from_output(output)
        logger.info(f"Import preview: {json.dumps(self.preview, sort_keys=True)[:3000]}")

    @keyword("a clerk submits that PAPER count as a new import")
    def submit_import(self):
        path = self.cli.directory / "paper-count.csv"
        _, output = self.step(
            "tally-sheet", "import-create", "--election-event-id", self.event, "--file-path", str(path),
            "--source-format", "CANONICAL_CSV", "--selected-channel", "PAPER", "--is-local",
        )  # fmt: skip
        self.import_id = tally_oracles.json_after(output, "Success! Created tally sheet import:")["id"]
        if not self.import_id:
            raise AssertionError("Creating a tally sheet import returned no identifier")

    @keyword("a supervisor approves the imported count")
    def approve_import(self):
        _, output = self.step(
            "tally-sheet", "import-review", "--election-event-id", self.event,
            "--import-id", self.import_id, "--decision", "APPROVE",
        )  # fmt: skip
        reviewed = tally_oracles.json_after(output, "Success! Reviewed tally sheet import:")
        _equal(reviewed["id"], self.import_id, "Reviewed paper count import")

    @keyword("the approved sheet for ${area} should belong to that import")
    def approved_import(self, area):
        (sheet,) = self.stored_sheets()
        _equal(sheet["import_id"], self.import_id, "Source of the approved sheet")
        _equal(sheet["area_id"], self.area_ids[area], "Approved sheet area")
        _equal(sheet["contest_id"], self.contest, "Approved sheet contest")
        _equal(sheet["channel"], "PAPER", "Approved sheet channel")
        _equal(sheet["status"], "APPROVED", "Approving the import approves its sheet")

    @keyword("the import preview accepts the count for ${area}")
    def preview_accepts(self, area):
        _equal(self.preview.get("validation_errors"), [], "Import preview validation errors")
        found = [(item["area_id"], item["area_name"], item["contest_id"], item["channel"])
                 for item in self.preview.get("items") or []]  # fmt: skip
        _equal([f[:3] for f in found], [(self.area_ids[area], area, self.contest)], "Import preview items")

    @keyword('the import preview refuses the count with ${code} mentioning "${text}"')
    def preview_refuses(self, code, text):
        errors = self.preview.get("validation_errors") or []
        matching = [e for e in errors if e.get("code") == code and text in (e.get("message") or "")]
        if not matching:
            raise AssertionError(f"Expected a {code} error mentioning {text!r}; got {errors!r}")
        logger.info(f"Import preview refused: {matching[0]['message']}")

    def stored_sheets(self):
        return self.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_tally_sheet(where: {election_event_id: {_eq: $event}},
                order_by: {created_at: asc}) {
                id area_id contest_id channel status version content import_id
                reviewed_at reviewed_by_user_id deleted_at
              }
            }""",
            {"event": self.event},
        )["rows"]

    @keyword("a clerk enters the ${label} ${channel} tally sheet for ${area} counting")
    def enter_sheet(self, label, channel, area, **votes):
        if self._enter_sheet(label, area, channel, self._sheet_content(area, _counts(votes))) is None:
            raise AssertionError(self.last_outcome.describe())

    @keyword("a clerk tries to enter a ${channel} tally sheet for ${area} with ${total} votes and a census of ${census}")
    def enter_inconsistent_sheet(self, channel, area, total, census):
        content = self._sheet_content(area, {"Alice": int(total)})
        content["census"] = int(census)
        self._enter_sheet("inconsistent", area, channel, content)

    def _review(self, label, status):
        _, output = self.step(
            "tally-sheet", "review", "--election-event-id", self.event,
            "--tally-sheet-id", self.sheets[label], "--status", status, check=False,
        )  # fmt: skip
        failure = ERROR_LINE.search(output)
        self.last_outcome = Outcome(
            f"Review of tally sheet {label}", failure is None, "", failure.group(0) if failure else ""
        )

    @keyword("a supervisor ${decision} the ${label} tally sheet")
    def review_sheet(self, decision, label):
        status = {"approves": "APPROVED", "disapproves": "DISAPPROVED"}[decision]
        self._review(label, status)
        if not self.last_outcome.accepted:
            raise AssertionError(self.last_outcome.describe())

    @keyword("a supervisor tries to approve the ${label} tally sheet again")
    def review_again(self, label):
        self._review(label, "APPROVED")

    @keyword("the stored ${label} tally sheet has")
    def stored_sheet(self, label, **expected):
        (row,) = [r for r in self.stored_sheets() if r["id"] == self.sheets[label]]
        actual = {
            "status": row["status"], "version": str(row["version"]),
            "channel": row["channel"], "area": self._area_name(row["area_id"]),
            "contest is the mayoral contest": str(row["contest_id"] == self.contest),
            "reviewed": str(row["reviewed_at"] is not None),
            "withdrawn": str(row["deleted_at"] is not None),
            "import": str(row["import_id"]),
        }  # fmt: skip
        _equal({k: actual[k] for k in expected}, expected, f"Stored tally sheet {label}")
        logger.info(f"Stored tally sheet {label}: {actual}")

    @keyword("the stored ${label} tally sheet content counts")
    def stored_sheet_content(self, label, **votes):
        (row,) = [r for r in self.stored_sheets() if r["id"] == self.sheets[label]]
        stored = {self.names[c["candidate_id"]]: c["total_votes"]
                  for c in row["content"]["candidate_results"].values()}  # fmt: skip
        _equal(stored, _counts(votes), f"Stored content of tally sheet {label}")

    def _area_name(self, area_id):
        return {v: k for k, v in self.area_ids.items()}.get(area_id, area_id)

    @keyword("the last request should be refused mentioning \"${text}\"")
    def refused_mentioning(self, text):
        outcome = self.last_outcome
        if outcome is None or outcome.accepted or text not in outcome.message:
            raise AssertionError(
                f"Expected a refusal mentioning {text!r}; "
                f"{outcome.describe() if outcome else 'nothing was requested'}"
            )
        logger.info(outcome.describe())

    @keyword('step-cli should report "${text}" from a refusal answered in plain text')
    def refused_in_plain_text(self, text):
        """harvest answers these refusals in plain text (packages/harvest/src/routes/tally_sheets.rs:166-171,
        320-337; packages/harvest/src/routes/keys_ceremony.rs:606-616). Hasura (graphql-engine v2.33.1,
        .devcontainer/docker-compose-base.yml:402) turns a handler answer that is not JSON into the GraphQL
        error "not a valid json response from webhook", which step-cli prints after its own failure line.
        A transport failure never reaches the handler and carries no such marker. The reason itself is
        not exposed, so each case also asserts the stored state the refusal leaves."""
        self.refused_mentioning(text)
        self.refused_mentioning(PLAIN_TEXT_REFUSAL)

    @keyword("no tally sheet is stored for the event")
    def no_sheets(self):
        _equal(len(self.stored_sheets()), 0, "Stored tally sheets")

    # Tally

    def _start_tally(self, configuration=None):
        """Under the event's seal policy the tally waits for every box's seal first, as the shared
        keyword does (BatteryElection.wait_for_ballot_box_seals)."""
        self.wait_for_ballot_box_seals()
        if configuration is None:
            status, output = self.step(
                "start-tally", "--election-event-id", self.event, "--tally-type",
                "ELECTORAL_RESULTS", check=False,
            )  # fmt: skip
            failure = ERROR_LINE.search(output)
            if status != 0 or failure:
                self.last_outcome = Outcome("Starting the tally", False, "", output[-800:])
                return None
            self.session = self.client.StepCli.last_id(output)
        else:
            result = self._admin_user().execute(
                """mutation ($event: uuid!, $elections: [uuid!]!, $configuration: jsonb) {
                  create_tally_ceremony(election_event_id: $event, election_ids: $elections,
                    configuration: $configuration, tally_type: "ELECTORAL_RESULTS") { tally_session_id }
                }""",
                {"event": self.event, "elections": [self.election], "configuration": configuration},
            )  # fmt: skip
            if result.get("errors"):
                self.last_outcome = Outcome("Starting the tally", False, "", json.dumps(result["errors"]))
                return None
            self.session = result["data"]["create_tally_ceremony"]["tally_session_id"]
        self.last_outcome = Outcome("Starting the tally", True)
        return self.session

    def _admin_user(self):
        """The tenant administrator's own token, as step-cli obtains it."""
        env = self.client.ENV
        tokens = self.client.Keycloak().password_grant(
            self.client.TENANT_REALM, "api-key-client", env["ADMIN_USERNAME"],
            env["ADMIN_PASSWORD"], env["API_KEY_CLIENT_SECRET"],
        )  # fmt: skip
        return self.client.Hasura(token=tokens["access_token"])

    @keyword("the administrator closes voting and completes the tally")
    def close_and_tally(self):
        if self.election_statuses().get("voting_status") != "CLOSED":
            self.set_event_voting("CLOSED")
        if self._start_tally() is None:
            raise AssertionError(self.last_outcome.describe())
        self._finish_tally()

    def _finish_tally(self):
        self.completed("sequent_backend_tally_session", self.session, "Electoral results tally", 900)
        (execution,) = self.admin.query(
            """query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session},
                results_event_id: {_is_null: false}}, order_by: {current_message_id: desc}, limit: 1) { results_event_id }
            }""",
            {"session": self.session},
        )["rows"]
        self.results = self.admin.query(
            """query ($result: uuid!, $contest: uuid!) {
              contests: sequent_backend_results_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                total_votes total_valid_votes counting_algorithm
              }
              candidates: sequent_backend_results_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                candidate_id cast_votes winning_position
              }
              areas: sequent_backend_results_area_contest_candidate(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                area_id candidate_id cast_votes
              }
              area_contests: sequent_backend_results_area_contest(where: {results_event_id: {_eq: $result}, contest_id: {_eq: $contest}}) {
                area_id total_valid_votes
              }
            }""",
            {"result": execution["results_event_id"], "contest": self.contest},
        )

    @keyword("the administrator closes voting and starts the tally")
    def close_and_start_tally(self):
        if self.election_statuses().get("voting_status") != "CLOSED":
            self.set_event_voting("CLOSED")
        if self._start_tally() is None:
            raise AssertionError(self.last_outcome.describe())

    def _executions(self):
        return self.admin.query(
            """query ($session: uuid!) {
              rows: sequent_backend_tally_session_execution(where: {tally_session_id: {_eq: $session}},
                order_by: {current_message_id: desc}) { status results_event_id }
            }""",
            {"session": self.session},
        )["rows"]

    @keyword("the tally is held refusing the ballots of ${area} from ${voters} voters")
    def tally_held(self, area, voters):
        """Under the refuse batch anonymity policy an area whose batch holds fewer than five voters
        is refused before any ballot is posted (packages/windmill/src/services/ceremonies/
        batch_anonymity.rs:59-62,114-140; tally_boards.rs:893-915). The error is logged on a new
        execution of the session (packages/windmill/src/services/ceremonies/tally_session_error.rs:
        52-90) and the session is not failed, so the case waits for that log line."""
        texts = tally_oracles.batch_anonymity_refusal(int(voters))
        area_id = self.area_ids[area]

        def refused():
            logs = [line for row in self._executions() for line in (row["status"] or {}).get("logs") or []]
            return tally_oracles.log_refuses_area(logs, area_id, texts)

        try:
            self.client.wait_until(f"the refusal of {area}'s ballots", refused, timeout=900, interval=5)
        except TimeoutError as error:
            raise AssertionError(f"No execution log refused {area}'s ballots: {error}") from error
        logger.info(f"The tally session logged the refusal of {area}'s ballots: {texts[1]}.")

    @keyword('the tally is held with a log mentioning "${text}"')
    def tally_held_mentioning(self, text):
        """A tally error is logged on a new execution of the session, which is not failed
        (packages/windmill/src/services/ceremonies/tally_session_error.rs:52-90)."""

        def logged():
            logs = [line for row in self._executions() for line in (row["status"] or {}).get("logs") or []]
            return any(text in (line.get("log_text") or "") for line in logs)

        try:
            self.client.wait_until(f"a tally log mentioning {text!r}", logged, timeout=900, interval=5)
        except TimeoutError as error:
            raise AssertionError(f"No execution log mentions {text!r}: {error}") from error
        logger.info(f"The tally session logged: {text}")

    @keyword("the tally stores no results")
    def no_results(self):
        stored = [row["results_event_id"] for row in self._executions() if row["results_event_id"]]
        _equal(stored, [], "Results events of the tally session")
        (row,) = self.admin.query(
            "query ($id: uuid!) { rows: sequent_backend_tally_session(where: {id: {_eq: $id}}) { execution_status } }",
            {"id": self.session},
        )["rows"]
        if row["execution_status"] == "SUCCESS":
            raise AssertionError("The held tally session reports SUCCESS")

    @keyword("the administrator tries to start the tally")
    def try_start_tally(self):
        if self.election_statuses().get("voting_status") != "CLOSED":
            self.set_event_voting("CLOSED")
        self._start_tally()

    @keyword("the administrator starts the tally with the configuration")
    def start_with_configuration(self, **configuration):
        if self.election_statuses().get("voting_status") != "CLOSED":
            self.set_event_voting("CLOSED")
        if self._start_tally(configuration) is None:
            raise AssertionError(self.last_outcome.describe())

    @keyword("the tally should be refused mentioning \"${text}\"")
    def tally_refused(self, text):
        self.refused_mentioning(text)

    @keyword("the recorded tally configuration has")
    def recorded_configuration(self, **expected):
        """Read back the configuration snapshot stored on the tally session."""
        from scripts.e2e.robot.battery.common import settings

        (row,) = self.admin.query(
            "query ($id: uuid!) { rows: sequent_backend_tally_session(where: {id: {_eq: $id}}) { configuration } }",
            {"id": self.session},
        )["rows"]
        configuration = row["configuration"] or {}
        logger.info(f"Recorded tally configuration: {json.dumps(configuration, sort_keys=True)}")
        actual = {key: configuration.get(key) for key in expected}
        wanted = {k: settings.literal(v) for k, v in expected.items()}
        if not is_ovcs():
            absent = sorted(key for key in wanted if key in OVCS_ONLY_CONFIGURATION)
            for key in absent:
                wanted[key] = None
            if absent:
                logger.info(f"Release 10.1 has no {', '.join(absent)}: the configuration must carry none.")
        _equal(actual, wanted, "Recorded tally configuration")

    # Stored results

    @keyword("the stored contest totals read ${text}")
    def contest_totals(self, text):
        totals = {self.names[r["candidate_id"]]: r["cast_votes"] for r in self.results["candidates"]}
        _equal(totals, _counts(text), "Stored contest totals")

    @keyword("the stored winner is ${name}")
    def winner(self, name):
        first = [self.names[r["candidate_id"]] for r in self.results["candidates"]
                 if r["winning_position"] == 1]  # fmt: skip
        _equal(first, [name], "Stored winner")

    def _area_rows(self, area):
        rows = [r for r in self.results["areas"] if r["area_id"] == self.area_ids[area]]
        found = {}
        for row in rows:
            found.setdefault(self.names[row["candidate_id"]], []).append(row["cast_votes"])
        logger.info(f"Stored result rows for {area}: {found}")
        return found

    @keyword("the stored results of ${area} alone read ${text}")
    def area_totals(self, area, text):
        found = self._area_rows(area)
        _equal({n: v for n, (v,) in found.items()} if all(len(v) == 1 for v in found.values())
               else found, _counts(text), f"Stored results of {area}")  # fmt: skip

    @keyword("the stored results of ${area} list no candidate totals and count ${count} valid ballots")
    def area_without_totals(self, area, count):
        """An instant-runoff area skips its candidate results by default but still stores its own area
        result with the ballots it counted (packages/velvet/src/pipes/do_tally/counting_algorithm/
        instant_runoff.rs:716-719; packages/windmill/src/services/ceremonies/results.rs:122-145)."""
        _equal(self._area_rows(area), {}, f"Stored candidate results of {area}")
        stored = [r["total_valid_votes"] for r in self.results["area_contests"]
                  if r["area_id"] == self.area_ids[area]]  # fmt: skip
        _equal(stored, [int(count)], f"Valid ballots in the stored area result of {area}")

    @keyword("the stored results of ${area} list no candidate totals")
    def no_candidate_totals(self, area):
        _equal(self._area_rows(area), {}, f"Stored candidate results of {area}")

    @keyword("the stored area results come only from North and South")
    def only_leaf_results(self):
        stored = {self._area_name(row["area_id"]) for row in self.results["areas"]}
        _equal(sorted(stored - {"North", "South"}), [], "Areas other than North and South with stored results")

    # Key ceremonies

    @keyword("the administrator starts ${kind} key ceremony named \"${name}\" with threshold ${threshold}")
    def start_ceremony(self, kind, name, threshold):
        args = ["start-key-ceremony", "--election-event-id", self.event,
                "--threshold", str(threshold), "--name", name]  # fmt: skip
        if "automatic" in kind:
            args.append("--automatic")
        if "election" in kind:
            args += ["--election-id", self.election]
        status, output = self.step(*args, check=False)
        failure = ERROR_LINE.search(output)
        if status != 0 or failure:
            self.last_outcome = Outcome("Starting the key ceremony", False, "", output[-800:])
            return
        self.ceremony = self.client.StepCli.last_id(output)
        self.last_outcome = Outcome("Starting the key ceremony", True)

    @keyword("the event has ${count} stored key ceremonies")
    def ceremony_count(self, count):
        rows = self.admin.query(
            "query ($event: uuid!) { rows: sequent_backend_keys_ceremony(where: {election_event_id: {_eq: $event}}) { id } }",
            {"event": self.event},
        )["rows"]
        _equal(len(rows), int(count), "Stored key ceremonies")

    @keyword("the key ceremony should be started")
    def ceremony_started(self):
        if not self.last_outcome.accepted:
            raise AssertionError(self.last_outcome.describe())

    @keyword("the stored key ceremony has")
    def stored_ceremony(self, **expected):
        (row,) = self.admin.query(
            """query ($id: uuid!) { rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) {
              name threshold trustee_ids settings is_default permission_label } }""",
            {"id": self.ceremony},
        )["rows"]
        actual = {
            "name": row["name"], "threshold": str(row["threshold"]),
            "trustees": str(len(set(row["trustee_ids"]))),
            "policy": (row["settings"] or {}).get("policy"),
            "event-wide": str(row["is_default"]),
            "permission labels": json.dumps(row["permission_label"] or []),
        }  # fmt: skip
        _equal({k: actual[k] for k in expected}, expected, "Stored key ceremony")
        logger.info(f"Stored key ceremony: {actual}")

    @keyword("the key ceremony completes")
    def ceremony_completes(self):
        self.completed("sequent_backend_keys_ceremony", self.ceremony, "Key ceremony", 600)

    def _ceremony_row(self):
        (row,) = self.admin.query(
            """query ($id: uuid!) { rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) {
              trustee_ids execution_status status } }""",
            {"id": self.ceremony},
        )["rows"]
        return row

    @keyword("every trustee of the key ceremony derived the joint public key")
    def trustees_derived(self):
        """The ceremony's trustees (trustee_ids) are the ones whose status reached KEY_GENERATED or
        later (packages/sequent-core/src/types/ceremonies.rs:50-62), and the ceremony holds a joint
        public key: OVCS records its hash (`public_key_hash`); release 10.1, whose trustees are only
        WAITING before KEY_GENERATED, records the key itself (`public_key`)."""
        row = self._ceremony_row()
        names = {r["name"] for r in self.admin.query(
            "query ($ids: [uuid!]!) { rows: sequent_backend_trustee(where: {id: {_in: $ids}}) { name } }",
            {"ids": row["trustee_ids"]},
        )["rows"]}  # fmt: skip
        status = row["status"] or {}
        reached = {t["name"]: t["status"] for t in status.get("trustees") or []}
        _equal(sorted(reached), sorted(names), "Trustees in the ceremony status")
        early = {n: s for n, s in reached.items() if s in ("WAITING", "SHARES_POSTED", "HALTED")}
        _equal(early, {}, "Trustees that did not derive the joint public key")
        if not status.get("public_key_hash" if is_ovcs() else "public_key"):
            raise AssertionError("The key ceremony holds no joint public key")
        logger.info(f"Trustees of the ceremony: {reached}")

    @keyword("the trustees derive the joint public key of the manual key ceremony")
    def manual_keys_generated(self):
        def generated():
            row = self._ceremony_row()
            if row["execution_status"] in ("FAILED", "CANCELLED"):
                raise AssertionError(f"The manual key ceremony ended {row['execution_status']}")
            return (row["status"] or {}).get("public_key_hash")

        self.client.wait_until("the manual ceremony's joint public key", generated, timeout=600, interval=3)

    @keyword("the manual key ceremony waits for the trustees' custody proofs")
    def manual_waits(self):
        row = self._ceremony_row()
        _equal(row["execution_status"], "IN_PROGRESS", "Execution status of the manual key ceremony")

    @keyword("the ballot style published for ${area} encrypts to the started key ceremony")
    def style_uses_ceremony(self, area):
        """Publication encrypts to the key of the ceremony bound to the election
        (packages/sequent-core/src/ballot_style.rs:155-168; packages/windmill/src/services/
        ballot_styles/ballot_style.rs:135-136). The OVCS style names the ceremony; the release
        10.1 PublicKeyConfig has no ceremony id, and publication copies the joint public key from
        the status of the election's ceremony (windmill ballot_styles/ballot_style.rs:176-185),
        so there the style's key must be that ceremony's key."""
        (style,) = [s for s in self.published_styles() if s["area_id"] == self.area_ids[area]]
        if not is_ovcs():
            key = (self._ceremony_row()["status"] or {}).get("public_key")
            if not key:
                raise AssertionError("The started key ceremony holds no joint public key")
            _equal((style.get("public_key") or {}).get("public_key"), key,
                   f"Public key of the ballot published for {area}")  # fmt: skip
            return
        _equal((style.get("public_key") or {}).get("keys_ceremony_id"), self.ceremony,
               f"Key ceremony of the ballot published for {area}")  # fmt: skip

    @keyword("the administrator tries to publish the ballot")
    def try_publish(self):
        status, output = self.step("publish", "--election-event-id", self.event, check=False)
        failure = ERROR_LINE.search(output)
        self.last_outcome = Outcome("Publishing the ballot", status == 0 and not failure, "", output[-800:])

    @keyword("no ballot style is published")
    def nothing_published(self):
        _equal(self.published_styles(), [], "Published ballot styles")

    # Published ballot style of one area

    @keyword('the ballot style published for ${area} has "${path}" ${value}')
    def area_style(self, area, path, value):
        from scripts.e2e.robot.battery.common import settings

        styles = [s for s in self.published_styles() if s["area_id"] == self.area_ids[area]]
        if len(styles) != 1:
            raise AssertionError(f"Expected one published style for {area}, found {len(styles)}")
        actual = settings.read(styles[0], path)
        _equal(actual, settings.literal(value), f"Published {path} for {area}")
        logger.info(f"The ballot style published for {area} carries {path} = {settings.show(actual)}.")

    def _area_style(self, area):
        styles = [s for s in self.published_styles() if s["area_id"] == self.area_ids[area]]
        if len(styles) != 1:
            raise AssertionError(f"Expected one published style for {area}, found {len(styles)}")
        return styles[0]

    @keyword('the ballot style published for ${area} carries no "${path}"')
    def area_style_absent(self, area, path):
        """An optional style field skipped when it is None reads back absent."""
        from scripts.e2e.robot.battery.common import settings

        actual = settings.read(self._area_style(area), path)
        if actual is not settings.MISSING and actual is not None:
            raise AssertionError(f"Published {path} for {area}: expected none, got {settings.show(actual)}")
        logger.info(f"The ballot style published for {area} carries no {path}.")

    @keyword("the ballot styles published for ${first} and ${second} carry the same ballot box key")
    def same_ballot_box_key(self, first, second):
        """Each key is checked against its key id by the RFC 8410 oracle (tally_oracles.py), and
        both areas of the event must publish the one key of its ballot box."""
        keys = [self._area_style(area).get("ballot_box_key") for area in (first, second)]
        for key in keys:
            tally_oracles.check_ballot_box_key(key)
        _equal(keys[1], keys[0], f"Ballot box key published for {second} and {first}")
        logger.info(f"Both ballot styles carry ballot box key {keys[0]['key_id']}.")

    @keyword("get the stored mayoral contest id")
    def stored_contest_id(self):
        return self.contest

    @keyword("the stored area ${area} has")
    def stored_area(self, area, **expected):
        from scripts.e2e.robot.battery.common import settings

        (row,) = [r for r in self.stored_rows("area", "id name description type labels parent_id annotations presentation")
                  if r["name"] == area]  # fmt: skip
        actual = dict(row, parent=self._area_name(row["parent_id"]) if row["parent_id"] else None)
        _equal({k: actual[k] for k in expected}, {k: settings.literal(v) for k, v in expected.items()},
               f"Stored area {area}")  # fmt: skip

    @keyword("the stored contest links to the areas")
    def linked_areas(self, *names):
        rows = self.admin.query(
            """query ($event: uuid!) { rows: sequent_backend_area_contest(where: {election_event_id: {_eq: $event}}) {
              area_id contest_id } }""",
            {"event": self.event},
        )["rows"]
        linked = sorted(self._area_name(r["area_id"]) for r in rows if r["contest_id"] == self.contest)
        _equal(linked, sorted(names), "Areas linked to the contest")
