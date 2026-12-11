# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Areas, paper tally sheets, ceremonies and per-area results on the isolated stack.

Extends the shared battery keywords (../common/BatteryElection.py) with what the
tally cases need: named areas, optionally inside a parent area, a census that
places each voter in an area, ranked ballots, tally sheets entered and reviewed
through `step-cli step tally-sheet`, the tally session's recorded configuration,
and the stored results of each area. Expected figures live in the .robot files.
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
from scripts.e2e.robot.battery.tally import tally_background

CANDIDATES = ("Alice", "Bob", "Carol")
CHANNELS = ("PAPER", "POSTAL", "IN_PERSON")
ERROR_LINE = re.compile(r"^Error!.*$", re.MULTILINE)
PLAIN_TEXT_REFUSAL = "not a valid json response from webhook"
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
        self.sheets = {}
        self.session = None

    # Fixture authoring

    @keyword("a synthetic mayoral election counted by ${algorithm}")
    def mayoral_election(self, algorithm):
        """The shared fixture with its single area replaced by the case's areas."""
        self.new_event(0)
        self.set_fixture_setting("contest", "counting_algorithm", algorithm)
        if algorithm == "instant-runoff":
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

    # Seeded background

    @keyword("North and South carry the seeded background")
    def seeded_background(self):
        from robot.libraries.BuiltIn import BuiltIn

        seed = int(BuiltIn().get_variable_value(
            "${" + tally_background.SEED_VARIABLE + "}", tally_background.DEFAULT_SEED
        ))  # fmt: skip
        self.background = tally_background.background(seed)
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
            self.area_setting("North", "presentation.allow_early_voting", "allow_early_voting")
            self.area_setting("South", "presentation.allow_early_voting", "no_early_voting")
            self.set_fixture_setting("contest", "presentation.over_vote_policy", "not-allowed-with-msg-and-disable")
        elif name == "nested areas":
            self.nested_areas()
        elif name == "over-votes allowed":
            self.flat_areas()
            self.set_fixture_setting("contest", "presentation.over_vote_policy", "allowed")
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
        with path.open("w", newline="") as handle:
            writer = csv.writer(handle)
            writer.writerow(["username", "area_name", "email", "email_verified",
                             "password", "authorized-election-ids"])  # fmt: skip
            for number, (area, _) in enumerate(self.voter_areas, start=1):
                username = f"e2e-{self.tag}-a{number}"
                self.voters.append(username)
                writer.writerow([username, area, f"{username}@example.invalid", "true",
                                 username, election_external_id])  # fmt: skip
        self.step("import-voters", "--election-event-id", self.event,
                  "--file-path", str(path), "--is-local")  # fmt: skip
        logger.info(f"Imported {len(self.voters)} synthetic voters into their areas.")

    # Voting

    @keyword("every voter casts their preference")
    def cast_preferences(self):
        ranked = self.stored("contest", "counting_algorithm") == "instant-runoff"
        for number, (_, preference) in enumerate(self.voter_areas, start=1):
            marks = preference if ranked else preference[:1]
            outcome = self._cast_ranked(number, marks)
            if not outcome.accepted:
                raise AssertionError(outcome.describe())
        logger.info(f"{len(self.voter_areas)} voters cast their ballots.")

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
        """harvest answers these refusals in plain text (packages/harvest/src/routes/tally_sheets.rs:153-162,
        298-309; packages/harvest/src/routes/keys_ceremony.rs:262-336). Hasura (graphql-engine v2.33.1,
        .devcontainer/docker-compose-base.yml:213) turns a handler answer that is not JSON into the GraphQL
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
        _equal(actual, {k: settings.literal(v) for k, v in expected.items()},
               "Recorded tally configuration")  # fmt: skip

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
        instant_runoff.rs:704,713; packages/windmill/src/services/ceremonies/results.rs:121-145)."""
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
