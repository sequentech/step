# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the release voting portal does with a ballot the voter marks, through ordinary voter actions.

Fixture steps give one event several elections, each with its own contest, so one import, key
ceremony and publication serve every value of a setting. Page steps mark the options the
configured voting screen offers, press Next, answer the validation dialog the portal shows,
and challenge or cast the ballot. The challenged ballot is opened outside the portal with
battery_audit_ballot and read by stored candidate ids; a cast ballot is never opened.
"""

import re

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import observations as seen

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
REVIEW_CONTEST_TITLE = ".review-screen .contest .contest-title-text"
START_BUTTON = ".start-voting-button"
DECLINE_BUTTON = ".decline-to-vote-button"
LOGIN_BUTTON = "#kc-login"
CONFIRM_OK = ".confirm-cast-ballot-dialog .ok-button"
RECEIPT = ".confirmation-screen"
RECEIPT_ID = ".confirmation-screen .ballot-id-value-desktop"


def _names(text):
    if text.strip() == "nobody":
        return []
    return [name.strip() for name in text.split(",") if name.strip()]


@library(scope="TEST")
class BallotBehaviour:
    """Keywords for ballot-behaviour.robot and the marking companions of ballot-layout.robot."""

    def __init__(self):
        self.titled = []
        self.next_seen = None
        self.cast_seen = None
        self.receipts = {}

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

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

    def _election_for(self, title):
        """Name the event's first election and contest, or add another election with its own contest."""
        document = self.election.document
        contest = f"{title} seats"
        if not self.titled:
            fixtures.set_name(document["elections"][0], title)
            fixtures.set_name(document["contests"][0], contest)
            self.election.overlay.append(("election", "(renamed)", title))
        else:
            self.layout.add_election(title, contest, "Alice, Bob, Carol")
        self.titled.append(title)
        (election,) = [e for e in document["elections"] if settings.english_name(e) == title]
        return election, self.layout._contest(contest)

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
        self.page.locator(NEXT).click()
        reached = session.first_visible(self.page, {"review": REVIEW_CAST, "dialog": NEXT_DIALOG})
        if reached == "review":
            self.next_seen = seen.next_outcome(None, False)
        else:
            paper = session.the_one(self.page.locator(NEXT_DIALOG), "The validation dialog")
            title = paper.locator(DIALOG_TITLE).inner_text().strip()
            self.next_seen = seen.next_outcome(title, paper.locator(".cancel-button").count() > 0)
        logger.info(f"Next led to {self.next_seen}.")

    @keyword("Next should lead to ${expected}")
    def check_next(self, expected):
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

    @keyword("the review should note ${text}")
    def check_review_notes(self, text):
        notes = [note.strip() for note in self.page.locator(REVIEW_NOTES).all_inner_texts()]
        expected = [] if text == "nothing" else [text.strip('"')]
        if notes != expected:
            raise AssertionError(f"The review notes {notes}, expected {expected}")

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

    @keyword("the voter challenges the ballot and it opens")
    def challenge(self):
        voter = self.voter
        voter.review_id = seen.ballot_id(self.page.locator(REVIEW_BALLOT_ID).inner_text())
        voter.challenge()
        voter.check_opens()
        voter.check_ballot_id()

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
            {"the login form": LOGIN_BUTTON, "the cast confirmation": CONFIRM_OK, "the receipt": RECEIPT},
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
        self.page.locator(RECEIPT).wait_for(timeout=session.TRANSITION_MS)

    @keyword('the receipt for "${title}" should show a ballot ID')
    def read_receipt(self, title):
        self.page.locator(RECEIPT_ID).wait_for(timeout=session.TRANSITION_MS)
        self.receipts[title] = seen.ballot_id(self.page.locator(RECEIPT_ID).inner_text())
        logger.info(f"The receipt for {title} shows ballot ID {self.receipts[title]}.")

    @keyword("the event should store exactly the ballots on the receipts")
    def check_stored(self):
        rows = self.election.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_cast_vote(where: {election_event_id: {_eq: $event}}) {
                ballot_id status
              }
            }""",
            {"event": self.election.event},
        )["rows"]
        stored = sorted((row["ballot_id"], row["status"]) for row in rows)
        expected = sorted((ballot_id, "valid") for ballot_id in self.receipts.values())
        if stored != expected:
            raise AssertionError(f"Stored ballots {stored}, expected {expected}")
