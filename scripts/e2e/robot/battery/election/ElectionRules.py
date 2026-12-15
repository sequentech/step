# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Robot keywords that run the ballot rules without a stack.

The election comes from the battery's voting-load fixture, the same one the
stack suites import. Publication, selection rules, encryption and slates run
in sequent-core through the sequent-core example `battery_rules`.
"""

import copy
import json
import os
import subprocess
import tempfile
import uuid
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library

from scripts.e2e.journeys import fixtures, scratch

ROOT = Path(__file__).resolve().parents[5]
ABSENT = "<absent>"
RUN_TIMEOUT = 120
STDERR_TAIL = 800


def runner():
    candidates = [
        os.environ.get("STEP_E2E_BATTERY_RULES"),
        os.environ.get("STEP_E2E_BIN_DIR")
        and str(Path(os.environ["STEP_E2E_BIN_DIR"]) / "battery_rules"),
        str(ROOT / ".cache/battery-target/debug/examples/battery_rules"),
    ]
    for candidate in candidates:
        if candidate and os.access(candidate, os.X_OK):
            return candidate
    raise AssertionError(
        "The battery_rules runner is not built: from packages/ run cargo build "
        "--locked -p sequent-core --features default_features --example battery_rules"
    )


def literal(text):
    if not isinstance(text, str):
        return text
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        return text


def names(text):
    text = text.strip()
    if text in ("", "nothing", "no candidate"):
        return []
    return [name.strip() for name in text.replace(" and ", ",").split(",") if name.strip()]


def put(record, path, value):
    *parents, last = path.split(".")
    for part in parents:
        if record.get(part) is None:
            record[part] = {}
        record = record[part]
    if value == ABSENT:
        record.pop(last, None)
    else:
        record[last] = literal(value)


def get(record, path):
    for part in path.split("."):
        if not isinstance(record, dict) or part not in record:
            return ABSENT
        record = record[part]
    return record


def english(item):
    return fixtures.display_name(item)


@library(scope="TEST")
class ElectionRules:
    ROBOT_LISTENER_API_VERSION = 3

    def __init__(self):
        self.ROBOT_LIBRARY_LISTENER = self
        self.directory = None
        self.document = None
        self.published = None
        self.result = None
        self.slate_result = None

    def _run(self, *arguments):
        out = Path(self.directory) / "result.json"
        out.unlink(missing_ok=True)
        try:
            process = subprocess.run(
                [runner(), "--out", str(out), *arguments],
                capture_output=True,
                text=True,
                check=False,
                timeout=RUN_TIMEOUT,
            )
        except subprocess.TimeoutExpired as error:
            raise AssertionError(
                f"battery_rules {arguments[0]} did not finish in {RUN_TIMEOUT}s"
            ) from error
        if process.returncode != 0:
            tail = process.stderr.strip()[-STDERR_TAIL:]
            raise AssertionError(
                f"battery_rules {arguments[0]} exited {process.returncode}: {tail}"
            )
        if not out.is_file():
            raise AssertionError(f"battery_rules {arguments[0]} wrote no result")
        try:
            document = json.loads(out.read_text())
        except json.JSONDecodeError as error:
            raise AssertionError(
                f"battery_rules {arguments[0]} wrote a result that is not JSON: {error}"
            ) from error
        if not isinstance(document, dict) or document.get("ok") is not True:
            raise AssertionError(
                f"battery_rules {arguments[0]} reported a failure: {str(document)[:STDERR_TAIL]}"
            )
        return document["result"]

    @keyword("checking a selection file that is not JSON should fail because ${reason}")
    def malformed_selection(self, reason):
        style = self._write("style.json", self._style())
        broken = Path(self.directory) / "broken.json"
        broken.write_text("{ this is not json")
        self.malformed = str(broken)
        try:
            self._run("interpret", style, str(broken))
        except AssertionError as error:
            if reason not in str(error):
                raise AssertionError(f"Failure {error} does not mention {reason!r}")
            logger.info(f"The runner failure was reported as: {error}")
            return
        raise AssertionError("The runner accepted a malformed selection")

    @keyword("the runner's result file should say it could not parse the selection file")
    def malformed_selection_result(self):
        out = Path(self.directory) / "result.json"
        try:
            document = json.loads(out.read_text())
        except (OSError, json.JSONDecodeError) as error:
            raise AssertionError(f"The runner left no readable result: {error}") from error
        if not isinstance(document, dict) or document.get("ok") is not False:
            raise AssertionError(f"The runner's result is not a failure: {str(document)[:STDERR_TAIL]}")
        expected = f"parsing {self.malformed}"
        if expected not in str(document.get("error")):
            raise AssertionError(
                f"The runner's error {str(document.get('error'))[:STDERR_TAIL]!r} does not mention {expected!r}"
            )
        logger.info(f"The runner's result reports: {document['error']}")

    def _write(self, name, value):
        path = Path(self.directory) / name
        path.write_text(json.dumps(value))
        return str(path)

    @property
    def contest(self):
        return self.document["contests"][0]

    @property
    def election(self):
        return self.document["elections"][0]

    def _candidate(self, name):
        for candidate in self.document["candidates"]:
            if english(candidate) == name:
                return candidate
        raise AssertionError(f"No candidate named {name}")

    def _end_test(self, data, result):
        scratch.remove(self.directory)
        self.directory = None

    @keyword("a council contest with the candidates Alice, Bob and Carol")
    def council_contest(self):
        scratch.remove(self.directory)
        self.directory = tempfile.mkdtemp(prefix="battery-rules-", dir=scratch.run_root())
        self.document = fixtures.council_event(
            "http://voting-portal.invalid", uuid.uuid4().hex[:12]
        )
        self.published = self.result = None

    @keyword("the contest setting ${path} is ${value}")
    def set_contest(self, path, value):
        put(self.contest, path, value)

    @keyword("the election setting ${path} is ${value}")
    def set_election(self, path, value):
        put(self.election, path, value)

    @keyword("the event setting ${path} is ${value}")
    def set_event(self, path, value):
        put(self.document["election_event"], path, value)

    @keyword("candidate ${name} setting ${path} is ${value}")
    def set_candidate(self, name, path, value):
        put(self._candidate(name), path, value)

    @keyword("the election slates annotation is")
    def set_slates(self, text):
        annotations = self.election.get("annotations") or {}
        annotations["sequent.slates"] = text
        self.election["annotations"] = annotations

    @keyword("the slate configuration is")
    def set_slates_by_name(self, text):
        """Write `sequent.slates`; `{Alice}` stands for Alice's candidate id and `{contest}` for the contest id."""
        replacements = {"{contest}": self.contest["id"]}
        for candidate in self.document["candidates"]:
            replacements["{" + english(candidate) + "}"] = candidate["id"]
        for placeholder, identifier in replacements.items():
            text = text.replace(placeholder, identifier)
        self.set_slates(text)

    @keyword("the contest also offers ${kind} option ${name}")
    def add_marker(self, kind, name):
        flags = {
            "an explicit invalid": "is_explicit_invalid",
            "an explicit blank": "is_explicit_blank",
            "a write-in": "is_write_in",
        }
        if kind not in flags:
            raise ValueError(f"Unknown option kind {kind!r}")
        candidate = copy.deepcopy(self.document["candidates"][0])
        candidate["id"] = str(uuid.uuid4())
        fixtures.set_name(candidate, name)
        candidate["presentation"][flags[kind]] = True
        self.document["candidates"].append(candidate)

    @keyword("the ballot style is built")
    def publish(self):
        self.published = self._run("publish", self._write("document.json", self.document))
        logger.info(f"Publication: {json.dumps(self.published)[:2000]}")

    def _style(self):
        if self.published is None:
            self.publish()
        if "refused" in self.published:
            raise AssertionError(f"Publication was refused: {self.published['refused']}")
        (style,) = self.published["styles"]
        return style

    @keyword("building the ballot style should succeed")
    def publication_succeeds(self):
        self._style()

    @keyword("building the ballot style should be refused because ${reason}")
    def publication_refused(self, reason):
        if self.published is None:
            self.publish()
        refused = self.published.get("refused")
        if refused is None:
            raise AssertionError("Publication succeeded; a refusal was expected")
        if reason not in refused:
            raise AssertionError(f"Refusal {refused!r} does not mention {reason!r}")

    @keyword("the ballot style ${part} setting ${path} should be ${value}")
    def published_value(self, part, path, value):
        style = self._style()
        records = {
            "contest": lambda: style["contests"][0],
            "election": lambda: style,
            "election presentation": lambda: style["election_presentation"],
            "contest presentation": lambda: style["contests"][0]["presentation"],
        }
        if part.startswith("candidate "):
            name = part[len("candidate ") :]
            (record,) = [
                c for c in style["contests"][0]["candidates"] if c.get("name") == name
            ]
        else:
            record = records[part]()
        actual = get(record, path)
        expected = value if value == ABSENT else literal(value)
        if actual != expected:
            raise AssertionError(
                f"Published {part} {path}: expected {expected!r}, got {actual!r}"
            )

    def _selection(
        self, marks, explicit_invalid=False, write_ins=None, declined=False, blank=False
    ):
        style = self._style()
        selection = []
        for contest in style["contests"]:
            by_name = {c["name"]: c for c in contest["candidates"]}
            unknown = set(marks).difference(by_name)
            if unknown:
                raise AssertionError(f"Unknown candidates {sorted(unknown)}")
            choices = []
            for candidate in contest["candidates"]:
                selected = marks.get(candidate["name"], -1)
                choices.append(
                    {
                        "id": candidate["id"],
                        "selected": selected,
                        "write_in_text": (write_ins or {}).get(candidate["name"]),
                    }
                )
            selection.append(
                {
                    "contest_id": contest["id"],
                    "is_explicit_invalid": explicit_invalid,
                    "is_decline_to_vote": declined,
                    "is_blank_ballot": blank,
                    "invalid_errors": [],
                    "invalid_alerts": [],
                    "choices": choices,
                }
            )
        return style, selection

    def _interpret(self, marks, **kwargs):
        style, selection = self._selection(marks, **kwargs)
        self.result = self._run(
            "interpret",
            self._write("style.json", style),
            self._write("selection.json", selection),
        )
        logger.info(f"Interpretation: {json.dumps(self.result)}")
        self._check_round_trip(style, selection)

    def _check_round_trip(self, style, selection):
        """The decoded marks must be the marks the case gave.

        The portal re-encodes every selection and refuses it if the marks change
        (wasm.rs test_contest_reencoding_js). It compares after the
        normalisation (util/normalize_vote.rs:14,84), which leaves out the
        explicit invalid option and counts any plurality mark as a first choice,
        so the expected marks follow the same two rules.
        """
        contests = {contest["id"]: contest for contest in style["contests"]}
        given_by_contest = {given["contest_id"]: given for given in selection}
        for decoded in self.result["contests"]:
            if not decoded.get("encoded"):
                continue
            given = given_by_contest[decoded["contest_id"]]
            contest = contests[decoded["contest_id"]]
            invalid = {
                c["id"] for c in contest["candidates"]
                if (c.get("presentation") or {}).get("is_explicit_invalid")
            }  # fmt: skip
            plurality = contest["counting_algorithm"] == "plurality-at-large"
            expected = {
                c["id"]: (0 if plurality and c["selected"] >= 0 else c["selected"])
                for c in given["choices"]
                if c["id"] not in invalid
            }
            actual = {c["id"]: c["selected"] for c in decoded["choices"] if c["id"] not in invalid}
            if actual != expected:
                raise AssertionError(f"The marks changed in encoding: gave {expected}, decoded {actual}")

    @keyword("the voter marks ${candidates}")
    def mark(self, candidates):
        self._interpret({name: 0 for name in names(candidates)})

    @keyword("the voter ranks ${candidates}")
    def rank(self, candidates):
        self._interpret({name: rank for rank, name in enumerate(names(candidates))})

    @keyword("the voter gives these positions")
    def positions(self, **positions):
        self._interpret({name: int(position) - 1 for name, position in positions.items()})

    @keyword("the voter gives these points")
    def points(self, **points):
        self._interpret({name: int(value) - 1 for name, value in points.items()})

    @keyword("the voter marks only the explicit invalid option ${name}")
    def mark_invalid(self, name):
        marks = {name: 0}
        self._interpret(marks, explicit_invalid=True)

    @keyword("the voter declines to vote")
    def decline(self):
        self._interpret({}, declined=True)

    @keyword("the voter casts an entirely blank ballot")
    def blank_ballot(self):
        self._interpret({}, blank=True)

    @keyword("the voter writes in ${text} on ${line}")
    def write_in(self, text, line):
        self._interpret({line: 0}, write_ins={line: text})

    @keyword("the contest should be left out of the encrypted ballot as acclaimed")
    def acclaimed(self):
        (contest,) = self.result["contests"]
        if contest.get("acclaimed") is not True:
            raise AssertionError(f"The contest was encoded: {contest}")
        if not self.result["encryption"]["accepted"]:
            raise AssertionError(f"Encryption refused: {self.result['encryption']}")

    def _contest_result(self):
        (contest,) = [c for c in self.result["contests"] if not c.get("acclaimed")]
        return contest

    @keyword("the ballot rules should ${outcome} the voter before continuing")
    def next_outcome(self, outcome):
        """`stop` is the Next button rule, `warn` the warning dialog rule of the voting screen."""
        expected = {
            "stop": (True, None),
            "not stop": (False, None),
            "warn": (None, True),
            "not warn": (None, False),
        }[outcome]
        blocks, warns = expected
        if blocks is not None and self.result["blocks_next"] != blocks:
            raise AssertionError(
                f"Expected the rules to {outcome} the voter; the next button rule returned {self.result['blocks_next']}"
            )
        if warns is not None and self.result["warns_at_next"] != warns:
            raise AssertionError(
                f"Expected the rules to {outcome} the voter; the warning dialog rule returned {self.result['warns_at_next']}"
            )

    @keyword("the contest should count as ${state}")
    def contest_state(self, state):
        contest = self._contest_result()
        actual = (
            "invalid" if contest["invalid"] else "blank" if contest["blank"] else "valid"
        )
        if actual != state:
            raise AssertionError(
                f"Expected the contest to count as {state}, it counts as {actual}: {contest}"
            )

    @keyword("the contest errors should be ${messages}")
    def errors(self, messages):
        self._messages("errors", messages)

    @keyword("the contest alerts should be ${messages}")
    def alerts(self, messages):
        self._messages("alerts", messages)

    def _messages(self, kind, messages):
        expected = sorted(names(messages)) if messages != "none" else []
        actual = sorted(self._contest_result().get(kind, []))
        if actual != expected:
            raise AssertionError(f"Contest {kind}: expected {expected}, got {actual}")

    @keyword("the decoded marks should be")
    def decoded_marks(self, **expected):
        style = self._style()
        ids = {c["id"]: c["name"] for c in style["contests"][0]["candidates"]}
        actual = {
            ids[choice["id"]]: choice["selected"] + 1
            for choice in self._contest_result()["choices"]
            if choice["selected"] >= 0
        }
        expected = {name: int(value) for name, value in expected.items()}
        if actual != expected:
            raise AssertionError(f"Decoded marks: expected {expected}, got {actual}")

    @keyword("the decoded write-in on ${line} should be ${text}")
    def decoded_write_in(self, line, text):
        style = self._style()
        (candidate,) = [c for c in style["contests"][0]["candidates"] if c["name"] == line]
        (choice,) = [c for c in self._contest_result()["choices"] if c["id"] == candidate["id"]]
        expected = None if text == "nothing" else text
        if choice["write_in_text"] != expected:
            raise AssertionError(
                f"Decoded write-in: expected {expected!r}, got {choice['write_in_text']!r}"
            )

    @keyword("the selection should not be encodable because ${reason}")
    def not_encodable(self, reason):
        contest = self._contest_result()
        if contest.get("encoded", True):
            raise AssertionError(f"The selection was encoded: {contest}")
        if reason not in contest["encoding_error"]:
            raise AssertionError(
                f"Encoding error {contest['encoding_error']!r} does not mention {reason!r}"
            )

    @keyword("encryption should be refused because ${reason}")
    def encryption_refused(self, reason):
        encryption = self.result["encryption"]
        if encryption["accepted"]:
            raise AssertionError("The ballot was encrypted; a refusal was expected")
        if reason not in encryption["error"]:
            raise AssertionError(f"Refusal {encryption['error']!r} does not mention {reason!r}")

    @keyword("the ballot should ${outcome}")
    def encryption(self, outcome):
        accepted = self.result["encryption"]["accepted"]
        if outcome == "be encrypted" and not accepted:
            raise AssertionError(f"Encryption refused: {self.result['encryption']}")
        if outcome == "not be encrypted" and accepted:
            raise AssertionError("The ballot was encrypted; a refusal was expected")
        if outcome not in ("be encrypted", "not be encrypted"):
            raise ValueError(outcome)

    @keyword("the voter chooses slate ${slate} after marking ${candidates}")
    def choose_slate(self, slate, candidates):
        style, selection = self._selection({n: 0 for n in names(candidates)})
        self.slate_result = self._run(
            "apply-slate",
            self._write("style.json", style),
            slate,
            self._write("selection.json", selection),
        )
        logger.info(f"Slate choice: {json.dumps(self.slate_result)}")

    @keyword("the selection should become ${candidates}")
    def slate_selection(self, candidates):
        if "problems" in self.slate_result:
            raise AssertionError(f"The slate was refused: {self.slate_result['problems']}")
        style = self._style()
        ids = {c["id"]: c["name"] for c in style["contests"][0]["candidates"]}
        (contest,) = self.slate_result["selection"]
        actual = sorted(ids[c["id"]] for c in contest["choices"] if c["selected"] >= 0)
        if actual != sorted(names(candidates)):
            raise AssertionError(f"Selection after the slate: {actual}")

    @keyword("choosing the slate should ${outcome} a mark the voter made")
    def slate_removes(self, outcome):
        expected = {"remove": True, "keep": False}[outcome]
        if self.slate_result.get("removes_choices") != expected:
            raise AssertionError(f"Slate change report: {self.slate_result}")

    @keyword("the ballot style slate ${slate} should have ${field} ${value}")
    def published_slate(self, slate, field, value):
        if "problems" in self.slate_result:
            raise AssertionError(f"The slates were refused: {self.slate_result['problems']}")
        (found,) = [s for s in self.slate_result["config"]["slates"] if s["id"] == slate]
        actual = found.get(field, ABSENT)
        if actual != literal(value):
            raise AssertionError(f"Slate {slate} {field}: expected {value!r}, got {actual!r}")

    @keyword("the ballot style slates should be ${ids}")
    def published_slates(self, ids):
        if "problems" in self.slate_result:
            raise AssertionError(f"The slates were refused: {self.slate_result['problems']}")
        actual = [s["id"] for s in self.slate_result["config"]["slates"]]
        if actual != names(ids):
            raise AssertionError(f"Published slates: {actual}")

    @keyword("the phone candidate lists should start ${state}")
    def mobile_lists(self, state):
        if (self.slate_result.get("config") or {}).get("mobile_candidate_lists") != state:
            raise AssertionError(f"Slate configuration read: {self.slate_result}")
