# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import os
import unittest
from unittest import mock

from scripts.e2e.journeys import fixtures
from scripts.e2e.robot.battery.common import product
from scripts.e2e.robot.battery.portal import instructions


def contest(max_votes, description="Vote for no more than 1", english=None, french="Votez pour au plus 1"):
    return {
        "max_votes": max_votes,
        "description": description,
        "presentation": {
            "i18n": {
                "en": {"name": "Mayor", "description": english if english is not None else description},
                "fr": {"name": "Maire", "description": french},
            }
        },
    }


# The OVCS wording comes from the voting portal's translations, which only an OVCS checkout has.
@unittest.skipUnless(product.FILE.read_text().strip() == "ovcs", "needs the OVCS voting portal translations")
@mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"})
class Instructions(unittest.TestCase):
    def test_the_inherited_instruction_follows_two_selections(self):
        document = {"contests": [contest(2)]}
        instructions.follow_selection_limits(document)
        (changed,) = document["contests"]
        self.assertEqual(changed["description"], "Vote for no more than 2")
        self.assertEqual(changed["presentation"]["i18n"]["en"]["description"], "Vote for no more than 2")
        self.assertEqual(changed["presentation"]["i18n"]["fr"]["description"], "Votez pour 2 au maximum")

    def test_one_selection_reads_as_the_ovcs_translation_says(self):
        document = {"contests": [contest(1)]}
        instructions.follow_selection_limits(document)
        self.assertEqual(document["contests"][0]["presentation"]["i18n"]["fr"]["description"], "Votez pour 1 au maximum")
        self.assertEqual(document["contests"][0]["description"], "Vote for no more than 1")

    def test_an_authored_description_is_kept(self):
        document = {"contests": [contest(2, "Choose one councillor.", french="Choisissez un conseiller.")]}
        instructions.follow_selection_limits(document)
        self.assertEqual(document["contests"][0]["description"], "Choose one councillor.")
        self.assertEqual(document["contests"][0]["presentation"]["i18n"]["fr"]["description"], "Choisissez un conseiller.")

    def test_wording_comes_from_the_ovcs_portal_translations(self):
        self.assertEqual(instructions.wording("en", 3), "Vote for no more than 3")
        self.assertEqual(instructions.wording("fr", 3), "Votez pour 3 au maximum")

    def test_contradictions_are_listed(self):
        document = {"contests": [contest(2, "Vote for no more than 1", french="Votez pour 2 au maximum")]}
        self.assertEqual(
            instructions.contradictions(document),
            ["Mayor: description says 1, max_votes is 2", "Mayor: en description says 1, max_votes is 2"],
        )

    def test_the_fixture_contest_is_consistent_once_followed(self):
        document = fixtures.council_event("http://127.0.0.1:3000", "unit")
        for item in document["contests"]:
            item["max_votes"] = 2
        self.assertNotEqual(instructions.contradictions(document), [])
        instructions.follow_selection_limits(document)
        self.assertEqual(instructions.contradictions(document), [])


@mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"})
class ReleaseInstructions(unittest.TestCase):
    """Release 10.1 has no voteForNoMoreThan translation: the fixture's own wording is used."""

    def test_wording_is_the_fixtures_own(self):
        self.assertEqual(instructions.wording("en", 2), "Vote for no more than 2")
        self.assertEqual(instructions.wording("fr", 3), "Votez pour au plus 3")

    def test_the_inherited_instruction_follows_two_selections(self):
        document = {"contests": [contest(2)]}
        instructions.follow_selection_limits(document)
        (changed,) = document["contests"]
        self.assertEqual(changed["description"], "Vote for no more than 2")
        self.assertEqual(changed["presentation"]["i18n"]["en"]["description"], "Vote for no more than 2")
        self.assertEqual(changed["presentation"]["i18n"]["fr"]["description"], "Votez pour au plus 2")
        self.assertEqual(instructions.contradictions(document), [])

    def test_an_authored_description_is_kept(self):
        document = {"contests": [contest(2, "Choose one councillor.", french="Choisissez un conseiller.")]}
        instructions.follow_selection_limits(document)
        self.assertEqual(document["contests"][0]["description"], "Choose one councillor.")


if __name__ == "__main__":
    unittest.main()
