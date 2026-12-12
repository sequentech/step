# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Every class the browser libraries select is a class the OVCS voter screens render.

Read from the OVCS source (voting portal, ui-essentials) and the Keycloak voting theme, so a
selector copied from another release that OVCS never renders fails here, offline.
"""

import re
import unittest
from pathlib import Path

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

    def test_every_selected_class_is_rendered_by_the_ovcs_voter_screens(self):
        missing = []
        for name in LIBRARIES:
            for css in sorted(selector_classes((PORTAL / name).read_text()) - DIAGNOSTIC_ONLY):
                if not re.search(rf"(?<![\w-]){re.escape(css)}(?![\w-])", self.rendered):
                    missing.append(f"{name}: .{css}")
        self.assertEqual(missing, [])

    def test_a_class_from_another_release_is_caught(self):
        source = 'PAPER = ".unfilled-contests-dialog .slate-dialog-paper"'
        self.assertEqual(selector_classes(source), {"unfilled-contests-dialog", "slate-dialog-paper"})
        self.assertNotRegex(self.rendered, r"(?<![\w-])slate-dialog-paper(?![\w-])")

    def test_the_unfilled_positions_dialog_is_the_shared_dialog_on_ovcs(self):
        from scripts.e2e.robot.battery.portal import PortalVoter

        source = (ROOT / "packages/voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx").read_text()
        self.assertIn('styled(Dialog)', source)
        self.assertIn('className="unfilled-contests-dialog"', source)
        self.assertEqual(PortalVoter.DIALOG_PAPER["unfilled"], ".unfilled-contests-dialog .dialog-paper")


if __name__ == "__main__":
    unittest.main()
