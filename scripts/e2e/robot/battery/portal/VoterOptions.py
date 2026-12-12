# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""What the voter observes of the OVCS-only event and contest options in the real portal.

The page is PortalVoter's; this library only reads it, and reads the challenged ballot
PortalVoter downloaded. Selectors and texts are from the OVCS source (README.md,
"OVCS voter options"). Nothing here logs a field value, a signature or a credential: only
whether each is present.
"""

import re

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import observations as seen

CAPTURE_NOTICE = ".capture-notice"
CAPTURE_WATERMARK = ".capture-watermark"
CAPTURE_COVER = ".capture-cover"
CAPTURE_REMINDER = ".capture-reminder-alert"
PRINT_NOTICE = ".capture-print-notice"
AUDIO = ".audio-instructions"
AUDIO_PLAY = ".audio-instructions-play"
AUDIO_TRANSCRIPT_TOGGLE = ".audio-instructions-transcript-toggle"
AUDIO_TEXT = ".audio-instructions-text"
A11Y_BUTTON = ".accessibility-settings-button"
A11Y_DIALOG = ".accessibility-settings-dialog"
A11Y_OPTION = ".accessibility-setting-textSize .accessibility-setting-option"
PAPER_GRID = ".voting-screen .contest .candidates-paper-grid"
PAPER_NAME = ".paper-candidate-name"
PAPER_CELL = ".voting-screen .contest .paper-candidate"
PAPER_INPUT = "input.paper-candidate-input"
PAPER_SUBTITLE = ".voting-screen .contest .contest-paper-subtitle"
LIST_ITEM = ".voting-screen .contest .candidate-item"
REVIEW_BALLOT_ID = ".review-screen .hash-text"
NEXT = ".voting-screen .next-button"
NEXT_WARNING = ".ballot-validation-dialog .dialog-paper"
REVIEW_CAST = ".review-screen .cast-ballot-button"

SIGNATURE_KEYS = ("voter_signing_pk", "voter_ballot_signature")
CREDENTIAL_KEY = "voter_credential"


def signature_reading(ballot):
    """How the downloaded auditable ballot is signed, in the words the cases use."""
    signed = all(ballot.get(key) for key in SIGNATURE_KEYS)
    partly = any(ballot.get(key) for key in SIGNATURE_KEYS)
    credential = bool(ballot.get(CREDENTIAL_KEY))
    if signed and credential:
        return "a voter signature and a credential"
    if signed:
        return "a voter signature and no credential"
    if partly or credential:
        return "an incomplete voter signature"
    return "no voter signature"


ISSUER_KEY_FILE = "STEP_E2E_CREDENTIAL_ISSUER_PUBLIC_KEY_FILE"


def credential_problems(ballot, issuer_public_key):
    """What does not tie the ballot's credential to the stack's test issuer: the published
    issuer key (sequent-core voter_credential.rs:39-46) must be the operator's, and the
    credential's statement (:49-63) must name that key's id and version and the ballot's own
    signing key. The issuer's signature itself is the portal's check (useVoterCredential.ts:147)."""
    problems = []
    issuer = (ballot.get("config") or {}).get("voter_credential_issuer") or {}
    if issuer.get("public_key", "").strip() != issuer_public_key.strip():
        problems.append("the published issuer key is not the test issuer's")
    credential = ballot.get("voter_credential")
    if not credential:
        return problems + ["the ballot carries no credential"]
    statement = credential.get("statement") or {}
    if (statement.get("issuer_key_id"), statement.get("issuer_key_version")) != (issuer.get("key_id"), issuer.get("key_version")):
        problems.append("the credential names another issuer key or version")
    if statement.get("voter_signing_pk") != ballot.get("voter_signing_pk"):
        problems.append("the credential is for another voter signing key")
    return problems


def receipt_reading(ballot, review_id, recomputed_hash):
    """Whether the download carries the ballot box's receipt for the reviewed ballot."""
    received = ballot.get("received_ballot")
    if not received:
        return "no ballot box receipt"
    if received.get("ballot_id") == review_id and received.get("ballot_hash") == recomputed_hash:
        return "the ballot box's receipt for the review's ballot ID"
    return "a ballot box receipt for another ballot"


