# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Every class the browser libraries select is a class the checkout's voter screens render.

Read from the checkout's source (voting portal, ui-essentials) and the Keycloak voting theme, so
a selector copied from another release that the product never renders fails here, offline. A
library's `BY_PRODUCT` names the selectors only one product renders; those of the other product
are left out (the checkout's product is scripts/e2e/product, not STEP_E2E_PRODUCT: the source
on disk is that product's).
"""

import importlib
import os
import re
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.robot.battery.common import product as products

PORTAL = Path(__file__).parent
ROOT = PORTAL.parents[4]
LIBRARIES = ("PortalVoter.py", "BallotLayout.py", "BallotBehaviour.py", "browser_session.py")
UI_SOURCES = (
    ROOT / "packages/voting-portal/src",
    ROOT / "packages/ui-essentials/src",
    ROOT / "packages/keycloak-extensions/sequent-theme/src/main/resources/theme",
)
# Classes a library names only to report a page, never to act or assert: Keycloak and
# PatternFly error boxes of other theme versions, read by `login_error` when present.
DIAGNOSTIC_ONLY = {"kc-feedback-text", "pf-c-alert__title", "pf-v5-c-alert__title", "alert-error"}
# `.name` in a selector string: a class. Ids (#x), attributes and pseudo-classes are not read.
CLASS = re.compile(r"(?<![\w-])\.([a-z][a-z0-9_]*-[a-z0-9_-]*[a-z0-9])")
STRING = re.compile(r'"((?:[^"\\\n]|\\.)*)"')


def selector_classes(source):
    """Classes in the string literals of a Python source that look like CSS selectors."""
    found = set()
    for literal in STRING.findall(source):
        if " " in literal.strip() and not literal.lstrip().startswith((".", "#", "input", "[")):
            if not re.search(r"\.[a-z]+-[a-z]", literal):
                continue
        found.update(CLASS.findall(literal))
    return found


def checkout():
    return products.FILE.read_text().strip()


def other_product_classes():
    """Classes only another product's `BY_PRODUCT` selectors name: not this product's, and not
    in a library's other module-level selector constants."""
    mine, theirs = set(), set()
    for name in LIBRARIES:
        module = importlib.import_module(f"scripts.e2e.robot.battery.portal.{name[:-3]}")
        for owner, selectors in getattr(module, "BY_PRODUCT", {}).items():
            found = set().union(*(selector_classes(f'"{css}"') for css in selectors.values()))
            (mine if owner == checkout() else theirs).update(found)
        for key, value in vars(module).items():
            if isinstance(value, str) and not key.startswith("__"):
                mine.update(selector_classes(f'"{value}"'))
    return theirs - mine


def rendered_classes():
    text = []
    for base in UI_SOURCES:
        for path in base.rglob("*"):
            if path.suffix in (".tsx", ".ts", ".ftl", ".js") and ".test." not in path.name and ".stories." not in path.name:
                text.append(path.read_text(encoding="utf-8", errors="replace"))
    return "\n".join(text)


class SelectorsOnOvcs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rendered = rendered_classes()

    def test_every_selected_class_is_rendered_by_the_checkouts_voter_screens(self):
        missing = []
        skipped = DIAGNOSTIC_ONLY | other_product_classes()
        for name in LIBRARIES:
            for css in sorted(selector_classes((PORTAL / name).read_text()) - skipped):
                if not re.search(rf"(?<![\w-]){re.escape(css)}(?![\w-])", self.rendered):
                    missing.append(f"{name}: .{css}")
        self.assertEqual(missing, [])

    def test_a_class_from_another_release_is_caught(self):
        foreign = "slate-dialog-paper" if checkout() == "ovcs" else "slate-apply-status"
        source = f'PAPER = ".unfilled-contests-dialog .{foreign}"'
        self.assertEqual(selector_classes(source), {"unfilled-contests-dialog", foreign})
        self.assertNotRegex(self.rendered, rf"(?<![\w-]){foreign}(?![\w-])")
        self.assertIn(foreign, other_product_classes())

    def test_the_unfilled_positions_dialog_is_the_shared_dialog_on_ovcs(self):
        from scripts.e2e.robot.battery.portal import PortalVoter

        if checkout() == "ovcs":
            source = (ROOT / "packages/voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx").read_text()
            self.assertIn('styled(Dialog)', source)
            self.assertIn('className="unfilled-contests-dialog"', source)
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "ovcs"}):
            self.assertEqual(PortalVoter.dialog_paper("unfilled"), ".unfilled-contests-dialog .dialog-paper")
            self.assertEqual(PortalVoter.dialog_paper("confirm"), ".confirm-cast-ballot-dialog .dialog-paper")

    def test_the_unfilled_positions_dialog_is_a_slate_dialog_on_release(self):
        from scripts.e2e.robot.battery.portal import PortalVoter

        if checkout() == "release-10.1":
            source = (ROOT / "packages/voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx").read_text()
            self.assertIn("<SlateDialog", source)
        with mock.patch.dict(os.environ, {"STEP_E2E_PRODUCT": "release-10.1"}):
            self.assertEqual(PortalVoter.dialog_paper("unfilled"), ".unfilled-contests-dialog .slate-dialog-paper")
            self.assertEqual(PortalVoter.dialog_paper("confirm"), ".confirm-cast-ballot-dialog .dialog-paper")


if __name__ == "__main__":
    unittest.main()
