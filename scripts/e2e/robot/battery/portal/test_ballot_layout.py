# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import types
import unittest
from unittest import mock

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import settings
from scripts.e2e.robot.battery.portal import BallotLayout as layout


def election():
    document = fixtures.election_event("http://localhost:3000", "t")
    return types.SimpleNamespace(document=document, overlay=[])


class Fixture(unittest.TestCase):
    def setUp(self):
        self.election = election()
        patcher = mock.patch.object(layout, "BuiltIn")
        patcher.start().return_value.get_library_instance.return_value = self.election
        self.addCleanup(patcher.stop)
        self.library = layout.BallotLayout()

    def test_second_contest_has_its_own_ids_area_link_and_candidates(self):
        self.library.add_contest("Board seats", "Dan, Eve")
        document = self.election.document
        council, board = document["contests"]
        self.assertEqual(settings.english_name(board), "Board seats")
        self.assertNotEqual(council["id"], board["id"])
        self.assertNotEqual(council["external_id"], board["external_id"])
        self.assertEqual({link["contest_id"] for link in document["area_contests"]}, {council["id"], board["id"]})
        names = {settings.english_name(c): c["contest_id"] for c in document["candidates"]}
        self.assertEqual(names, {"Alice": council["id"], "Bob": council["id"], "Carol": council["id"],
                                 "Dan": board["id"], "Eve": board["id"]})
        self.assertEqual(len({c["id"] for c in document["candidates"]}), 5)

    def test_second_election_has_its_own_external_id_contest_and_candidates(self):
        self.library.add_election("School board", "Board seats", "Dan, Eve")
        document = self.election.document
        council, board = document["elections"]
        self.assertEqual(settings.english_name(board), "School board")
        self.assertEqual(settings.english_name(council), "City council")
        self.assertNotEqual(council["id"], board["id"])
        self.assertEqual(board["external_id"], f"{council['external_id']}-2")
        contests = {settings.english_name(c): c["election_id"] for c in document["contests"]}
        self.assertEqual(contests, {"Council seats": council["id"], "Board seats": board["id"]})

    def test_explicit_invalid_option_joins_the_named_contest(self):
        self.library.add_invalid_option("Council seats", "Invalid vote")
        option = self.election.document["candidates"][-1]
        self.assertEqual(settings.english_name(option), "Invalid vote")
        self.assertIs(option["presentation"]["is_explicit_invalid"], True)
        self.assertNotIn("invalid_vote_position", option["presentation"])
        self.assertIsNone(option["type"])


class Selection(unittest.TestCase):
    def check(self, contests, selection):
        voter = types.SimpleNamespace(audit={"contests": contests})
        election = types.SimpleNamespace(
            names={"a": "Alice", "b": "Bob", "d": "Dan"},
            stored_rows=lambda kind, fields: [
                {"id": "K", "presentation": {"i18n": {"en": {"name": "Council seats"}}}},
                {"id": "L", "presentation": {"i18n": {"en": {"name": "Board seats"}}}},
            ],
        )
        with mock.patch.object(layout, "BuiltIn") as builtin:
            builtin.return_value.get_library_instance.side_effect = (
                lambda name: voter if name == "PortalVoter" else election
            )
            layout.BallotLayout().check_selection(selection)

    @staticmethod
    def contest(identifier, chosen, **flags):
        return dict(contest_id=identifier, selected_candidate_ids=chosen, is_explicit_invalid=False,
                    is_blank_ballot=False, invalid_errors=[], **flags)

    def test_exact_selection_across_contests(self):
        self.check([self.contest("K", ["a"]), self.contest("L", ["d"])],
                   "Alice in Council seats, Dan in Board seats")

    def test_an_extra_candidate_fails(self):
        with self.assertRaises(AssertionError):
            self.check([self.contest("K", ["a", "b"])], "Alice in Council seats")

    def test_a_choice_in_another_contest_fails(self):
        with self.assertRaises(AssertionError):
            self.check([self.contest("K", ["a"]), self.contest("L", ["d"])], "Alice in Council seats")

    def test_an_invalid_contest_fails(self):
        with self.assertRaises(AssertionError):
            self.check([dict(self.contest("K", ["a"]), is_explicit_invalid=True)], "Alice in Council seats")