def paper_name(text):
    """A paper cell reads "<number>. <name>" (ui-essentials PaperBallot.tsx:316-318)."""
    found = re.fullmatch(r"\s*(\d+)\.\s+(.*?)\s*", text, re.S)
    if not found:
        raise AssertionError(f"The paper cell reads {text!r}, not '<number>. <name>'")
    return int(found.group(1)), found.group(2)


def seen_as(dom_text, transform):
    """The text a voter sees for DOM text under a CSS text-transform. Only the transforms the
    paper grid uses are known: `uppercase` on its cells (ui-essentials PaperBallot.tsx:132) and
    `none`; any other fails rather than guess."""
    if transform == "uppercase":
        return dom_text.upper()
    if transform == "none":
        return dom_text
    raise AssertionError(f"Unexpected text-transform {transform!r}")


def _flat(text):
    return " ".join((text or "").split())


def paper_cells(cells):
    """`(dom_text, rendered_text, text_transform)` per paper cell name, as read from the page,
    into `(number, name)` from the DOM text. The rendered text (what the voter sees, Playwright
    inner_text) must be the DOM text under the cell's computed transform, so a case can name
    "Alice" while proving the voter sees "1. ALICE"."""
    read = []
    for dom, rendered, transform in cells:
        dom, rendered = _flat(dom), _flat(rendered)
        if rendered != seen_as(dom, transform):
            raise AssertionError(
                f"The cell shows {rendered!r}, not {dom!r} under text-transform {transform}"
            )
        read.append(paper_name(dom))
    return read


def pick(cells, name):
    """The index of the one cell named exactly `name`; fails when it is missing or repeated."""
    found = [index for index, (_, shown) in enumerate(cells) if shown == name]
    if len(found) != 1:
        raise AssertionError(f"{len(found)} paper cells are named {name!r}: {[n for _, n in cells]}")
    return found[0]


def toggle_paper(box):
    """Toggle a paper cell's checkbox the way a keyboard voter does: focus it and press Space.
    The checkbox is an invisible input over the whole cell (ui-essentials PaperBallot.tsx:158-166)
    and the cell's "more information" details sit above it (:197-199, z-index 1), so a click at the
    cell's centre can land on the summary and open the details instead of marking."""
    box.press("Space")


START_SCREEN = ".start-voting-button"
VOTING_SCREEN = ".voting-screen .contest"
SETTLE = "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))"


def settle(page, anchor):
    """The sync point before reading an absence: the screen's own anchor is visible, then two
    animation frames pass, so React has committed whatever the last action rendered. Not a
    sleep: both waits end on an event of the page."""
    page.locator(anchor).first.wait_for(state="visible")
    page.evaluate(SETTLE)


def check_marks(cells, marks, name):
    """Exactly the named cell is marked."""
    marked = [shown for (_, shown), mark in zip(cells, marks) if mark]
    if marked != [name]:
        raise AssertionError(f"The paper grid has {marked} marked, expected only {name}")


