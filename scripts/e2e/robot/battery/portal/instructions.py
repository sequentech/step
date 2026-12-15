# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Contest instruction text that agrees with the contest's selection limit.

The fixture contest carries the free-text description "Vote for no more than 1" (and its
French translation). The OVCS portal shows that description as written
(ui-essentials `ballot/Question.tsx`, `.contest-description`), so a case that raises
`max_votes` would show a voter an instruction that contradicts the ballot. Before import,
each inherited instruction is rewritten in the OVCS portal's own wording for the
contest's maximum (`contest.paperBallot.voteForNoMoreThan` in
`packages/voting-portal/src/translations/<lang>.ts`). A description a case authored
itself is never touched.

Release 10.1 has no `voteForNoMoreThan` translation (its portal shows the same
`.contest-description`, voting-portal components/Question/Question.tsx). There the inherited
instruction is rewritten in the fixture's own wording for the contest's maximum instead, the
text 10.1's own PC-08 authored by hand.
"""

import re
from pathlib import Path

from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common.product import is_ovcs

TRANSLATIONS = Path(__file__).resolve().parents[5] / "packages/voting-portal/src/translations"
# The fixture's inherited instruction, in the languages it carries.
INHERITED = {
    "en": re.compile(r"^Vote for no more than (\d+)$"),
    "fr": re.compile(r"^(?:Votez pour au plus (\d+)|Votez pour (\d+) au maximum)$"),
}
# The fixture's own wording (packages/voting-load/fixtures/election.json), used where the
# portal has no instruction translation (release 10.1).
FIXTURE_WORDING = {"en": "Vote for no more than {count}", "fr": "Votez pour au plus {count}"}


def wording(language, count):
    """`contest.paperBallot.voteForNoMoreThan_other` of the OVCS portal, for `count`.
    Release 10.1: the fixture's own wording (FIXTURE_WORDING), for `count`."""
    if not is_ovcs():
        return FIXTURE_WORDING[language].format(count=count)
    text = (TRANSLATIONS / f"{language}.ts").read_text(encoding="utf-8")
    found = re.search(r'voteForNoMoreThan_other:\s*"((?:[^"\\]|\\.)*)"', text)
    if not found:
        raise AssertionError(f"The {language} portal translation has no voteForNoMoreThan_other")
    return found.group(1).replace("{{count}}", str(count))


def _count(language, text):
    match = INHERITED[language].match(text or "")
    return next((int(group) for group in match.groups() if group), None) if match else None


def _texts(contest):
    """(label, language, container, key) of each instruction text of a contest."""
    yield "description", "en", contest, "description"
    for language, values in ((contest.get("presentation") or {}).get("i18n") or {}).items():
        if language in INHERITED and isinstance(values, dict) and "description" in values:
            yield f"{language} description", language, values, "description"


def _name(contest):
    i18n = ((contest.get("presentation") or {}).get("i18n") or {}).get("en") or {}
    return contest.get("name") or i18n.get("name") or contest.get("id", "contest")


def contradictions(document):
    """Each inherited instruction whose number is not the contest's max_votes."""
    found = []
    for contest in document.get("contests", []):
        for label, language, container, key in _texts(contest):
            count = _count(language, container.get(key))
            if count is not None and count != contest.get("max_votes"):
                found.append(f"{_name(contest)}: {label} says {count}, max_votes is {contest.get('max_votes')}")
    return found


def follow_selection_limits(document):
    """Rewrite every inherited instruction for its contest's max_votes."""
    for contest in document.get("contests", []):
        for _, language, container, key in _texts(contest):
            if _count(language, container.get(key)) is not None:
                container[key] = wording(language, contest["max_votes"])
    return document


@library(scope="GLOBAL")
class ContestInstructions:
    @keyword("each contest's instruction follows its selection limit")
    def follow(self):
        election = BuiltIn().get_library_instance("BatteryElection")
        follow_selection_limits(election.document)
        left = contradictions(election.document)
        if left:
            raise AssertionError("Contest instructions contradict their limits: " + "; ".join(left))
