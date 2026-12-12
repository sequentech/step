# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Count one contest with the release `velvet` binary, without a stack.

A case describes the contest, its areas, the voters' intentions and the paper
tally sheets in plain words. This library writes them in the layout windmill
hands to velvet (`windmill/src/services/ceremonies/velvet_tally.rs`), puts the
decoded ballots where velvet's decode pipe leaves them, runs
`velvet run main do-tally` (do-tally, then mark-winners) and reads the result
files velvet writes. It counts nothing itself: every expected figure lives in
the .robot file.
"""

import json
import os
import shutil
import subprocess
import tempfile
import uuid
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library

CANDIDATES = ("Alice", "Bob", "Carol")
ALGORITHMS = ("plurality-at-large", "instant-runoff")
CHANNELS = ("PAPER", "POSTAL", "IN_PERSON")
DECODED_BALLOTS = "decoded_ballots.json"
RESULT = "contest_result.json"
WINNERS = "winners.json"
TIMEOUT_SECONDS = 300
ROOT = Path(__file__).resolve().parents[5]


def velvet_binary():
    """VELVET_BIN, else the CI image's binary directory, else the shared local build."""
    candidates = [
        os.environ.get("VELVET_BIN"),
        Path(os.environ.get("STEP_E2E_BIN_DIR", "/opt/step-e2e/bin")) / "velvet",
        ROOT / ".cache/battery-target/debug/velvet",
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return Path(candidate)
    raise AssertionError(
        "No velvet binary: set VELVET_BIN or build it with "
        "`cargo build --locked -p velvet --bin velvet` from packages/"
    )


def _equal(actual, expected, description):
    if actual != expected:
        raise AssertionError(f"{description}: expected {expected!r}, got {actual!r}")


def _counts(pairs):
    """Candidate counts from `Alice=4` arguments or from the text `Alice 4, Bob 3`."""
    if isinstance(pairs, str):
        pairs = dict(item.strip().rsplit(" ", 1) for item in pairs.split(","))
    counts = {name: int(value) for name, value in pairs.items()}
    unknown = set(counts) - set(CANDIDATES)
    if unknown:
        raise ValueError(f"Unknown candidates {sorted(unknown)}")
    return counts


@library(scope="TEST")
class VelvetCount:
    def __init__(self):
        self.algorithm = None
        self.areas = {}
        self.ballots = {}
        self.sheets = []
        self.workdir = None
        self.outcome = None

    # The contest and its areas

    @keyword("a contest electing one of Alice, Bob and Carol by ${algorithm}")
    def contest(self, algorithm):
        if algorithm not in ALGORITHMS:
            raise ValueError(f"Counting algorithm must be one of {ALGORITHMS}")
        self.algorithm = algorithm
        self.ids = {
            name: str(uuid.uuid4())
            for name in ("tenant", "event", "election", "contest", *CANDIDATES)
        }

    def _area(self, name, parent=None):
        self.areas[name] = dict(
            id=str(uuid.uuid4()), parent=parent, weight=None, operation=None
        )

    @keyword("the areas North and South stand side by side")
    def flat_areas(self):
        self._area("North")
        self._area("South")

    @keyword("the areas North and South are children of Region")
    def nested_areas(self):
        """Region is linked to the contest too, so velvet can report its roll-up."""
        self._area("Region")
        self._area("North", "Region")
        self._area("South", "Region")

    @keyword("${area} carries the area weight ${weight}")
    def area_weight(self, area, weight):
        """`area.annotations.weight`, which publication copies into the area's ballot style."""
        self.areas[area]["weight"] = int(weight)

    @keyword("${area} uses the area tally operation ${operation}")
    def area_operation(self, area, operation):
        """`area.annotations.tally_operation`, copied into the area's ballot style."""
        self.areas[area]["operation"] = operation

    # Voters and paper

    @keyword("the voters of ${area} prefer")
    def voters_prefer(self, area, *preferences):
        """One preference order per voter, written `Carol>Bob`.

        Under plurality the voter marks their first preference only. Under
        instant runoff the voter ranks the whole order.
        """
        self.ballots.setdefault(area, []).extend(
            [name.strip() for name in preference.split(">")] for preference in preferences
        )

    @keyword("${area} has an approved ${channel} tally sheet counting")
    def approved_sheet(self, area, channel, **votes):
        """The approved sheet windmill hands to velvet (only approved, reviewed sheets reach the count)."""
        if channel not in CHANNELS:
            raise ValueError(f"Tally sheet channel must be one of {CHANNELS}")
        self.sheets.append(dict(area=area, channel=channel, votes=_counts(votes)))

    # Writing velvet's input

    def _candidate(self, name):
        return dict(
            id=self.ids[name], tenant_id=self.ids["tenant"],
            election_event_id=self.ids["event"], election_id=self.ids["election"],
            contest_id=self.ids["contest"], name=name, name_i18n=None,
            description=None, description_i18n=None, alias=None, alias_i18n=None,
            candidate_type=None, presentation=None, annotations=None,
        )  # fmt: skip

    def _contest(self):
        ranked = self.algorithm == "instant-runoff"
        return dict(
            id=self.ids["contest"], tenant_id=self.ids["tenant"],
            election_event_id=self.ids["event"], election_id=self.ids["election"],
            name="Mayor", name_i18n=None, description=None, description_i18n=None,
            alias=None, alias_i18n=None, max_votes=3 if ranked else 1, min_votes=0,
            winning_candidates_num=1, voting_type=None,
            counting_algorithm=self.algorithm, is_encrypted=True, is_acclaimed=False,
            candidates=[self._candidate(name) for name in CANDIDATES],
            presentation=None, created_at=None, annotations=None,
            tie_breaking_policy=None,
        )  # fmt: skip

    def _ballot_style(self, name, contest):
        area = self.areas[name]
        annotations = None
        if area["weight"] is not None or area["operation"] is not None:
            annotations = dict(weight=area["weight"], tally_operation=area["operation"])
        return dict(
            id=str(uuid.uuid4()), tenant_id=self.ids["tenant"],
            election_event_id=self.ids["event"], election_id=self.ids["election"],
            area_id=area["id"], contests=[contest], area_annotations=annotations,
        )  # fmt: skip

    def _decoded(self, preference):
        ranked = self.algorithm == "instant-runoff"
        marks = preference if ranked else preference[:1]
        unknown = set(marks) - set(CANDIDATES)
        if unknown:
            raise ValueError(f"Unknown candidates {sorted(unknown)} in {preference}")
        return dict(
            contest_id=self.ids["contest"], is_explicit_invalid=False,
            is_decline_to_vote=False, is_blank_ballot=False, invalid_errors=[],
            invalid_alerts=[],
            choices=[
                dict(
                    id=self.ids[name],
                    selected=marks.index(name) if name in marks else -1,
                    write_in_text=None,
                )
                for name in CANDIDATES
            ],
        )  # fmt: skip

    def _sheet_json(self, sheet):
        votes = sheet["votes"]
        total = sum(votes.values())
        area_id = self.areas[sheet["area"]]["id"]
        return dict(
            id=str(uuid.uuid4()), tenant_id=self.ids["tenant"],
            election_event_id=self.ids["event"], election_id=self.ids["election"],
            contest_id=self.ids["contest"], area_id=area_id, created_at=None,
            last_updated_at=None, labels=None, annotations=None,
            reviewed_at=None, reviewed_by_user_id=None,
            content=dict(
                area_id=area_id, contest_id=self.ids["contest"], total_votes=total,
                total_valid_votes=total,
                invalid_votes=dict(total_invalid=0, implicit_invalid=0, explicit_invalid=0),
                total_blank_votes=0, blank_ballots=None, census=total,
                candidate_results={
                    self.ids[name]: dict(candidate_id=self.ids[name], total_votes=count)
                    for name, count in votes.items()
                },
                annotations=None,
            ),
            channel=sheet["channel"], deleted_at=None, created_by_user_id="battery",
            status="APPROVED", version=1, import_id=None,
        )  # fmt: skip

    def _write_input(self):
        self.workdir = Path(tempfile.mkdtemp(prefix="battery-velvet-"))
        inputs, self.output = self.workdir / "input", self.workdir / "output"
        election = f"election__{self.ids['election']}"
        contest_dir = f"contest__{self.ids['contest']}"
        contest = self._contest()
        configs = inputs / "default/configs" / election
        (configs / contest_dir).mkdir(parents=True)
        (configs / contest_dir / "contest-config.json").write_text(json.dumps(contest))
        tree = []
        for name, area in self.areas.items():
            parent = self.areas[area["parent"]]["id"] if area["parent"] else None
            tree.append(
                dict(id=area["id"], tenant_id=self.ids["tenant"], annotations=None,
                     election_event_id=self.ids["event"], parent_id=parent)
            )  # fmt: skip
            ballots = [self._decoded(p) for p in self.ballots.get(name, [])]
            area_dir = configs / contest_dir / f"area__{area['id']}"
            area_dir.mkdir()
            (area_dir / "area-config.json").write_text(json.dumps(dict(
                id=area["id"], name=name, tenant_id=self.ids["tenant"],
                election_event_id=self.ids["event"], election_id=self.ids["election"],
                census=len(ballots), parent_id=parent, auditable_votes=0,
                votes_by_channel={"ONLINE": len(ballots)} if ballots else None,
            )))  # fmt: skip
            decoded = (
                self.output / "velvet-decode-ballots" / election / contest_dir
                / f"area__{area['id']}"
            )  # fmt: skip
            decoded.mkdir(parents=True)
            (decoded / DECODED_BALLOTS).write_text(json.dumps(ballots))
        (configs / "election-config.json").write_text(json.dumps(dict(
            id=self.ids["election"], name="City election", alias="City election",
            description="", annotations={}, election_event_annotations={},
            tenant_id=self.ids["tenant"], election_event_id=self.ids["event"],
            census=sum(len(b) for b in self.ballots.values()),
            total_votes=sum(len(b) for b in self.ballots.values()),
            ballot_styles=[self._ballot_style(name, contest) for name in self.areas],
            areas=tree, dates=None, presentation=None,
        )))  # fmt: skip
        for sheet in self.sheets:
            document = self._sheet_json(sheet)
            folder = (
                inputs / "default/tally_sheets" / election / contest_dir
                / f"area__{document['area_id']}" / f"tally_sheet__{document['id']}"
            )  # fmt: skip
            folder.mkdir(parents=True)
            (folder / "tally-sheet.json").write_text(json.dumps(document))
        config = dict(version="0.0.0", stages=dict(order=["main"], main=dict(pipeline=[
            dict(id="do-tally", pipe="DoTally", config=None),
            dict(id="mark-winners", pipe="MarkWinners", config=None),
        ])))  # fmt: skip
        self.config = self.workdir / "velvet-config.json"
        self.config.write_text(json.dumps(config))
        return inputs

    # Running the count

    def _run(self):
        inputs = self._write_input()
        command = [
            str(velvet_binary()), "run", "main", "do-tally", "--config", str(self.config),
            "--input-dir", str(inputs), "--output-dir", str(self.output),
        ]  # fmt: skip
        try:
            process = subprocess.run(
                command, capture_output=True, text=True, timeout=TIMEOUT_SECONDS,
                env={**os.environ, "NO_COLOR": "1"}, check=False,
            )  # fmt: skip
        except subprocess.TimeoutExpired as error:
            raise AssertionError(f"velvet did not finish in {TIMEOUT_SECONDS}s") from error
        self.outcome = (process.returncode, (process.stderr or "") + (process.stdout or ""))
        logger.info(f"velvet exited with status {process.returncode}.")
        return process.returncode

    @keyword("the count runs")
    def count_runs(self):
        status = self._run()
        if status != 0:
            raise AssertionError(
                f"velvet refused the count (exit {status}):\n{self.outcome[1][-1500:]}"
            )
        # velvet reports a missing input file and carries on with exit 0, so a
        # result file that is not there is a failure, not an empty count.
        self._read(self._contest_dir() / RESULT)

    @keyword('the count is refused with a message containing "${text}"')
    def count_refused(self, text):
        status = self._run()
        if status == 0:
            raise AssertionError("velvet accepted the count")
        if text not in self.outcome[1]:
            raise AssertionError(
                f"velvet failed (exit {status}) without {text!r}:\n{self.outcome[1][-1500:]}"
            )
        logger.info(f"velvet refused the count (exit {status}) mentioning {text!r}.")

    # Reading velvet's output

    def _contest_dir(self, pipe="velvet-do-tally"):
        return (
            self.output / pipe / f"election__{self.ids['election']}"
            / f"contest__{self.ids['contest']}"
        )  # fmt: skip

    def _area_dir(self, area, pipe="velvet-do-tally"):
        return self._contest_dir(pipe) / f"area__{self.areas[area]['id']}"

    @staticmethod
    def _read(path):
        if not path.is_file():
            raise AssertionError(f"velvet wrote no {path.name} at {path}")
        try:
            return json.loads(path.read_text())
        except json.JSONDecodeError as error:
            raise AssertionError(f"velvet wrote malformed JSON at {path}: {error}") from error

    @staticmethod
    def _totals(result):
        return {row["candidate"]["name"]: row["total_count"] for row in result["candidate_result"]}

    def _check_totals(self, result, expected, description):
        totals = self._totals(result)
        _equal(totals, _counts(expected), description)
        logger.info(f"{description}: " + ", ".join(f"{n} {v}" for n, v in totals.items()))

    @keyword("the contest totals are")
    def contest_totals(self, **expected):
        self._check_totals(self._read(self._contest_dir() / RESULT), expected, "Contest totals")

    @keyword("the results of ${area} alone are")
    def area_totals(self, area, **expected):
        self._check_totals(
            self._read(self._area_dir(area) / RESULT), expected, f"{area} totals"
        )

    @keyword("the results of ${area} list no candidate totals")
    def area_without_candidates(self, area):
        _equal(self._read(self._area_dir(area) / RESULT)["candidate_result"], [],
               f"{area} candidate rows")  # fmt: skip

    @keyword("the Region roll-up of its child areas is")
    def region_rollup(self, **expected):
        path = self._area_dir("Region") / "aggregate" / RESULT
        self._check_totals(self._read(path), expected, "Region roll-up")

    @keyword("the Region roll-up lists no candidate totals")
    def region_rollup_without_candidates(self):
        path = self._area_dir("Region") / "aggregate" / RESULT
        _equal(self._read(path)["candidate_result"], [], "Region roll-up candidate rows")

    @keyword("no area reports a roll-up of child areas")
    def no_rollup(self):
        found = sorted(self._contest_dir().glob("area__*/aggregate"))
        _equal(found, [], "Roll-up folders")

    @keyword("the ballots counted for the contest are ${valid} valid out of ${total}")
    def contest_ballots(self, valid, total):
        result = self._read(self._contest_dir() / RESULT)
        _equal((result["total_valid_votes"], result["total_votes"]),
               (int(valid), int(total)), "Contest valid and total ballots")  # fmt: skip

    @keyword("the contest totals read ${text}")
    def contest_totals_text(self, text):
        self.contest_totals(**_counts(text))

    @keyword("the results of ${area} alone read ${text}")
    def area_totals_text(self, area, text):
        self.area_totals(area, **_counts(text))

    @keyword("the Region roll-up of its child areas reads ${text}")
    def region_rollup_text(self, text):
        self.region_rollup(**_counts(text))

    @keyword("the contest winner is ${name}")
    def contest_winner(self, name):
        winners = self._read(self._contest_dir("velvet-mark-winners") / WINNERS)
        first = [w["candidate"]["name"] for w in winners if w["winning_position"] == 1]
        _equal(first, [name], "Contest winner")

    @keyword("the ${channel} tally sheet breakdown of the contest is")
    def breakdown(self, channel, **expected):
        path = self._contest_dir() / "breakdowns" / channel / RESULT
        self._check_totals(self._read(path), expected, f"{channel} breakdown")

    @keyword("the contest has no tally sheet breakdown")
    def no_breakdown(self):
        _equal(sorted(p.name for p in (self._contest_dir() / "breakdowns").glob("*")), [],
               "Tally sheet breakdowns")  # fmt: skip

    @keyword("the contest participation by channel is")
    def participation(self, **expected):
        result = self._read(self._contest_dir() / RESULT)
        actual = (result.get("extended_metrics") or {}).get("votes_by_channel") or {}
        _equal(actual, {k: int(v) for k, v in expected.items()}, "Participation by channel")

    @keyword("the weight velvet applied to ${area} is ${weight}")
    def applied_weight(self, area, weight):
        """Read back: velvet records the area weight it used in the area's result."""
        result = self._read(self._area_dir(area) / RESULT)
        _equal(result["extended_metrics"]["weight"], int(weight), f"Weight applied to {area}")

    @keyword("the instant-runoff count took ${count} rounds")
    def rounds(self, count):
        result = self._read(self._contest_dir() / RESULT)
        _equal(len(result["process_results"]["rounds"]), int(count), "Runoff rounds")

    @keyword("round ${number} of the instant-runoff count eliminated ${name}")
    def eliminated(self, number, name):
        result = self._read(self._contest_dir() / RESULT)
        round_ = result["process_results"]["rounds"][int(number) - 1]
        names = [c["name"] for c in round_.get("eliminated_candidates") or []]
        _equal(names, [name], f"Candidates eliminated in round {number}")

    @keyword("round ${number} of the instant-runoff count gave")
    def round_totals(self, number, **expected):
        result = self._read(self._contest_dir() / RESULT)
        round_ = result["process_results"]["rounds"][int(number) - 1]
        totals = {o["name"]: o["wins"] for o in round_["candidates_wins"].values()}
        _equal(totals, _counts(expected), f"Round {number} totals")

    @keyword("remove the count's working files")
    def cleanup(self):
        if self.workdir is not None:
            shutil.rmtree(self.workdir, ignore_errors=True)
