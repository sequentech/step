# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import unittest

from scripts.e2e.robot.battery.portal import VoterOptions as options


class Signature(unittest.TestCase):
    def test_no_signature(self):
        self.assertEqual(options.signature_reading({"config": {}}), "no voter signature")

    def test_signature_without_credential(self):
        ballot = {"voter_signing_pk": "pk", "voter_ballot_signature": "sig"}
        self.assertEqual(options.signature_reading(ballot), "a voter signature and no credential")

    def test_signature_with_credential(self):
        ballot = {"voter_signing_pk": "pk", "voter_ballot_signature": "sig", "voter_credential": {"k": 1}}
        self.assertEqual(options.signature_reading(ballot), "a voter signature and a credential")

    def test_a_key_without_its_signature_is_not_a_signature(self):
        self.assertEqual(options.signature_reading({"voter_signing_pk": "pk"}), "an incomplete voter signature")


class Receipt(unittest.TestCase):
    def test_no_receipt(self):
        self.assertEqual(options.receipt_reading({}, "FTBE-MHRX", "ab"), "no ballot box receipt")

    def test_the_receipt_for_the_reviewed_ballot(self):
        ballot = {"received_ballot": {"ballot_id": "FTBE-MHRX", "ballot_hash": "ab"}}
        self.assertEqual(options.receipt_reading(ballot, "FTBE-MHRX", "ab"),
                         "the ballot box's receipt for the review's ballot ID")

    def test_a_receipt_for_another_hash_is_told_apart(self):
        ballot = {"received_ballot": {"ballot_id": "FTBE-MHRX", "ballot_hash": "cd"}}
        self.assertEqual(options.receipt_reading(ballot, "FTBE-MHRX", "ab"), "a ballot box receipt for another ballot")


class PaperCell(unittest.TestCase):
    def test_number_and_name(self):
        self.assertEqual(options.paper_name(" 2. Bob "), (2, "Bob"))

    def test_a_cell_without_a_number_fails(self):
        with self.assertRaises(AssertionError):
            options.paper_name("Bob")


class SeenText(unittest.TestCase):
    def test_uppercase_transform_is_what_the_voter_sees(self):
        self.assertEqual(options.seen_as("1. Alice", "uppercase"), "1. ALICE")

    def test_no_transform_keeps_the_text(self):
        self.assertEqual(options.seen_as("1. Alice", "none"), "1. Alice")

    def test_an_unknown_transform_fails(self):
        with self.assertRaises(AssertionError):
            options.seen_as("1. Alice", "capitalize")


class PaperCells(unittest.TestCase):
    CELLS = [("1. Alice", "1. ALICE", "uppercase"), ("2. Bob", "2. BOB", "uppercase")]

    def test_cells_read_as_the_dom_names(self):
        self.assertEqual(options.paper_cells(self.CELLS), [(1, "Alice"), (2, "Bob")])

    def test_rendered_text_must_match_the_transform(self):
        with self.assertRaises(AssertionError):
            options.paper_cells([("1. Alice", "1. Alice", "uppercase")])

    def test_the_named_candidate_is_found(self):
        self.assertEqual(options.pick([(1, "Alice"), (2, "Bob")], "Alice"), 0)

    def test_a_missing_candidate_fails(self):
        with self.assertRaises(AssertionError):
            options.pick([(1, "ALICE"), (2, "Bob")], "Alice")

    def test_a_duplicated_candidate_fails(self):
        with self.assertRaises(AssertionError):
            options.pick([(1, "Alice"), (2, "Alice")], "Alice")

    def test_the_marks_must_be_exactly_the_choice(self):
        options.check_marks([(1, "Alice"), (2, "Bob")], [True, False], "Alice")
        for marks in ([False, False], [True, True], [False, True]):
            with self.assertRaises(AssertionError):
                options.check_marks([(1, "Alice"), (2, "Bob")], marks, "Alice")


class PaperToggle(unittest.TestCase):
    class Box:
        def __init__(self):
            self.calls = []

        def press(self, key):
            self.calls.append(("press", key))

        def click(self, **kwargs):
            self.calls.append(("click", kwargs))

    def test_a_cell_is_toggled_from_the_keyboard_not_by_a_click(self):
        # The cell's details summary sits over the invisible checkbox (PaperBallot.tsx:158-166,
        # :192-196): a click at its centre opens the details instead of marking.
        box = self.Box()
        options.toggle_paper(box)
        self.assertEqual(box.calls, [("press", "Space")])


class FakeLocator:
    def __init__(self, page, selector):
        self.page, self.selector = page, selector

    def wait_for(self, **kwargs):
        self.page.calls.append(("wait", self.selector, kwargs.get("state", "visible")))

    def count(self):
        self.page.calls.append(("count", self.selector))
        return 0

    @property
    def first(self):
        return self


class FakePage:
    def __init__(self):
        self.calls = []

        class Keyboard:
            def press(inner, key):
                self.calls.append(("press", key))

        self.keyboard = Keyboard()

    def locator(self, selector, **kwargs):
        return FakeLocator(self, selector)

    def evaluate(self, script):
        self.calls.append(("evaluate", "frames" if "requestAnimationFrame" in script else script))


class AbsenceAfterAnchor(unittest.TestCase):
    def test_an_absence_is_read_only_after_the_screen_and_a_render_settle(self):
        page = FakePage()
        options.settle(page, ".voting-screen .contest")
        self.assertEqual(page.calls, [("wait", ".voting-screen .contest", "visible"), ("evaluate", "frames")])

    def test_no_reminder_is_read_after_the_key_and_a_settled_render(self):
        page = FakePage()
        original = options.VoterOptions.page
        options.VoterOptions.page = property(lambda self: page)
        try:
            options.VoterOptions().check_no_screenshot_reminder()
        finally:
            options.VoterOptions.page = original
        kinds = [call[0] for call in page.calls]
        self.assertLess(kinds.index("press"), kinds.index("evaluate"))
        self.assertLess(kinds.index("evaluate"), max(i for i, k in enumerate(kinds) if k == "count"))


class CredentialIssuer(unittest.TestCase):
    def ballot(self):
        return {
            "voter_signing_pk": "pk",
            "voter_ballot_signature": "sig",
            "config": {"voter_credential_issuer": {"key_id": "voter-credential/issuer", "key_version": 3, "public_key": "KEY="}},
            "voter_credential": {
                "statement": {"voter_signing_pk": "pk", "issuer_key_id": "voter-credential/issuer", "issuer_key_version": 3},
                "signature": "s",
            },
        }

    def test_a_credential_from_the_test_issuer(self):
        self.assertEqual(options.credential_problems(self.ballot(), "KEY=\n"), [])

    def test_another_issuer_key_is_named(self):
        self.assertTrue(options.credential_problems(self.ballot(), "OTHER="))

    def test_a_statement_for_another_key_version_or_voter_key_is_named(self):
        ballot = self.ballot()
        ballot["voter_credential"]["statement"]["issuer_key_version"] = 2
        self.assertTrue(options.credential_problems(ballot, "KEY="))
        ballot = self.ballot()
        ballot["voter_credential"]["statement"]["voter_signing_pk"] = "other"
        self.assertTrue(options.credential_problems(ballot, "KEY="))

    def test_no_credential_is_a_problem(self):
        ballot = self.ballot()
        del ballot["voter_credential"]
        self.assertTrue(options.credential_problems(ballot, "KEY="))


if __name__ == "__main__":
    unittest.main()