@library(scope="TEST")
class VoterOptions:
    @property
    def voter(self):
        return BuiltIn().get_library_instance("PortalVoter")

    @property
    def page(self):
        return self.voter.page

    def _shown(self, selector):
        found = self.page.locator(selector)
        return any(found.nth(i).is_visible() for i in range(found.count()))

    @staticmethod
    def _yes_no(flag, what):
        if flag not in ("yes", "no"):
            raise ValueError(f"{what}: write yes or no, not {flag!r}")
        return flag == "yes"

    # Start screen

    @keyword('the start screen should tell the voter "${title}": ${flag}')
    def check_capture_notice(self, title, flag):
        """`.capture-notice` with its title (CaptureProtection/CaptureNotice.tsx:15-36)."""
        expected = self._yes_no(flag, "capture notice")
        settle(self.page, START_SCREEN)
        notice = self.page.locator(f"{CAPTURE_NOTICE} .capture-notice-title", has_text=title)
        actual = notice.count() > 0 and notice.first.is_visible()
        if actual != expected:
            raise AssertionError(f"The start screen notice {title!r} is {'shown' if actual else 'absent'}")

    @keyword("the start screen should offer no audio instructions")
    def check_no_audio(self):
        settle(self.page, START_SCREEN)
        if self.page.locator(AUDIO).count():
            raise AssertionError("The start screen offers audio instructions")

    @keyword('the start screen audio instructions should read "${text}"')
    def check_audio_transcript(self, text):
        """The transcript of the start screen's instructions (ui-essentials
        AudioInstructions.tsx:195-219); with a voice it can also be played."""
        session.click(self.page, AUDIO_TRANSCRIPT_TOGGLE, "The audio instructions' transcript toggle")
        actual = [" ".join(t.split()) for t in self.page.locator(AUDIO_TEXT).all_inner_texts()]
        if actual != [text]:
            raise AssertionError(f"The transcript reads {actual}, expected {[text]}")
        player = "with a play button" if self.page.locator(AUDIO_PLAY).count() else "as a transcript only"
        logger.info(f"The start screen offers its audio instructions {player}.")

    @keyword("the header should offer accessibility settings: ${flag}")
    def check_accessibility_button(self, flag):
        expected = self._yes_no(flag, "accessibility settings")
        settle(self.page, START_SCREEN)
        if self._shown(A11Y_BUTTON) != expected:
            raise AssertionError(f"The accessibility settings button is {'absent' if expected else 'shown'}")

    @keyword('choosing the text size "${label}" should set the page text size to ${value}')
    def choose_text_size(self, label, value):
        """The menu applies the choice to the document (ui-core accessibilitySettings.ts:131-143)."""
        session.click(self.page, A11Y_BUTTON, "The accessibility settings button")
        dialog = self.page.locator(A11Y_DIALOG)
        dialog.locator(".dialog-paper").wait_for()
        dialog.locator(A11Y_OPTION, has_text=re.compile(rf"^\s*{re.escape(label)}\s*$")).click()
        actual = self.page.evaluate("document.documentElement.getAttribute('data-a11y-text-size')")
        dialog.locator(".ok-button").click()
        dialog.locator(".dialog-paper").wait_for(state="hidden")
        if actual != value:
            raise AssertionError(f"The page text size is {actual!r}, expected {value!r}")

    # Voting screen

    @keyword("the ballot should carry the capture watermark: ${flag}")
    def check_watermark(self, flag):
        expected = self._yes_no(flag, "watermark")
        settle(self.page, VOTING_SCREEN)
        if (self.page.locator(CAPTURE_WATERMARK).count() > 0) != expected:
            raise AssertionError(f"The capture watermark is {'absent' if expected else 'present'}")

    @keyword("printing should be blocked: ${flag}")
    def check_print_block(self, flag):
        """The print block puts its notice in the page (CaptureGuard.tsx:116-128)."""
        expected = self._yes_no(flag, "print block")
        settle(self.page, VOTING_SCREEN)
        if (self.page.locator(PRINT_NOTICE).count() > 0) != expected:
            raise AssertionError(f"The print block is {'absent' if expected else 'present'}")

    @keyword("leaving the window should hide the ballot: ${flag}")
    def check_cover(self, flag):
        """The window losing the focus is what the mask follows (useWindowUse.ts:56-80)."""
        expected = self._yes_no(flag, "cover")
        self.page.evaluate("window.dispatchEvent(new FocusEvent('blur'))")
        if expected:
            self.page.locator(CAPTURE_COVER).wait_for(timeout=session.ACTION_MS)
        else:
            settle(self.page, VOTING_SCREEN)
        covered = self._shown(CAPTURE_COVER)
        self.page.evaluate("window.dispatchEvent(new FocusEvent('focus'))")
        if covered != expected:
            raise AssertionError(f"Leaving the window {'did not hide' if expected else 'hid'} the ballot")
        if expected:
            self.page.locator(CAPTURE_COVER).wait_for(state="detached", timeout=session.ACTION_MS)
        self._close_reminders()

    @keyword('a screenshot key should remind the voter "${text}"')
    def check_screenshot_reminder(self, text):
        self.page.keyboard.press("PrintScreen")
        reminder = self.page.locator(CAPTURE_REMINDER, has_text=text)
        reminder.first.wait_for(timeout=session.ACTION_MS)
        self._close_reminders()

    @keyword("a screenshot key should bring no reminder")
    def check_no_screenshot_reminder(self):
        self.page.keyboard.press("PrintScreen")
        settle(self.page, VOTING_SCREEN)
        if self.page.locator(CAPTURE_REMINDER).count():
            raise AssertionError("A capture reminder appeared")

    def _close_reminders(self):
        for index in range(self.page.locator(f"{CAPTURE_REMINDER} button").count()):
            button = self.page.locator(f"{CAPTURE_REMINDER} button").nth(index)
            if button.is_visible():
                button.click()

    def _paper_cells(self, scope):
        """Read each cell name of the paper grid under `scope` as (DOM text, rendered text,
        computed text-transform); the cell's uppercase is CSS (PaperBallot.tsx:132), so the DOM
        keeps the candidate's name (`{title}`, PaperBallot.tsx:316-318)."""
        names = self.page.locator(f"{scope} .paper-candidate {PAPER_NAME}")
        return [
            (
                names.nth(i).text_content(),
                names.nth(i).inner_text(),
                names.nth(i).evaluate("node => getComputedStyle(node).textTransform"),
            )
            for i in range(names.count())
        ]

    @keyword("the candidates should be drawn as a paper grid numbered")
    def check_paper_grid(self, *cells):
        """`candidates_layout` paper-grid (ui-essentials ballot/paperGrid.ts:68-74,
        Question.tsx:394-405; PaperBallot.tsx:291-318). Cells are named as authored ("1. Alice");
        the voter sees them in capitals, through the cell's CSS text-transform, which is checked."""
        if not self.page.locator(PAPER_GRID).count():
            raise AssertionError("The contest is not drawn as a paper grid")
        raw = self._paper_cells(".voting-screen .contest")
        actual = [f"{number}. {name}" for number, name in paper_cells(raw)]
        if actual != list(cells):
            raise AssertionError(f"The paper grid reads {actual}, expected {list(cells)}")
        logger.info(f"The voter sees {[_flat(rendered) for _, rendered, _ in raw]}.")

    @keyword('the paper grid heading should read "${text}"')
    def check_paper_subtitle(self, text):
        """The subtitle sets no text-transform of its own (PaperBallot.tsx:75-80; the uppercase at
        :67 is the contest title's), so the rendered text is compared as it is."""
        subtitle = self.page.locator(PAPER_SUBTITLE)
        actual = [_flat(t) for t in subtitle.all_inner_texts()]
        if actual != [text]:
            raise AssertionError(f"The paper grid heading reads {actual}, expected {[text]}")
        transform = subtitle.first.evaluate("node => getComputedStyle(node).textTransform")
        if transform != "none":
            raise AssertionError(f"The paper grid heading has text-transform {transform}")

    @keyword("the candidate descriptions should be")
    def check_descriptions(self, *pairs):
        """`Name=text` per candidate, in screen order; an empty text means no description. The
        voting screen shows the English i18n description, or the plain description when there is
        none (sequent-core ballot_style.rs:265-290; ui-core translate.ts:9-24;
        ui-essentials ballot/Answer.tsx:274, Candidate.tsx:250)."""
        expected = [tuple(part.strip() for part in pair.split("=", 1)) for pair in pairs]
        actual = []
        items = self.page.locator(LIST_ITEM)
        for index in range(items.count()):
            item = items.nth(index)
            name = " ".join(item.locator(".candidate-title").first.inner_text().split())
            found = item.locator(".candidate-description")
            text = " ".join(found.first.inner_text().split()) if found.count() else ""
            actual.append((name, text))
        if actual != expected:
            raise AssertionError(f"The candidates and descriptions read {actual}, expected {expected}")

    @keyword("the candidates should be drawn as a list")
    def check_list(self):
        if self.page.locator(PAPER_GRID).count():
            raise AssertionError("The contest is drawn as a paper grid")
        if not self.page.locator(LIST_ITEM).count():
            raise AssertionError("The contest lists no candidate")

    @keyword("the voter marks only ${name} on the paper grid and continues to review")
    def mark_paper(self, name):
        """Mark the one cell named `name` and clear the others, require exactly that mark, then
        Next. Fails when the cell is missing, repeated or not marked."""
        page = self.page
        cells = paper_cells(self._paper_cells(".voting-screen .contest"))
        target = pick(cells, name)
        boxes = page.locator(f"{PAPER_CELL} {PAPER_INPUT}")
        if boxes.count() != len(cells):
            raise AssertionError(f"{boxes.count()} paper checkboxes for {len(cells)} cells")
        for index in range(len(cells)):
            box = boxes.nth(index)
            if box.is_checked() != (index == target):
                toggle_paper(box)
        check_marks(cells, [boxes.nth(i).is_checked() for i in range(len(cells))], name)
        session.click(page, NEXT, "Next on the voting page")
        reached = session.first_visible(page, {"warning": NEXT_WARNING, "review": REVIEW_CAST})
        if reached != "review":
            raise AssertionError(f"After Next the voter met a {reached} dialog")
        session.first_visible(page, {"ready": f"{REVIEW_CAST}:enabled"})
        self.voter.review_id = seen.ballot_id(page.locator(REVIEW_BALLOT_ID).inner_text())

    @keyword("the paper-grid review should show only ${name}")
    def check_paper_review(self, name):
        """The review draws the paper grid too and lists only the checked cells
        (Question.tsx:260; Answer.tsx:237-240), in the same uppercase cells."""
        cells = paper_cells(self._paper_cells(".review-screen .contest"))
        if [shown for _, shown in cells] != [name]:
            raise AssertionError(f"The review shows {cells}, expected only {name}")

    # Review and the challenged ballot

    @keyword("the review should show ${kind} as the ballot ID")
    def check_review_id_kind(self, kind):
        """The ballot box's short ID with signed receipts, the ballot hash otherwise
        (ReviewScreen.tsx:851-860; ui-core services/ballotId.ts:8-36)."""
        actual = seen.ballot_id_kind(self.voter.review_id) if self.voter.review_id else "nothing"
        wanted = {"the ballot box's short ID": "ballot box", "the ballot hash": "ballot hash"}[kind]
        if actual != wanted:
            raise AssertionError(f"The review shows a {actual} ID, expected {kind}")

    @keyword("the challenged ballot should carry ${reading}")
    def check_signature(self, reading):
        """`voter_signing_policy`: signed in the browser at encryption (useEncryptBallotForReview.ts:
        41-71) or, with a credential, at review (useVoterCredential.ts:46-52)."""
        actual = signature_reading(self.voter.challenged)
        if actual != reading:
            raise AssertionError(f"The challenged ballot carries {actual}, expected {reading}")
        logger.info(f"The challenged ballot carries {actual}.")

    @keyword("the challenged ballot's credential should come from the test issuer")
    def check_credential_issuer(self):
        import os
        from pathlib import Path

        path = os.environ.get(ISSUER_KEY_FILE)
        if not path:
            raise AssertionError(f"{ISSUER_KEY_FILE} is not set: run this case only with the test issuer")
        problems = credential_problems(self.voter.challenged, Path(path).read_text())
        if problems:
            raise AssertionError("The credential does not come from the test issuer: " + "; ".join(problems))
        logger.info("The credential names the test issuer's key, and the published issuer key is the test issuer's.")

    @keyword("the download should hold ${reading}")
    def check_receipt(self, reading):
        actual = receipt_reading(self.voter.challenged, self.voter.challenged_id, self.voter.audit["ballot_id"])
        if actual != reading:
            raise AssertionError(f"The download holds {actual}, expected {reading}")
        logger.info(f"The download holds {actual}.")