if __name__ == "__main__":
    unittest.main()


class ScriptedPage:
    """A voting page whose state moves on one step per wait: `states` lists, per step,
    the contest titles shown and whether the review's cast button is visible."""

    def __init__(self, states, warning=False):
        self.states, self.step, self.warning = states, 0, warning

    def _state(self):
        return self.states[min(self.step, len(self.states) - 1)]

    def wait_for_timeout(self, _ms):
        self.step += 1

    def locator(self, selector):
        _titles, review = self._state()
        visible = {
            layout.REVIEW_CAST: review,
            layout.NEXT_WARNING: self.warning,
            layout.NEXT: not review,
        }[selector]
        return types.SimpleNamespace(first=types.SimpleNamespace(is_visible=lambda: visible))


class AfterNext(unittest.TestCase):
    def outcome(self, page):
        library = layout.BallotLayout.__new__(layout.BallotLayout)
        with mock.patch.object(layout.BallotLayout, "page", page), \
             mock.patch.object(layout, "_texts", lambda p, s: p._state()[0] if s == layout.VOTING_CONTEST_TITLE else []):
            return library._after_next(["Council seats"])

    def test_the_review_after_a_slow_encryption_is_not_read_as_the_same_page(self):
        page = ScriptedPage([(["Council seats"], False)] * 5 + [([], True)])
        self.assertEqual(self.outcome(page), "review")

    def test_a_new_page_of_contests_is_the_next_page(self):
        page = ScriptedPage([(["Council seats"], False), (["Board seats"], False)])
        self.assertEqual(self.outcome(page), "page")

    def test_a_validation_dialog_is_reported(self):
        page = ScriptedPage([(["Council seats"], False)], warning=True)
        self.assertEqual(self.outcome(page), "warning")

    def test_a_page_that_never_moves_fails_with_what_it_shows(self):
        page = ScriptedPage([(["Council seats"], False)])
        clock = iter(range(0, 10_000, 30))
        with mock.patch.object(layout.time, "monotonic", lambda: next(clock)), \
             mock.patch.object(layout.session, "shown", return_value='{"dialogs": []}'):
            with self.assertRaisesRegex(AssertionError, r"Next stayed on the voting page of \['Council seats'\].*dialogs"):
                self.outcome(page)


class Candidate:
    """A candidate row whose checkbox follows clicks; `drops` unmarks another row on click."""

    def __init__(self, name, drops=None):
        self.name, self.checked, self.drops = name, False, drops

    def locator(self, selector):
        if selector == layout.ITEM_TITLE:
            return types.SimpleNamespace(inner_text=lambda: self.name, click=self.click)
        return types.SimpleNamespace(is_checked=lambda: self.checked)

    def click(self):
        self.checked = not self.checked
        if self.drops is not None:
            self.drops.checked = False


class VotingPage:
    def __init__(self, rows):
        self.rows = rows

    def locator(self, selector):
        assert selector == layout.VOTING_ITEM
        return types.SimpleNamespace(count=lambda: len(self.rows), nth=lambda index: self.rows[index])


