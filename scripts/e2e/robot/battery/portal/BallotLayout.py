# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the release voting portal shows for read-back-only ballot presentation fields.

Fixture steps extend the case's own event before import (a second contest, an
explicit invalid option); page steps read the start and voting screens of the
browser session PortalVoter opened. Selectors and their release source lines are
listed in README.md.
"""

import copy
import uuid

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import browser_session as session

START_TITLE = ".screen-title-text"
START_DESCRIPTION = ".screen-description"
START_BUTTON = ".start-voting-button"
DECLARATION = ".security-confirmation-checkbox"
CLICK_TO_VOTE = ".election-item .click-to-vote-button"
ELECTION_ITEM = ".election-item"
ELECTION_TITLE = ".election-item .election-title"
VOTING_SCREEN = ".voting-screen"
VOTING_CONTEST_TITLE = ".voting-screen .contest .contest-title-text"
CONTEST_DESCRIPTION = ".voting-screen .contest .contest-description"
VOTING_ITEM = ".voting-screen .contest .candidate-item"
ITEM_TITLE = ".candidate-title"
ITEM_INPUT = "input.candidate-input"
NEXT = ".voting-screen .next-button"
BACK = ".voting-screen .back-button"
REVIEW_CAST = ".review-screen .cast-ballot-button"
NEXT_WARNING = ".ballot-validation-dialog .dialog-paper"
INVALID_TOP = ".voting-screen .candidates-top-blank-invalid .candidate-title"
INVALID_BOTTOM = ".voting-screen .candidates-bottom-blank-invalid .candidate-title"
LIST_TOGGLE = ".voting-screen .candidates-list-toggle"
LIST_CHECKBOX = ".voting-screen .candidates-list-checkbox"
LIST_TITLE = ".voting-screen .candidates-list-title"
SUBTYPE_TITLE = ".voting-screen .candidates-subtype-title"
SINGLES = ".voting-screen .candidates-singles-container"
ROUND_ICON = ".candidate-unchecked-icon, .candidate-checked-icon"


def _texts(page, selector):
    return [text.strip() for text in page.locator(selector).all_inner_texts()]


def _names(text):
    return [name.strip() for name in text.split(",") if name.strip()]


@library(scope="TEST")
class BallotLayout:
    """Keywords for the presentation companions; see ballot-layout.robot."""

    def __init__(self):
        self.pages = []
        self.visits = []
        self.visited_candidates = []

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    @property
    def page(self):
        return BuiltIn().get_library_instance("PortalVoter").page

    # Fixture

    def _contest(self, name):
        (contest,) = [c for c in self.election.document["contests"] if settings.english_name(c) == name]
        return contest

    def _new_candidate(self, contest, name):
        candidate = copy.deepcopy(self.election.document["candidates"][0])
        candidate.update(id=str(uuid.uuid4()), contest_id=contest["id"], type=None)
        candidate["presentation"] = {key: value for key, value in candidate["presentation"].items()
                                     if key not in ("is_explicit_invalid", "invalid_vote_position", "subtype")}
        fixtures.set_name(candidate, name)
        self.election.document["candidates"].append(candidate)
        return candidate

    @keyword('a second contest "${name}" for ${names}')
    def add_contest(self, name, names):
        document = self.election.document
        first = document["contests"][0]
        contest = copy.deepcopy(first)
        number = len(document["contests"]) + 1
        contest.update(id=str(uuid.uuid4()), external_id=f"{first['external_id'] or 'contest'}-{number}")
        fixtures.set_name(contest, name)
        document["contests"].append(contest)
        link = copy.deepcopy(document["area_contests"][0])
        link.update(id=str(uuid.uuid4()), contest_id=contest["id"])
        document["area_contests"].append(link)
        for candidate in _names(names):
            self._new_candidate(contest, candidate)
        self.election.overlay.append((f"contest {name}", "(added)", f"candidates {names}"))

    @keyword('a second election "${election}" with a contest "${contest}" for ${names}')
    def add_election(self, election, contest, names):
        document = self.election.document
        first = document["elections"][0]
        second = copy.deepcopy(first)
        number = len(document["elections"]) + 1
        second.update(id=str(uuid.uuid4()), external_id=f"{first['external_id']}-{number}")
        fixtures.set_name(second, election)
        document["elections"].append(second)
        self.add_contest(contest, names)
        document["contests"][-1]["election_id"] = second["id"]
        self.election.overlay.append((f"election {election}", "(added)", f"contest {contest}"))

    @keyword("the administrator prepares the event and opens online voting in every election")
    def prepare_and_open_all(self):
        election = self.election
        election.key_ceremony()
        election.publish()
        count = len(election.elections)
        election.client.wait_until(
            f"{count} published ballot styles",
            lambda: len(election.published_styles()) == count, timeout=300,
        )
        election.step(
            "update-event-voting-status", "--election-event-id", election.event,
            "--voting-status", "OPEN", "--voting-channel", "ONLINE",
        )  # fmt: skip
        statuses = [(row["status"] or {}).get("voting_status")
                    for row in election.stored_rows("election", "status")]
        if statuses != ["OPEN"] * count:
            raise AssertionError(f"Election online statuses {statuses}, expected all OPEN")

    @keyword('the contest ${contest} offers an explicit invalid option "${name}"')
    def add_invalid_option(self, contest, name):
        candidate = self._new_candidate(self._contest(contest), name)
        candidate["presentation"]["is_explicit_invalid"] = True
        self.election.overlay.append(
            (f"candidate {name}", "presentation.is_explicit_invalid", True)
        )

    # Election list

    @keyword("the election list should read")
    def check_election_list(self, *titles):
        session.first_visible(self.page, {"list": ELECTION_TITLE})
        actual = _texts(self.page, ELECTION_TITLE)
        if actual != list(titles):
            raise AssertionError(f"The election list reads {actual}, expected {list(titles)}")

    @keyword('the voter opens the election "${title}"')
    def open_election(self, title):
        item = self.page.locator(ELECTION_ITEM).filter(
            has=self.page.locator(".election-title", has_text=title)
        )
        if item.count() != 1:
            raise AssertionError(f"{item.count()} elections are titled {title!r}")
        item.locator(".click-to-vote-button").click()
        session.first_visible(self.page, {"start": START_BUTTON})

    # Start screen

    @keyword('the start screen title should read "${text}"')
    def check_start_title(self, text):
        actual = self.page.locator(START_TITLE).inner_text().strip()
        if actual != text:
            raise AssertionError(f"The start screen title reads {actual!r}, expected {text!r}")

    @keyword('the start screen description should read "${text}"')
    def check_start_description(self, text):
        actual = _texts(self.page, START_DESCRIPTION)
        if actual != [text]:
            raise AssertionError(f"The start screen description reads {actual}, expected {[text]}")

    @keyword("the start screen should ask for the declaration before voting")
    def check_declaration_required(self):
        if not self.page.locator(DECLARATION).is_visible():
            raise AssertionError("No declaration checkbox on the start screen")
        if self.page.locator(START_BUTTON).is_enabled():
            raise AssertionError("Start Voting is enabled before the declaration is ticked")

    @keyword("the start screen should let the voter start without a declaration")
    def check_no_declaration(self):
        if self.page.locator(DECLARATION).count():
            raise AssertionError("The start screen shows a declaration checkbox")
        if not self.page.locator(START_BUTTON).is_enabled():
            raise AssertionError("Start Voting is disabled")

    # Voting screen

    @keyword("the voting page should show the contests ${titles}")
    def check_page_contests(self, titles):
        actual = _texts(self.page, VOTING_CONTEST_TITLE)
        if actual != _names(titles):
            raise AssertionError(f"The voting page shows {actual}, expected {_names(titles)}")

    @keyword('the council contest description should read "${text}"')
    def check_contest_description(self, text):
        actual = _texts(self.page, CONTEST_DESCRIPTION)
        if actual != [text]:
            raise AssertionError(f"The contest description reads {actual}, expected {[text]}")

    @keyword("the council contest should show no description")
    def check_no_contest_description(self):
        actual = _texts(self.page, CONTEST_DESCRIPTION)
        if actual:
            raise AssertionError(f"The contest description reads {actual}, expected none")

    @keyword("the candidates should show ${shape} checkboxes")
    def check_checkbox_shape(self, shape):
        items = self.page.locator(VOTING_ITEM)
        total = items.count()
        rounded = sum(1 for index in range(total) if items.nth(index).locator(ROUND_ICON).count())
        actual = "round" if total and rounded == total else "square" if rounded == 0 else f"mixed ({rounded} of {total} round)"
        if actual != shape:
            raise AssertionError(f"The candidates show {actual} checkboxes, expected {shape}")

    @keyword("the candidate column count should be ${count}")
    def check_columns(self, count):
        singles = session.the_one(self.page.locator(SINGLES), "The candidate list")
        actual = singles.evaluate("element => getComputedStyle(element).columnCount")
        if actual != count:
            raise AssertionError(f"The candidates are laid out with column-count {actual}, expected {count}")

    @keyword("the voter opens the voting screen ${times:\\d+} times from the start screen")
    def visit_voting_screen(self, times):
        """Record the list headings and candidates, then go back to the start screen and start again."""
        voter = BuiltIn().get_library_instance("PortalVoter")
        self.visits = []
        self.visited_candidates = []
        for visit in range(int(times)):
            if visit:
                self.page.locator(BACK).click()
                session.first_visible(self.page, {"start": START_BUTTON})
                voter.start_voting()
            session.first_visible(self.page, {"lists": LIST_TITLE})
            self.visits.append(_texts(self.page, LIST_TITLE))
            self.visited_candidates.append(_texts(self.page, f"{VOTING_ITEM} {ITEM_TITLE}"))
        logger.info(f"List headings per visit: {self.visits}")
        logger.info(f"Candidates per visit: {self.visited_candidates}")

    @keyword("every visit should list")
    def check_every_visit(self, *titles):
        wrong = [visit for visit in self.visits if visit != list(titles)]
        if wrong or not self.visits:
            raise AssertionError(f"Visits listed {self.visits}, expected {list(titles)} every time")

    @keyword("every visit should list, in any order")
    def check_every_visit_unordered(self, *titles):
        wrong = [visit for visit in self.visits if sorted(visit) != sorted(titles)]
        if wrong or not self.visits:
            raise AssertionError(f"Visits listed {self.visits}, expected {sorted(titles)} in some order")

    @keyword("the visits should have shown at least ${count:\\d+} different orders")
    def check_orders_seen(self, count):
        orders = {tuple(visit) for visit in self.visits}
        if len(orders) < int(count):
            raise AssertionError(f"{len(self.visits)} visits showed {len(orders)} order(s): {sorted(orders)}")
        logger.info(f"{len(self.visits)} visits showed {len(orders)} different orders.")

    @keyword("every visit should list the candidates ${names} in one order")
    def check_candidates_one_order(self, names):
        orders = {tuple(visit) for visit in self.visited_candidates}
        if len(orders) != 1 or sorted(next(iter(orders))) != sorted(_names(names)):
            raise AssertionError(f"Visits listed the candidates as {sorted(orders)}, expected {names} in one order")

    @keyword("the visits should have listed the candidates ${names} in at least ${count:\\d+} different orders")
    def check_candidate_orders(self, names, count):
        orders = {tuple(visit) for visit in self.visited_candidates}
        if any(sorted(order) != sorted(_names(names)) for order in orders):
            raise AssertionError(f"Visits listed the candidates as {sorted(orders)}, expected {names}")
        if len(orders) < int(count):
            raise AssertionError(f"{len(self.visited_candidates)} visits showed {len(orders)} candidate order(s)")
        logger.info(f"{len(self.visited_candidates)} visits showed {len(orders)} candidate orders.")

    @keyword("the voter selects ${names} on each page until the review")
    def select_through_pages(self, names):
        wanted = set(_names(names))
        self.pages = []
        for _ in range(10):
            self.pages.append(_texts(self.page, VOTING_CONTEST_TITLE))
            items = self.page.locator(VOTING_ITEM)
            for index in range(items.count()):
                item = items.nth(index)
                title = item.locator(ITEM_TITLE)
                if title.inner_text().strip() in wanted and not item.locator(ITEM_INPUT).is_checked():
                    title.click()
                    if not item.locator(ITEM_INPUT).is_checked():
                        raise AssertionError(f"Could not select {title.inner_text().strip()}")
            first_title = self.pages[-1][:1]
            self.page.locator(NEXT).click()
            reached = session.first_visible(
                self.page, {"review": REVIEW_CAST, "warning": NEXT_WARNING, "page": NEXT}
            )
            if reached == "warning":
                raise AssertionError("A warning appeared at Next")
            if reached == "review":
                logger.info(f"Voting pages: {self.pages}")
                return
            if _texts(self.page, VOTING_CONTEST_TITLE)[:1] == first_title:
                raise AssertionError("Next stayed on the same voting page")
        raise AssertionError("The review did not appear after ten voting pages")

    @keyword("the voting pages should have shown ${pages}")
    def check_pages(self, pages):
        expected = [_names(page) for page in pages.split(" then ")]
        if self.pages != expected:
            raise AssertionError(f"The voting pages showed {self.pages}, expected {expected}")

    @keyword("the voter goes back from the first voting page")
    def go_back(self):
        self.page.locator(BACK).click()
        self.landed = session.first_visible(
            self.page, {"the start screen": START_BUTTON, "the election list": CLICK_TO_VOTE}
        )

    @keyword("the voter should be on ${place}")
    def check_landing(self, place):
        if self.landed != place:
            raise AssertionError(f"Back led to {self.landed}, expected {place}")

    @keyword("the explicit invalid option should be listed at the ${place} of the contest")
    def check_invalid_place(self, place):
        top, bottom = _texts(self.page, INVALID_TOP), _texts(self.page, INVALID_BOTTOM)
        actual = "top" if top and not bottom else "bottom" if bottom and not top else f"top {top}, bottom {bottom}"
        if actual != place:
            raise AssertionError(f"The explicit invalid option is at the {actual}, expected the {place}")

    @keyword("the candidate list toggle should be ${state}")
    def check_toggle(self, state):
        toggles = self.page.locator(LIST_TOGGLE)
        if not toggles.count():
            actual = "absent"
        else:
            actual = {"true": "expanded", "false": "collapsed"}[toggles.first.get_attribute("aria-expanded")]
        if actual != state:
            raise AssertionError(f"The list toggle is {actual}, expected {state}")

    @keyword("${name} should be ${state} on the voting screen")
    def check_candidate_visible(self, name, state):
        title = self.page.locator(f"{VOTING_ITEM} {ITEM_TITLE}", has_text=name).first
        actual = "visible" if title.is_visible() else "hidden"
        if actual != state:
            raise AssertionError(f"{name} is {actual}, expected {state}")

    @keyword("the voter expands the candidate lists")
    def expand(self):
        toggles = self.page.locator(LIST_TOGGLE)
        for index in range(toggles.count()):
            if toggles.nth(index).get_attribute("aria-expanded") == "false":
                toggles.nth(index).click()

    @keyword("the candidate list should ${verb} a checkbox of its own")
    def check_list_checkbox(self, verb):
        present = self.page.locator(LIST_CHECKBOX).count() > 0
        if present != (verb == "have"):
            raise AssertionError(f"The list checkbox is {'present' if present else 'absent'}")

    @keyword("the candidate list headings should read")
    def check_list_titles(self, *titles):
        actual = _texts(self.page, LIST_TITLE)
        if actual != list(titles):
            raise AssertionError(f"List headings read {actual}, expected {list(titles)}")

    @keyword("the subtype headings should read")
    def check_subtype_titles(self, *titles):
        actual = _texts(self.page, SUBTYPE_TITLE)
        if actual != list(titles):
            raise AssertionError(f"Subtype headings read {actual}, expected {list(titles)}")

    # Challenged ballot

    @keyword("the challenged ballot should select exactly ${selection}")
    def check_selection(self, selection):
        """`selection` reads "Alice in Council seats, Dan in Board seats"; every other contest empty."""
        audit = BuiltIn().get_library_instance("PortalVoter").audit
        contests = {row["id"]: settings.english_name(row)
                    for row in self.election.stored_rows("contest", "id presentation")}
        names = self.election.names
        expected = {}
        for part in _names(selection):
            candidate, _, contest = part.partition(" in ")
            expected.setdefault(contest.strip(), []).append(candidate.strip())
        actual = {}
        for contest in audit["contests"]:
            chosen = [names[i] for i in contest["selected_candidate_ids"]]
            if chosen:
                actual[contests[contest["contest_id"]]] = sorted(chosen)
            if contest["is_explicit_invalid"] or contest["is_blank_ballot"] or contest["invalid_errors"]:
                raise AssertionError(f"{contests[contest['contest_id']]} decodes as blank or invalid")
        expected = {contest: sorted(chosen) for contest, chosen in expected.items()}
        if actual != expected:
            raise AssertionError(f"The challenged ballot selects {actual}, expected {expected}")
        logger.info(f"The challenged ballot selects the stored candidate ids of {expected}.")
