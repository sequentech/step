# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the voting portal does with a ballot the voter marks, through ordinary voter actions.

Fixture steps give one event several elections, each with its own contest, so one import, key
ceremony and publication serve every value of a setting. Page steps mark the options the
configured voting screen offers, press Next, answer the validation dialog the portal shows,
and challenge or cast the ballot. The challenged ballot is opened outside the portal with
battery_audit_ballot and read by stored candidate ids; a cast ballot is never opened.
"""

import copy
import json
import os
import re
import uuid

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.common.product import is_ovcs
from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import instructions
from scripts.e2e.robot.battery.portal import observations as seen
from scripts.e2e.robot.battery.portal import shared_events

SLATES = "sequent.slates"
ELECTIONS_QUERY = """query ($tenant: uuid!, $event: uuid!) {
  rows: sequent_backend_election(where: {tenant_id: {_eq: $tenant}, election_event_id: {_eq: $event}}) {
    id presentation
  }
}"""
CREDENTIAL_POLICY = "credential-input-policy"

VOTING_ITEM = ".voting-screen .contest .candidate-item"
ITEM_TITLE = ".candidate-title"
ITEM_INPUT = "input.candidate-input"
WRITE_IN_FIELD = ".candidate-writein-textfield input"
POSITION_SELECT = ".candidate-position-select [role=combobox]"
POSITION_OPTION = ".candidate-preference-options li.candidate-preference-option"
NEXT = ".voting-screen .next-button"
NEXT_DIALOG = ".ballot-validation-dialog .dialog-paper"
DIALOG_TITLE = ".dialog-title-text"
REVIEW_CAST = ".review-screen .cast-ballot-button"
REVIEW_BALLOT_ID = ".review-screen .hash-text"
REVIEW_NOTES = ".review-screen .contest-validation-info, .review-screen .contest-validation-warning"
REVIEW_BLANK_LABEL = ".review-screen .contest .blank-answer .candidate-title"
NOTE_SEVERITY = ".warn-box-severity"
NOTE_CONTENT = ".warn-box-content"
REVIEW_CONTEST_TITLE = ".review-screen .contest .contest-title-text"
START_BUTTON = ".start-voting-button"
DECLINE_BUTTON = ".decline-to-vote-button"
LOGIN_BUTTON = "#kc-login"
CONFIRM_OK = ".confirm-cast-ballot-dialog .ok-button"
RECEIPT = ".confirmation-screen"
CAST_ERROR = ".review-screen .cast-ballot-error"
RECEIPT_ID = ".confirmation-screen .ballot-id-value-desktop"


def _names(text):
    if text.strip() == "nobody":
        return []
    return [name.strip() for name in text.split(",") if name.strip()]


def other_alphabet(ballot, base32):
    """Keep the challenged choices intact. Only change which alphabet reads the revealed numbers."""
    control = copy.deepcopy(ballot)
    (contest,) = control["config"]["contests"]
    presentation = contest["presentation"]
    if presentation.get("base32_writeins") is not base32:
        raise AssertionError("The challenged ballot does not carry the requested write-in alphabet")
    presentation["base32_writeins"] = not base32
    return control


@library(scope="TEST")
class BallotBehaviour:
    """Keywords for ballot-behaviour.robot and the marking companions of ballot-layout.robot."""

    def __init__(self):
        self.titled = []
        self.pristine = None
        self.case_title = None
        self.next_seen = None
        self.cast_seen = None
        self.receipts = {}

    @property
    def election(self):
        return shared_events.target(BuiltIn().get_library_instance("BatteryElection"))

    @property
    def voter(self):
        return BuiltIn().get_library_instance("PortalVoter")

    @property
    def layout(self):
        return BuiltIn().get_library_instance("BallotLayout")

    @property
    def page(self):
        return self.voter.page

    # Fixture: one election per row of a setting

    def _election_for(self, title, contest_name=None):
        """Name the event's first election and contest, or add another election with its own contest.

        Each added election, contest and candidate is copied from the fixture as it was before
        any setting was written, so no row inherits another row's values.
        """
        document = self.election.document
        contest_name = contest_name or f"{title} seats"
        if not self.titled:
            first_contest = document["contests"][0]
            self.pristine = copy.deepcopy({
                "election": document["elections"][0],
                "contest": first_contest,
                "link": document["area_contests"][0],
                "candidates": [c for c in document["candidates"] if c["contest_id"] == first_contest["id"]],
            })  # fmt: skip
            election, contest = document["elections"][0], first_contest
            fixtures.set_name(election, title)
            fixtures.set_name(contest, contest_name)
        else:
            election, contest = self._clean_election(title, contest_name)
        self.election.overlay.append((f"election {title}", "(election)", f"contest {contest_name}"))
        self.titled.append(title)
        return election, contest

    def _clean_election(self, title, contest_name):
        document = self.election.document
        number = len(document["elections"]) + 1
        added = copy.deepcopy(self.pristine["election"])
        added.update(id=str(uuid.uuid4()), external_id=f"{added['external_id']}-{number}")
        fixtures.set_name(added, title)
        document["elections"].append(added)
        contest = self._clean_contest(added, contest_name)
        return added, contest

    def _clean_contest(self, election, contest_name, candidates=None):
        document = self.election.document
        number = len(document["contests"]) + 1
        contest = copy.deepcopy(self.pristine["contest"])
        contest.update(id=str(uuid.uuid4()), external_id=f"{contest['external_id'] or 'contest'}-{number}",
                       election_id=election["id"])
        fixtures.set_name(contest, contest_name)
        document["contests"].append(contest)
        link = copy.deepcopy(self.pristine["link"])
        link.update(id=str(uuid.uuid4()), contest_id=contest["id"])
        document["area_contests"].append(link)
        templates = self.pristine["candidates"]
        names = candidates or [settings.english_name(c) for c in templates]
        for index, name in enumerate(names):
            candidate = copy.deepcopy(templates[index % len(templates)])
            candidate.update(id=str(uuid.uuid4()), contest_id=contest["id"])
            fixtures.set_name(candidate, name)
            document["candidates"].append(candidate)
        return contest

    def _named(self, title):
        document = self.election.document
        matches = [e for e in document["elections"] if settings.english_name(e) == title]
        if len(matches) != 1:
            raise AssertionError(f"{len(matches)} elections are titled {title!r}")
        (election,) = matches
        return election, [c for c in document["contests"] if c["election_id"] == election["id"]]

    def _contest_in(self, title, contest_name=None):
        _, contests = self._named(title)
        if contest_name is not None:
            contests = [c for c in contests if settings.english_name(c) == contest_name]
        if len(contests) != 1:
            raise AssertionError(f"{title!r} has {len(contests)} contests{'' if contest_name is None else ' named ' + repr(contest_name)}")
        return contests[0]

    # Shared events: one import for many cases

    @keyword('a council election "${title}" with its contest "${contest_name}"')
    def plain_election(self, title, contest_name):
        self._election_for(title, contest_name)

    @keyword('in "${title}", the election setting "${path}" is ${value}')
    def election_setting_in(self, title, path, value):
        election, _ = self._named(title)
        settings.write(election, path, settings.literal(value))
        self.election.overlay.append((f"election {title}", path, settings.literal(value)))

    @keyword('in "${title}", the contest setting "${path}" is ${value}')
    def contest_setting_in(self, title, path, value):
        settings.write(self._contest_in(title), path, settings.literal(value))
        self.election.overlay.append((f"contest of {title}", path, settings.literal(value)))

    @keyword('in "${title}", the contest ${contest_name} setting "${path}" is ${value}')
    def named_contest_setting_in(self, title, contest_name, path, value):
        settings.write(self._contest_in(title, contest_name), path, settings.literal(value))
        self.election.overlay.append((f"contest {contest_name} of {title}", path, settings.literal(value)))

    @keyword('in "${title}", the fixture leaves out the contest setting "${path}"')
    def contest_setting_left_out(self, title, path):
        settings.write(self._contest_in(title), path, settings.MISSING)
        self.election.overlay.append((f"contest of {title}", path, settings.MISSING))

    @keyword('in "${title}", the candidate ${name} setting "${path}" is ${value}')
    def candidate_setting_in(self, title, name, path, value):
        contest = self._contest_in(title, None if " in " not in name else name.split(" in ")[1])
        name = name.split(" in ")[0]
        (candidate,) = [c for c in self.election.document["candidates"]
                        if c["contest_id"] == contest["id"] and settings.english_name(c) == name]
        if path == "type":
            candidate["type"] = settings.literal(value)
        else:
            settings.write(candidate, path, settings.literal(value))
        self.election.overlay.append((f"candidate {name} of {title}", path, settings.literal(value)))

    @keyword('in "${title}", a second contest "${contest_name}" for ${names}')
    def second_contest_in(self, title, contest_name, names):
        election, _ = self._named(title)
        self._clean_contest(election, contest_name, _names(names))
        self.election.overlay.append((f"contest {contest_name} of {title}", "(added)", names))

    @keyword("in \"${title}\", the slate configuration is ${text}")
    def slates_in(self, title, text):
        """`{Alice}` stands for the id of Alice in the election's contest."""
        owner, _ = self._named(title)
        contest = self._contest_in(title)
        for candidate in self.election.document["candidates"]:
            if candidate["contest_id"] == contest["id"]:
                text = text.replace("{" + settings.english_name(candidate) + "}", candidate["id"])
        text = text.replace("{contest}", contest["id"])
        json.loads(text)
        owner["annotations"] = {**(owner.get("annotations") or {}), SLATES: text}
        self.election.overlay.append((f"election {title}", f"annotations.{SLATES}", text))

    @keyword('the shared ${name} event is prepared for "${title}"')
    def shared_event(self, name, title):
        """Prepare the shared event once per run with the suite keyword `The <name> event`, then
        read it in this case as if the case had imported it. A failed preparation is remembered:
        every case that needs the event fails with its reason."""
        if name in shared_events.failed:
            raise AssertionError(
                f"The shared {name} event could not be prepared, so {title!r} cannot be checked: "
                f"{shared_events.failed[name]}"
            )
        if name not in shared_events.ready:
            self._build_shared(name)
        shared = shared_events.ready[name]
        case = BuiltIn().get_library_instance("BatteryElection")
        case._runtime()
        for attribute in shared_events.ATTRIBUTES:
            setattr(case, attribute, getattr(shared, attribute, None))
        case.voting_portal = case.voting.Portal(case.event, case.cli)
        titles = [settings.english_name(e) for e in shared.document["elections"]]
        if title not in titles:
            raise AssertionError(f"The shared {name} event has no election {title!r}; it has {titles}")
        self.case_title = title
        mine = [f"{owner}: {path} = {settings.show(value)}" for owner, path, value in shared.overlay
                if f" {title}" in f" {owner}" and (owner.endswith(title) or f"{title} " in owner)]
        logger.info(f"Shared {name} event {shared.event}; the {title} election is configured with:\n"
                    + "\n".join(mine))

    @keyword("the event offers the kiosk channel and opens it with online voting")
    def offer_kiosk(self):
        """Enable the event's kiosk channel. Each election keeps its own channel settings."""
        target = self.election
        target.document["election_event"]["voting_channels"]["kiosk"] = True
        target.overlay.append(("event", "voting_channels.kiosk", True))
        target.opens_kiosk = True

    def _open_kiosk(self, builder):
        builder.step(
            "update-event-voting-status", "--election-event-id", builder.event,
            "--voting-status", "OPEN", "--voting-channel", "KIOSK",
        )  # fmt: skip
        if not is_ovcs():
            # Release 10.1 opens the event's KIOSK channel in every election
            # (windmill election_event_status.rs:247-254); the portal still lists an election
            # whose own kiosk flag is off as Closed.
            statuses = [(row["status"] or {}).get("kiosk_voting_status")
                        for row in builder.stored_rows("election", "status")]
            if statuses != ["OPEN"] * len(statuses):
                raise AssertionError(f"Election kiosk statuses {statuses}, expected all OPEN")
            return
        # With seal at close, an event-wide start only opens channels enabled
        # by the individual election (windmill election_event_status.rs:1949).
        # Match by title, since import assigns new IDs and Hasura can reorder rows.
        expected = sorted(
            (settings.english_name(e), "OPEN" if (e.get("voting_channels") or {}).get("kiosk") else "NOT_STARTED")
            for e in builder.document["elections"]
        )
        if not any(state == "OPEN" for _, state in expected):
            raise AssertionError("The kiosk fixture needs an election that offers kiosk voting")
        actual = sorted(
            (settings.english_name(row), (row["status"] or {}).get("kiosk_voting_status"))
            for row in builder.stored_rows("election", "presentation status")
        )
        if actual != expected:
            raise AssertionError(f"Election kiosk statuses {actual}, expected {expected}")

    def _build_shared(self, name):
        from scripts.e2e.robot.battery.common.BatteryElection import BatteryElection

        builder = BatteryElection()
        builder.new_event(1)
        realm = builder.document["keycloak_event_realm"]
        realm.setdefault("attributes", {})[CREDENTIAL_POLICY] = "standard"
        builder.overlay.append(("event realm", f"attributes.{CREDENTIAL_POLICY}", "standard"))
        titled, pristine = self.titled, self.pristine
        self.titled, self.pristine = [], None
        shared_events.building = builder
        try:
            BuiltIn().run_keyword(f"The {name} event")
            instructions.follow_selection_limits(builder.document)
            builder.import_event()
            logger.info(f"Effective configuration of the shared {name} event:\n{builder.overlay_text()}")
            self.layout.prepare_and_open_all()
            if getattr(builder, "opens_kiosk", False):
                self._open_kiosk(builder)
        except Exception as error:
            shared_events.failed[name] = f"{type(error).__name__}: {str(error)[:400]}"
            builder.cleanup()
            raise AssertionError(
                f"The shared {name} event could not be prepared: {shared_events.failed[name]}"
            ) from None
        finally:
            shared_events.building = None
            self.titled, self.pristine = titled, pristine
        shared_events.ready[name] = builder
        logger.info(f"The shared {name} event was imported and published as {builder.event}.")

    @keyword('a council election "${title}" whose contest setting "${path}" is ${value}')
    def election_with_contest_setting(self, title, path, value):
        _, contest = self._election_for(title)
        settings.write(contest, path, settings.literal(value))
        self.election.overlay.append((f"contest {title} seats", path, settings.literal(value)))

    @keyword('a council election "${title}" whose setting "${path}" is ${value}')
    def election_with_setting(self, title, path, value):
        election, _ = self._election_for(title)
        settings.write(election, path, settings.literal(value))
        self.election.overlay.append((f"election {title}", path, settings.literal(value)))

    @keyword('every contest setting "${path}" is ${value}')
    def every_contest(self, path, value):
        for contest in self.election.document["contests"]:
            settings.write(contest, path, settings.literal(value))
        self.election.overlay.append(("every contest", path, settings.literal(value)))

    @keyword('every election setting "${path}" is ${value}')
    def every_election(self, path, value):
        for election in self.election.document["elections"]:
            settings.write(election, path, settings.literal(value))
        self.election.overlay.append(("every election", path, settings.literal(value)))

    @keyword("every candidate is on the ${name} list")
    def every_candidate_listed(self, name):
        for candidate in self.election.document["candidates"]:
            candidate["type"] = name
        self.election.overlay.append(("every candidate", "type", name))

    @keyword('every contest offers ${kind} option "${name}"')
    def every_contest_offers(self, kind, name):
        """`kind` is "an explicit invalid" (listed at the top) or "a write-in"."""
        flags = {
            "an explicit invalid": {"is_explicit_invalid": True, "invalid_vote_position": "top"},
            "a write-in": {"is_write_in": True},
        }[kind]
        for contest in list(self.election.document["contests"]):
            candidate = self.layout._new_candidate(contest, name)
            candidate["presentation"].update(flags)
        self.election.overlay.append((f"every contest's {name}", "presentation", flags))

    # Voting screen

    def _item(self, name):
        title = re.compile(rf"^\s*{re.escape(name)}\s*$")
        items = self.page.locator(VOTING_ITEM).filter(has=self.page.locator(ITEM_TITLE, has_text=title))
        return session.the_one(items, f"The option {name!r}")

    @keyword('the voter opens "${title}" and starts voting')
    def open_and_start(self, title):
        self.layout.open_election(title)
        self.voter.start_voting()

    @keyword("the voter marks ${names}")
    def mark(self, names):
        """Click each option's name in turn, as a voter does; what the screen keeps is checked apart."""
        for name in _names(names):
            self._item(name).locator(ITEM_TITLE).click()

    @keyword("the voter unmarks ${names}")
    def unmark(self, names):
        self.mark(names)

    @keyword("the marked options should be ${names}")
    def check_marked(self, names):
        items = self.page.locator(VOTING_ITEM)
        marked = []
        for index in range(items.count()):
            item = items.nth(index)
            box = item.locator(ITEM_INPUT)
            if box.count() and box.first.is_checked():
                marked.append(item.locator(ITEM_TITLE).inner_text().strip())
        if marked != _names(names):
            raise AssertionError(f"The marked options are {marked or 'none'}, expected {names}")

    @keyword("the candidates should have no checkboxes")
    def check_no_candidate_boxes(self):
        boxes = self.page.locator(f"{VOTING_ITEM} {ITEM_INPUT}").count()
        if boxes:
            raise AssertionError(f"{boxes} candidate checkboxes are shown")

    @keyword("the voter ranks ${name} ${ordinal}")
    def rank(self, name, ordinal):
        position = seen.ORDINALS[ordinal]
        self._item(name).locator(POSITION_SELECT).click()
        options = self.page.locator(POSITION_OPTION)
        options.nth(position).click()
        options.first.wait_for(state="hidden")

    @keyword('the voter writes in "${text}" for ${name}')
    def write_in(self, text, name):
        item = self._item(name)
        if not item.locator(ITEM_INPUT).is_checked():
            item.locator(ITEM_TITLE).click()
        session.the_one(item.locator(WRITE_IN_FIELD), f"The write-in field of {name}").fill(text)

    @keyword("${name} should offer ${what} write-in field")
    def check_write_in_field(self, name, what):
        fields = self._item(name).locator(WRITE_IN_FIELD).count()
        actual = "a" if fields == 1 else "no" if fields == 0 else f"{fields}"
        if actual != what:
            raise AssertionError(f"{name} offers {actual} write-in field(s), expected {what}")

    @keyword("the voter presses Next")
    def press_next(self):
        session.click(self.page, NEXT, "Next on the voting page")
        reached = session.first_visible(self.page, {"review": REVIEW_CAST, "dialog": NEXT_DIALOG})
        if reached == "review":
            self.next_seen = seen.next_outcome(None, False)
        else:
            paper = session.the_one(self.page.locator(NEXT_DIALOG), "The validation dialog")
            title = paper.locator(DIALOG_TITLE).inner_text().strip()
            content = " ".join(paper.locator(".dialog-content").first.inner_text().split())
            logger.info(f"The validation dialog {title!r} reads: {content}")
            self.next_seen = seen.next_outcome(title, paper.locator(".cancel-button").count() > 0)
        logger.info(f"Next led to {self.next_seen}.")

    @keyword("Next should lead to ${expected}")
    def check_next(self, expected):
        """`expected` quotes the OVCS dialog title; another product's own wording is compared (P8)."""
        expected = seen.portal_text(expected)
        if self.next_seen != expected:
            raise AssertionError(f"Next led to {self.next_seen}, expected {expected}")

    def _dismiss(self):
        paper = session.the_one(self.page.locator(NEXT_DIALOG), "The validation dialog")
        paper.locator(".ok-button").click()
        paper.wait_for(state="hidden")

    @keyword("the voter continues past the warning")
    def continue_past(self):
        self._dismiss()
        self.page.locator(REVIEW_CAST).wait_for(timeout=session.TRANSITION_MS)

    @keyword("the voter goes back to the ballot")
    def back_to_ballot(self):
        self._dismiss()
        self.page.locator(NEXT).wait_for()

    # Start screen

    @keyword("the start screen should ${verb} the decline to vote control")
    def check_decline(self, verb):
        session.first_visible(self.page, {"start": START_BUTTON})
        shown = self.page.locator(DECLINE_BUTTON).count() > 0
        if shown != (verb == "offer"):
            raise AssertionError(f"The decline to vote control is {'shown' if shown else 'absent'}")

    # Review

    def _review_notes(self):
        """Each review note as the WarnBox renders it (ui-essentials WarnBox.tsx:98-106):
        a visually hidden severity label, then the message. Both are read in their own scope."""
        notes = self.page.locator(REVIEW_NOTES)
        read = []
        for index in range(notes.count()):
            note = notes.nth(index)
            labels = note.locator(NOTE_SEVERITY).all_text_contents()
            message = note.locator(NOTE_CONTENT).evaluate(
                """content => {
                    const copy = content.cloneNode(true)
                    copy.querySelectorAll('.warn-box-severity').forEach(label => label.remove())
                    return copy.textContent
                }"""
            )
            read.append({
                "severity": " | ".join(label.strip().rstrip(":").strip() for label in labels),
                "message": " ".join(message.split()),
                "key": note.get_attribute("data-warn-id"),
            })  # fmt: skip
        logger.info(f"The review notes: {read}")
        return read

    @keyword('the review should show the empty choice as "${label}"')
    def check_blank_label(self, label):
        """The review labels an empty contest with BlankAnswer (ui-essentials BlankAnswer.tsx:33):
        "Blank ballot" for a wholly blank ballot (Question.tsx:489-491), otherwise the default
        "Blank Vote" (Question.tsx:509-515)."""
        shown = [text.strip() for text in self.page.locator(REVIEW_BLANK_LABEL).all_inner_texts()]
        if shown != [label]:
            raise AssertionError(f"The review labels the empty choice {shown}, expected [{label!r}]")

    @keyword("the review should note nothing")
    def check_no_review_notes(self):
        notes = self._review_notes()
        if notes:
            raise AssertionError(f"The review shows {len(notes)} note(s): {notes}")

    @keyword("the review should note")
    def check_review_note(self, **expected):
        """Exactly one note: `severity`, `message` and optionally `key` (the message key). The
        message quotes the OVCS text; another product's own wording is compared (P8)."""
        unknown = set(expected) - {"severity", "message", "key"}
        if unknown or not {"severity", "message"} <= set(expected):
            raise ValueError(f"Give severity= and message= (and optionally key=), not {sorted(expected)}")
        expected = dict(expected, message=seen.portal_text(expected["message"]))
        notes = self._review_notes()
        if len(notes) != 1:
            raise AssertionError(f"The review shows {len(notes)} notes, expected exactly 1: {notes}")
        (note,) = notes
        wrong = {part: note[part] for part, value in expected.items() if note[part] != value}
        if wrong:
            raise AssertionError(f"The review note reads {wrong}, expected { {p: expected[p] for p in wrong} }")

    @keyword("the review should list the contests")
    def check_review_contests(self, *titles):
        actual = [title.strip() for title in self.page.locator(REVIEW_CONTEST_TITLE).all_inner_texts()]
        if actual != list(titles):
            raise AssertionError(f"The review lists {actual}, expected {list(titles)}")

    @keyword("the review should list the contests, in any order")
    def check_review_contests_unordered(self, *titles):
        actual = [title.strip() for title in self.page.locator(REVIEW_CONTEST_TITLE).all_inner_texts()]
        if sorted(actual) != sorted(titles):
            raise AssertionError(f"The review lists {actual}, expected {sorted(titles)} in some order")
        logger.info(f"The review lists {actual}.")

    @keyword("the ballot ID shown on the review is noted")
    def note_review_id(self):
        shown = session.the_one(self.page.locator(REVIEW_BALLOT_ID), "The review's ballot ID")
        self.voter.review_id = seen.ballot_id(shown.inner_text())
        logger.info(f"The review shows ballot ID {self.voter.review_id}.")

    @keyword("the voter challenges the ballot and it opens")
    def challenge(self):
        voter = self.voter
        self.note_review_id()
        voter.challenge()
        voter.check_opens()
        voter.check_ballot_id()

    @keyword("the write-in should decode only with ${alphabet:base32|UTF-8}")
    def check_alphabet(self, alphabet):
        """After a verified opening and the expected name, read those numbers with the other alphabet."""
        (correct,) = self.voter.audit["contests"]
        if not correct["write_ins"]:
            raise AssertionError("The control needs a non-empty write-in")
        wrong = other_alphabet(self.voter.challenged, alphabet == "base32")
        alternate = self.voter._verify(wrong)
        if not alternate["decode_error"]:
            (decoded,) = alternate["contests"]
            if decoded["write_ins"] == correct["write_ins"]:
                raise AssertionError(f"The write-in still reads the same without {alphabet}")

    @keyword("the challenged ballot should read")
    def check_decoded(self, **expected):
        """Compare the given parts of the decoded contest: selected, ranks, flags, errors, alerts, write_ins."""
        audit = self.voter.audit
        if audit["decode_error"]:
            raise AssertionError(f"The ballot did not decode: {audit['decode_error']}")
        (contest,) = audit["contests"]
        rows = self.election.stored_rows("candidate", "id contest_id presentation")
        names = {row["id"]: settings.english_name(row) for row in rows if row["contest_id"] == contest["contest_id"]}
        reading = seen.decoded_reading(contest, names)
        logger.info("Decoded challenged ballot: " + "; ".join(f"{k}: {v}" for k, v in reading.items()))
        unknown = set(expected) - set(reading)
        if unknown:
            raise ValueError(f"Unknown parts {sorted(unknown)}; use {sorted(reading)}")
        wrong = {part: reading[part] for part, value in expected.items() if reading[part] != value}
        if wrong:
            raise AssertionError(f"The challenged ballot reads {wrong}, expected { {p: expected[p] for p in wrong} }")
        wanted = sorted(cid for cid, name in names.items() if name in _names(reading["selected"]))
        if sorted(contest["selected_candidate_ids"]) != wanted:
            raise AssertionError("The decoded selection is not the stored ids of the named candidates")

    @keyword("the voter returns to the election list")
    def back_to_list(self):
        self.voter.sign_in()

    # Cast

    @keyword("the voter casts the ballot from the review")
    def cast(self):
        self.page.locator(REVIEW_CAST).click()
        self.cast_seen = session.first_visible(
            self.page,
            {"the login form": LOGIN_BUTTON, "the cast confirmation": CONFIRM_OK, "the receipt": RECEIPT,
             "a cast error": CAST_ERROR},
        )
        logger.info(f"After Cast the voter met {self.cast_seen}.")

    @keyword("casting should lead to ${expected}")
    def check_cast(self, expected):
        if self.cast_seen != expected:
            raise AssertionError(f"Casting led to {self.cast_seen}, expected {expected}")

    @keyword("the voter signs in again to confirm the cast")
    def sign_in_again(self):
        username = self.election.voter(1)
        # A step-up login may keep the username and ask only for the password.
        fields = {"username": username} if self.page.locator('input[name="username"]').count() else {}
        # The synthetic census sets each voter's password to the username.
        session.keycloak_login(self.page, fields, username)
        # With maxAge=0 the realm can run both the basic username form and
        # the gold password-only step. Never resubmit the same login form.
        if fields:
            step = session.first_visible(self.page, {
                "receipt": RECEIPT,
                "login error": "#input-error, #kc-error-message",
                "gold password": 'form:not(:has(input[name="username"])) #kc-login',
            })
            if step == "login error":
                raise AssertionError("The realm refused the voter's sign-in before the gold step")
            if step == "gold password":
                session.keycloak_login(self.page, {}, username)
        self.page.locator(RECEIPT).wait_for(timeout=session.TRANSITION_MS)

    @keyword('the receipt for "${title}" should show a ballot ID')
    def read_receipt(self, title):
        self.page.locator(RECEIPT_ID).wait_for(timeout=session.TRANSITION_MS)
        self.receipts[title] = seen.ballot_id(self.page.locator(RECEIPT_ID).inner_text())
        logger.info(f"The receipt for {title} shows ballot ID {self.receipts[title]}.")

    def _scoped(self):
        return {"tenant": os.environ["SUPER_ADMIN_TENANT_ID"], "event": self.election.event}

    def _election_titles(self):
        """Stored election id to English title, in this tenant and this case's event. The
        election row has no name column: the title is in presentation.i18n."""
        rows = self.election.admin.query(ELECTIONS_QUERY, self._scoped())["rows"]
        return {row["id"]: settings.english_name(row) for row in rows}

    def _stored_by_election(self):
        """(election title, ballot_id, status, annotations) of every stored cast vote."""
        titles = self._election_titles()
        # OVCS keeps accepted ballots in its ballot box; `sequent_backend_cast_vote` is dropped.
        # BatteryElection.stored_ballots() reads them as each census voter sees them (release
        # 10.1: the administrator's accepted sequent_backend_cast_vote rows of census voters).
        rows = self.election.stored_ballots()
        return titles, [(titles.get(row["election_id"]), row["ballot_id"], row["status"],
                         row.get("ballot_id_source")) for row in rows]

    @keyword("the stored ballots should be")
    def check_stored_per_election(self, *expectations):
        """Each expectation reads `<election> holds <n> ballot(s)`, counted in the event's
        accepted ballot-box ballots, the voter's only ballots."""
        titles, stored = self._stored_by_election()
        counts = {}
        for title, *_ in stored:
            counts[title] = counts.get(title, 0) + 1
        wrong = []
        for expectation in expectations:
            found = re.fullmatch(r"(.+) holds (\d+) ballots?", expectation.strip())
            if not found:
                raise ValueError(f"Write {expectation!r} as '<election> holds <n> ballot(s)'")
            title, count = found.group(1), int(found.group(2))
            if title not in titles.values():
                raise ValueError(f"No stored election is titled {title!r}; the event has {sorted(titles.values())}")
            if counts.get(title, 0) != count:
                wrong.append(f"{title} holds {counts.get(title, 0)}, expected {count}")
        logger.info(f"Stored ballots per election: {counts or 'none'}")
        if wrong:
            raise AssertionError("; ".join(wrong))

    @keyword('the ballot stored for "${title}" should be the receipt\'s, cast through the ${channel} channel')
    def check_stored_channel(self, title, channel):
        """One ballot stored for the election, with the receipt's ID when the stored row carries
        the ballot box's own ID; and its one voter counted on `channel` and on no other. OVCS
        keeps the channel with the accepted ballot (`ballot_box_ballot.voting_channel`,
        electoral-log adapters/ballot_box.rs:139-148), read through BatteryElection's per-channel
        voter count of the election. Release 10.1 keeps it in the cast vote's annotations
        (windmill postgres/cast_vote.rs:138-147), which that same count reads there."""
        titles, stored = self._stored_by_election()
        mine = [(ballot_id, source) for owner, ballot_id, _, source in stored if owner == title]
        if len(mine) != 1:
            raise AssertionError(f"{title} stores {len(mine)} ballots, expected 1")
        ((ballot_id, source),) = mine
        if source == "box" and ballot_id != self.receipts[title]:
            raise AssertionError(f"{title} stores ballot {ballot_id}, the receipt shows {self.receipts[title]}")
        if source != "box":
            logger.info(f"The stored row of {title} carries the {source!r} ID, so the receipt is not compared with it.")
        (election_id,) = [i for i, t in titles.items() if t == title]
        counts = {name: int(count) for name, count in self.election.voters_by_channel(election_id).items() if int(count)}
        if counts != {channel: 1}:
            raise AssertionError(f"{title} counts voters per channel {counts}, expected {{{channel!r}: 1}}")
        logger.info(f"{title} stores one ballot, its voter counted on the {channel} channel only.")

    @keyword("the voting screen should still be open with no cast button")
    def check_still_voting(self):
        session.first_visible(self.page, {"voting": NEXT})
        if self.page.locator(REVIEW_CAST).count():
            raise AssertionError("A cast button is on the page after the refusal")

    @keyword("the event should store exactly the ballots on the receipts")
    def check_stored(self):
        rows = self.election.stored_ballots()
        hidden = [row for row in rows if row.get("ballot_id_source") != "box"]
        if hidden:
            raise AssertionError(
                f"{len(hidden)} stored row(s) carry no ballot-box ID, so they cannot be compared with the receipts"
            )
        stored = sorted((row["ballot_id"], row["status"]) for row in rows)
        expected = sorted((ballot_id, "valid") for ballot_id in self.receipts.values())
        if stored != expected:
            raise AssertionError(f"Stored ballots {stored}, expected {expected}")