class PageWalk(unittest.TestCase):
    def walk(self, rows, names):
        library = layout.BallotLayout.__new__(layout.BallotLayout)
        with mock.patch.object(layout.BallotLayout, "page", VotingPage(rows)), \
             mock.patch.object(layout, "_texts", return_value=["Council seats"]), \
             mock.patch.object(layout.session, "click"), \
             mock.patch.object(layout.BallotLayout, "_after_next", return_value="review"), \
             mock.patch.object(layout.BallotLayout, "_selection_controls", return_value="the page shows max 2"), \
             mock.patch.object(layout.BallotLayout, "_published_contests", return_value="the published max_votes 2"):
            library.select_through_pages(names)

    def test_both_marks_kept_reach_the_review(self):
        alice, bob = Candidate("Alice"), Candidate("Bob")
        self.walk([alice, bob], "Alice, Bob")
        self.assertTrue(alice.checked and bob.checked)

    def test_a_candidate_never_offered_fails_with_what_was_published(self):
        with self.assertRaisesRegex(AssertionError, r"Alice never appeared on the voting pages, which offered \['Bob', 'Carol'\]; the published max_votes 2"):
            self.walk([Candidate("Bob"), Candidate("Carol")], "Alice, Bob")

    def test_a_mark_lost_before_next_fails_with_the_page_controls(self):
        alice = Candidate("Alice")
        with self.assertRaisesRegex(AssertionError, r"After marking Alice, Bob only Bob stayed marked; the page shows max 2"):
            self.walk([alice, Candidate("Bob", drops=alice)], "Alice, Bob")


class Title:
    """A candidate title that becomes visible after `visible_after` waits, or never (None)."""

    def __init__(self, present=True, visible_after=None, toggle="false"):
        self.present, self.visible_after, self.toggle, self.waited = present, visible_after, toggle, 0

    @property
    def first(self):
        return self

    def count(self):
        return 1 if self.present else 0

    def is_visible(self):
        return self.visible_after is not None and self.waited >= self.visible_after

    def wait_for(self, state, timeout):
        assert state == "visible" and timeout == layout.session.ACTION_MS
        self.waited = self.visible_after if self.visible_after is not None else self.waited
        if not self.is_visible():
            raise TimeoutError("Timeout 30000ms exceeded.")

    def evaluate(self, script):
        assert script == layout.HIDDEN_BY
        return "its box is 971x22, outermost hidden ancestor li.candidate-item (display flex, visibility hidden)"

    def locator(self, selector):
        assert selector == layout.OWN_LIST_TOGGLE
        return types.SimpleNamespace(count=lambda: 1, get_attribute=lambda _name: self.toggle)


class CandidateVisibility(unittest.TestCase):
    def check(self, title, state):
        page = types.SimpleNamespace(
            locator=lambda selector, has_text=None: title if has_text else types.SimpleNamespace(
                all=lambda: [types.SimpleNamespace(get_attribute=lambda _name: title.toggle)]
            )
        )
        library = layout.BallotLayout.__new__(layout.BallotLayout)
        with mock.patch.object(layout.BallotLayout, "page", page):
            library.check_candidate_visible("Alice", state)

    def test_a_candidate_that_becomes_visible_after_a_transition_passes(self):
        self.check(Title(visible_after=3, toggle="true"), "visible")

    def test_a_candidate_that_stays_hidden_fails_with_what_hides_it(self):
        with self.assertRaisesRegex(AssertionError, r"Alice stayed hidden for 30s, expected visible; the list toggles read aria-expanded \['true'\]; its box is 971x22, outermost hidden ancestor li.candidate-item"):
            self.check(Title(visible_after=None, toggle="true"), "visible")

    def test_hidden_fails_when_the_candidate_is_absent(self):
        with self.assertRaisesRegex(AssertionError, "Alice is not on the voting screen, expected hidden"):
            self.check(Title(present=False), "hidden")

    def test_hidden_passes_when_present_and_hidden_in_a_collapsed_list(self):
        self.check(Title(visible_after=None, toggle="false"), "hidden")

    def test_hidden_fails_when_its_list_reads_expanded(self):
        with self.assertRaisesRegex(AssertionError, "Alice is not hidden in a collapsed list"):
            self.check(Title(visible_after=None, toggle="true"), "hidden")

    def test_hidden_fails_when_the_candidate_is_visible(self):
        with self.assertRaisesRegex(AssertionError, "Alice is not hidden in a collapsed list"):
            self.check(Title(visible_after=0, toggle="false"), "hidden")
