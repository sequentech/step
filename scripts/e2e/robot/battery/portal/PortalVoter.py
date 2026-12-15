# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""One synthetic voter in a real browser on the voting portal.

Each case gets a fresh browser context and the first synthetic voter of the
case's own election event (see BatteryElection). The challenged ballot is
downloaded into a private temporary directory and opened with the product's
sequent-core tool outside the portal session; only its meaning and the
verification verdict are logged. The cast ballot is never opened. Nothing
logged or captured contains a password, a token or a cookie.
"""

import json
import os
import re
import shutil
import tempfile
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.common.product import product
from scripts.e2e.robot.battery.portal import audit_tool
from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import observations as seen

UNDER_VOTE = "errors.implicit.underVote"
CREDENTIAL_POLICY = "credential-input-policy"

# Selectors, each from the OVCS source; README.md lists file and line. A selector the products
# render differently is in BY_PRODUCT.
LOGIN_BUTTON = "#kc-login"
CLICK_TO_VOTE = ".election-item .click-to-vote-button"
# The ballot list's error or notice in place of the description (ElectionSelectionScreen.tsx:655).
CHOOSER_WARNING = ".election-selection-screen .election-selection-warning"
TRANSLATIONS = Path(__file__).resolve().parents[5] / "packages/voting-portal/src/translations"
START_VOTING = ".start-voting-button"
DEMO_DIALOG = ".demo-dialog"
ELIGIBILITY_CHECKBOX = ".security-confirmation-checkbox input[type=checkbox]"
VOTING_SCREEN = ".voting-screen.screen"
VOTING_CANDIDATE = ".voting-screen .contest .candidate-item"
CANDIDATE_TITLE = ".candidate-title"
CANDIDATE_INPUT = "input.candidate-input"
NEXT_BUTTON = ".voting-screen .next-button"
NEXT_WARNING = ".ballot-validation-dialog .dialog-paper"
REVIEW_CAST = ".review-screen .cast-ballot-button"
REVIEW_CANDIDATE_TITLE = ".review-screen .contest .candidate-item .candidate-title"
REVIEW_BALLOT_ID = ".review-screen .hash-text"
REVIEW_HELP_BUTTON = ".review-screen .hash-help-button"
HELP_DIALOG = ".review-ballot-id-help-dialog"
ROW_AUDIT_BUTTON = ".review-actions .actions-container .audit-button"
AUDIT_CONFIRM = ".audit-ballot-dialog .ok-button"
AUDIT_SCREEN_DOWNLOAD = ".audit-screen .download-auditable-ballot-button"
RESTART = ".audit-screen .restart-voting-button"
AUDIT_DATA = ".audit-screen .auditable-ballot-data"
UNFILLED_DIALOG = ".unfilled-contests-dialog"
UNFILLED_OK = f"{UNFILLED_DIALOG} .ok-button"
UNFILLED_ITEM = ".unfilled-contests-dialog .unfilled-contest"
CONFIRM_DIALOG = ".confirm-cast-ballot-dialog"
CONFIRM_OK = f"{CONFIRM_DIALOG} .ok-button"
# On OVCS both dialogs at cast are the ui-essentials Dialog (paper "dialog-paper",
# ui-essentials/src/components/Dialog/Dialog.tsx:183): the unfilled-positions dialog styles it
# (voting-portal/src/components/UnfilledContestsDialog/UnfilledContestsDialog.tsx:13, :54) and
# the cast confirmation uses it directly (voting-portal/src/routes/ReviewScreen.tsx:599-600).
# Release 10.1's unfilled-positions dialog is a SlateDialog instead (voting-portal/src/components/
# UnfilledContestsDialog/UnfilledContestsDialog.tsx:53, SlateDialog.tsx:151, paper "slate-dialog-paper").
BY_PRODUCT = {
    "ovcs": {"unfilled": f"{UNFILLED_DIALOG} .dialog-paper"},
    "release-10.1": {"unfilled": f"{UNFILLED_DIALOG} .slate-dialog-paper"},
}
CONFIRM_PAPER = f"{CONFIRM_DIALOG} .dialog-paper"
# The dialogs at cast whose paper a step captures or accepts.
DIALOGS_AT_CAST = ("unfilled", "confirm")
RECEIPT_ID = ".confirmation-screen .ballot-id-value-desktop"
CONTEST_INSTRUCTION = ".voting-screen .contest .contest-description"
CONFIRMATION_SCREEN = ".confirmation-screen"


def dialog_paper(kind):
    """The paper selector of the dialog `kind` ("unfilled" or "confirm") on the product under test."""
    if kind == "confirm":
        return CONFIRM_PAPER
    return BY_PRODUCT[product()][kind]


@library(scope="TEST")
class PortalVoter:
    """Browser keywords; the election itself comes from BatteryElection."""

    def __init__(self):
        self.page = None
        self.private = None
        self.language = "en"
        self.next_dialog = None
        self.cast_seen = None
        self.open_dialog = None
        self.after_accept = None
        self.review_id = None
        self.challenged_id = None
        self.audit = None
        self.challenged = None
        self.receipt_id = None

    # Session

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    def _first_visible(self, choices, timeout_ms=session.TRANSITION_MS):
        return session.first_visible(self.page, choices, timeout_ms)

    @keyword("a fresh browser session is opened for the voter")
    def fresh_session(self):
        self.page = session.new_page()
        self.private = Path(tempfile.mkdtemp(prefix="portal-voter-"))
        logger.info("Opened a new browser context with no cookies or storage.")

    @keyword("the browser session is closed")
    def close(self):
        passed = BuiltIn().get_variable_value("${TEST STATUS}") == "PASS"
        session.publish_screenshots(passed)
        session.close_page(self.page)
        if self.private is not None:
            shutil.rmtree(self.private, ignore_errors=True)
        self.page = self.private = None

    @keyword("a screenshot named ${name} is saved")
    def screenshot(self, name):
        """Keep the visible page as browser/<name>.png in the Robot output, if the case passes.

        On the audit screen the challenged ballot's revealed content is painted over.
        """
        mask = [AUDIT_DATA] if self.page.locator(".audit-screen").count() else []
        session.screenshot(self.page, f"browser/{name}", mask=mask)

    @keyword("the unmarked council ballot is captured for the Explorer")
    def capture_unmarked_council_ballot(self):
        """Only the tested voting screen, never the surrounding account/header UI."""
        self.check_order("Alice", "Bob", "Carol")
        screen = self.page.locator(VOTING_SCREEN)
        instructions = session.the_one(screen.locator(".contest-description"), "Council instructions")
        if instructions.inner_text().strip() != "Vote for no more than 2":
            raise AssertionError("The ballot does not display the two-selection instructions")
        if screen.locator(f"{CANDIDATE_INPUT}:checked").count():
            raise AssertionError("The Explorer only captures the unmarked council ballot")
        session.screenshot(self.page, "browser/explorer-pc08/ballot-screen", element=screen)

    @keyword("a screenshot of the open dialog named ${name} is saved")
    def screenshot_dialog(self, name):
        """Only the dialog the cast step asserted, not the review of the ballot behind it."""
        if self.open_dialog is None:
            raise AssertionError("No dialog is open to capture")
        paper = self.page.locator(dialog_paper(self.open_dialog))
        session.screenshot(self.page, f"browser/{name}", element=paper)

    @keyword("a screenshot of the ballot ID help named ${name} is saved")
    def screenshot_help(self, name):
        self._help_dialog_has_audit()
        self.screenshot(name)
        self._close_help_dialog()

    # Voter journey

    @keyword("the event realm asks voters for a plain password")
    def plain_password(self):
        """The login theme renders a plain password field unless the realm's
        `credential-input-policy` is `structured` or `pattern` (sequent.voting-portal
        login.ftl:10). The fixture asks for a ddd-ddd PIN; the synthetic census
        passwords are not PINs, so browser cases author the theme's default instead."""
        election = self.election
        realm = election.document["keycloak_event_realm"]
        realm.setdefault("attributes", {})[CREDENTIAL_POLICY] = "standard"
        election.overlay.append(("event realm", f"attributes.{CREDENTIAL_POLICY}", "standard"))

    @keyword("the voter signs in to the voting portal")
    def sign_in(self):
        election = self.election
        username = election.voter(1)
        tenant = os.environ["SUPER_ADMIN_TENANT_ID"]
        portal = os.environ["VOTING_PORTAL_URL"].rstrip("/")
        requests = session.RequestLog(self.page)
        try:
            self.page.goto(f"{portal}/tenant/{tenant}/event/{election.event}/login?lang={self.language}")
            landing = {"login": LOGIN_BUTTON, "chooser": CLICK_TO_VOTE}
            if self._fetch_warning():
                landing["fetch warning"] = self._fetch_warning()
            if self._first_visible(landing) == "login":
                # The synthetic census sets each voter's password to the username.
                session.keycloak_login(self.page, {"username": username}, username)
            self._enter_ballot_list(requests)
        finally:
            requests.stop()
        if not self.page.evaluate("window.isSecureContext"):
            raise AssertionError("The portal did not run as a secure context")
        logger.info("Voter 1 signed in through the event realm's login form.")

    def _fetch_warning(self):
        """The ballot list's data-fetch warning as the portal renders it in the voter's
        language: the warning Alert (ElectionSelectionScreen.tsx:655) holding the text of
        `electionSelectionScreen.errors.unableToFetchData` (translations/<lang>.ts). None when
        that text cannot be read, so the case keeps the bounded wait."""
        try:
            text = re.search(
                r'unableToFetchData:\s*"((?:[^"\\]|\\.)*)"',
                (TRANSLATIONS / f"{self.language}.ts").read_text(encoding="utf-8"),
            ).group(1)
        except (OSError, AttributeError):
            return None
        first_sentence = text.split(".")[0].replace("\\", "\\\\").replace('"', '\\"')
        return f'{CHOOSER_WARNING}:has-text("{first_sentence}")'

    def _enter_ballot_list(self, requests):
        """Wait for an election card. Fail at once, as a product warning, only on the
        data-fetch warning with no card, the card checked once more after the warning is seen: the ballot list keeps that error and never retries
        by itself (useVoterContext.ts:43-59, :135; ElectionSelectionScreen.tsx:577-582). Any
        other notice keeps the bounded wait and is reported only at its end."""
        choices = {"chooser": CLICK_TO_VOTE}
        fetch_warning = self._fetch_warning()
        if fetch_warning:
            choices["fetch warning"] = fetch_warning
        try:
            reached = self._first_visible(choices)
        except AssertionError as error:
            notice = self.page.locator(CHOOSER_WARNING)
            shown = session.masked(" ".join(notice.first.inner_text().split())) if notice.count() else "none"
            raise AssertionError(
                f"HARNESS TIMEOUT at entry: {error}; ballot list notice: {shown[:session.DIALOG_CHARS]!r}; "
                f"requests: {requests.summary()}; {self._diagnose('sign-in')}"
            ) from None
        if reached == "fetch warning" and not self.page.locator(CLICK_TO_VOTE).first.is_visible():
            raise AssertionError(
                "PRODUCT WARNING at entry: the voter saw the portal's data-fetch warning on the "
                f"ballot list, with no election card; requests: {requests.summary()}; {self._diagnose('sign-in')}"
            )

    def _diagnose(self, step):
        """Keycloak's visible error text, and a screenshot when the page may be captured."""
        detail = f"visible login error: {session.login_error(self.page)}"
        try:
            session.screenshot(self.page, f"browser/diagnostics/{step}", keep_on_failure=True)
            detail += f"; screenshot browser/diagnostics/{step}.png"
        except AssertionError as refused:
            detail += f"; no screenshot ({refused})"
        return detail

    @keyword('the election card should show the planned close "${local_time}"')
    def planned_close(self, local_time):
        card = self.page.locator(".election-list-item")
        card.wait_for(timeout=session.TRANSITION_MS)
        shown = " ".join(card.inner_text().split())
        if local_time not in shown:
            times = re.findall(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}", shown)
            raise AssertionError(f"Expected planned close {local_time}, election card shows {times}")

    @keyword("the voter opens the ballot")
    def open_ballot(self):
        """Sign in as the case's first voter and open the voting screen; returns the page."""
        self.sign_in()
        self.start_voting()
        return self.page

    @keyword("the ${role} elements should read")
    def check_role_texts(self, role, *expected):
        actual = session.texts_by_role(self.page, role)
        if actual != list(expected):
            raise AssertionError(f"{role} elements read {actual}, expected {list(expected)}")

    @keyword('the page should show "${text}"')
    def check_text(self, text):
        if not session.shows_text(self.page, text):
            raise AssertionError(f"No visible element reads {text!r} (page path {session.path_of(self.page)})")

    @keyword('the page should not show "${text}"')
    def check_no_text(self, text):
        if session.shows_text(self.page, text):
            raise AssertionError(f"A visible element reads {text!r}")

    @keyword("the voter reads the portal in ${language}")
    def set_language(self, language):
        self.language = {"English": "en", "French": "fr"}[language]

    @keyword("the voter opens the election's start screen")
    def open_start_screen(self):
        if self._first_visible({"chooser": CLICK_TO_VOTE, "start": START_VOTING}) == "chooser":
            self.page.locator(CLICK_TO_VOTE).first.click()
        if self._first_visible({"start": START_VOTING, "demo": DEMO_DIALOG}) == "demo":
            raise AssertionError("The portal treats the election as a demo")

    @keyword("the voter starts voting")
    def start_voting(self):
        self.open_start_screen()
        checkbox = self.page.locator(ELIGIBILITY_CHECKBOX)
        if checkbox.count() and checkbox.is_visible():
            checkbox.check()
        self.page.locator(START_VOTING).click()
        # Candidates in a collapsed list are attached but hidden; Next is always shown.
        self.page.locator(NEXT_BUTTON).wait_for(timeout=session.TRANSITION_MS)
        self.page.locator(VOTING_CANDIDATE).first.wait_for(state="attached")

    def _voting_names(self):
        return [
            text.strip()
            for text in self.page.locator(f"{VOTING_CANDIDATE} {CANDIDATE_TITLE}").all_inner_texts()
        ]

    @keyword("the candidates should be listed as")
    def check_order(self, *expected):
        actual = self._voting_names()
        if actual != list(expected):
            raise AssertionError(f"Candidates listed as {actual}, expected {list(expected)}")
        logger.info("The voting screen listed " + ", ".join(actual) + ".")

    @keyword('the contest instruction should read "${text}"')
    def check_instruction(self, text):
        """The council contest's description on the voting screen (ui-essentials
        ballot/Question.tsx:410-418; release 10.1 voting-portal components/Question/Question.tsx:461),
        which carries the instruction for its limit (instructions.py)."""
        actual = [" ".join(t.split()) for t in self.page.locator(CONTEST_INSTRUCTION).all_inner_texts()]
        if actual != [text]:
            raise AssertionError(f"The contest instruction reads {actual}, expected {[text]}")
        logger.info(f"The contest instruction reads {text!r}.")

    @keyword('the contest legend should read "${text}"')
    def check_legend(self, text):
        """The visually hidden legend that names the contest and its limits for assistive
        technology, from min_votes and max_votes (ui-essentials ballot/Question.tsx:342-355,
        :473-477; release 10.1 voting-portal components/Question/Question.tsx:345-358, :522-526)."""
        actual = [" ".join((t or "").split()) for t in
                  self.page.locator(".voting-screen .contest .candidates-legend").all_text_contents()]
        if actual != [text]:
            raise AssertionError(f"The contest legend reads {actual}, expected {[text]}")

    @keyword("the voter selects only ${names} and continues to review")
    def select_and_continue(self, names):
        wanted = {name.strip() for name in names.split(",") if name.strip()}
        items = self.page.locator(VOTING_CANDIDATE)
        # Clear unwanted marks first: at the maximum the other candidates are disabled.
        for select in (False, True):
            for index in range(items.count()):
                item = items.nth(index)
                name = item.locator(CANDIDATE_TITLE).inner_text().strip()
                if (name in wanted) != select:
                    continue
                box = item.locator(CANDIDATE_INPUT)
                if box.is_checked() != select:
                    item.locator(CANDIDATE_TITLE).click()
                if box.is_checked() != select:
                    raise AssertionError(f"Could not set the selection of {name}")
        shown = [items.nth(i).locator(CANDIDATE_TITLE).inner_text().strip() for i in range(items.count())]
        marked = [shown[i] for i in range(items.count()) if items.nth(i).locator(CANDIDATE_INPUT).is_checked()]
        seen.require_marked(shown, marked, wanted)
        session.click(self.page, NEXT_BUTTON, "Next on the voting page")
        self.next_dialog = self._first_visible({"warning": NEXT_WARNING, "none": REVIEW_CAST})
        logger.info(f"After Next the voter met: {self.next_dialog}.")

    @keyword("no warning should appear before the review")
    def no_next_warning(self):
        if self.next_dialog != "none":
            raise AssertionError(f"A {self.next_dialog} dialog appeared at Next")

    @keyword("the review should show only ${names}")
    def check_review(self, names):
        expected = sorted(name.strip() for name in names.split(","))
        # The ballot ID and the cast wait for the voter's credential and the ballot box's receipt
        # where the event asks for them (ReviewScreen.tsx:839-857, :592): cast enabled means ready.
        session.first_visible(self.page, {"ready": f"{REVIEW_CAST}:enabled"})
        actual = sorted(t.strip() for t in self.page.locator(REVIEW_CANDIDATE_TITLE).all_inner_texts())
        if actual != expected:
            raise AssertionError(f"The review shows {actual}, expected {expected}")
        self.review_id = seen.ballot_id(self.page.locator(REVIEW_BALLOT_ID).inner_text())
        logger.info(f"The review shows {', '.join(actual)}.")

    def _help_dialog_has_audit(self):
        session.click(self.page, REVIEW_HELP_BUTTON, "The review's ballot ID help button")
        dialog = self.page.locator(HELP_DIALOG)
        dialog.locator(".dialog-paper").wait_for()
        return dialog.locator(".audit-button").count() > 0

    def _close_help_dialog(self):
        dialog = self.page.locator(HELP_DIALOG)
        dialog.locator(".cancel-button").click()
        dialog.locator(".dialog-paper").wait_for(state="hidden")

    def _placement(self):
        in_row = self.page.locator(ROW_AUDIT_BUTTON).count() > 0
        in_help = self._help_dialog_has_audit()
        self._close_help_dialog()
        return seen.audit_placement(in_row, in_help)

    @keyword("the audit button should be placed in ${place}")
    def check_audit_placement(self, place):
        expected = {
            "the action row": "action-row",
            "the ballot ID help": "help-dialog",
            "no place": "absent",
        }[place]
        actual = self._placement()
        if actual != expected:
            raise AssertionError(f"Audit button placement is {actual}, expected {expected}")
        logger.info(f"The audit button is placed in {place}.")

    @keyword("the voter challenges the ballot and downloads it")
    def challenge(self):
        if self.page.locator(ROW_AUDIT_BUTTON).count():
            self.page.locator(ROW_AUDIT_BUTTON).click()
        else:
            if not self._help_dialog_has_audit():
                raise AssertionError("There is no audit button to challenge the ballot with")
            self.page.locator(f"{HELP_DIALOG} .audit-button").click()
        self.challenged_id = self.review_id
        logger.info(f"The voter challenges the ballot with ID {self.challenged_id}.")
        self.page.locator(AUDIT_CONFIRM).click()
        download_button = self.page.locator(AUDIT_SCREEN_DOWNLOAD)
        download_button.wait_for(timeout=session.TRANSITION_MS)
        with self.page.expect_download() as pending:
            download_button.click()
        target = self.private / "challenged-ballot.json"
        pending.value.save_as(str(target))
        self.challenged = json.loads(target.read_text())
        logger.info("The challenged ballot was downloaded to a private directory.")

    def _challenged_style(self):
        """The published ballot style of the election the challenged ballot belongs to."""
        election_id = self.challenged["config"]["election_id"]
        styles = [s for s in self.election.published_styles() if s["election_id"] == election_id]
        if len(styles) != 1:
            raise AssertionError(f"Expected one published ballot style for the election, found {len(styles)}")
        return styles[0]

    def _received(self):
        """The ballot box's signed receipt the audit screen adds to the download when receipts are
        signed by the ballot box (voting-portal routes/AuditScreen.tsx:180-190), or None."""
        return (self.challenged or {}).get("received_ballot")

    def _verify(self, ballot):
        """Verify the auditable ballot itself, without the receipt the download wraps around it.
        The ID the tool recomputes is the ballot hash: with signed receipts the review shows the
        ballot box's short ID instead, so the hash the receipt names is expected."""
        received = self._received()
        auditable = {key: value for key, value in ballot.items() if key != "received_ballot"}
        return audit_tool.run(
            "verify",
            {
                "auditable_ballot": auditable,
                "ballot_style": self._challenged_style(),
                "expected_ballot_id": received["ballot_hash"] if received else self.challenged_id,
            },
            self.private,
        )

    @keyword("the downloaded ballot should open correctly against the published election key")
    def check_opens(self):
        self.audit = self._verify(self.challenged)
        published_key = self._challenged_style()["public_key"]["public_key"]
        embedded_key = self.challenged["config"]["public_key"]["public_key"]
        verdict = {
            "ciphertext re-encrypts from the revealed plaintext and randomness": self.audit["ciphertext_verified"],
            "embedded ballot style equals the published one": self.audit["ballot_style_matches"],
            "embedded public key equals the published key": embedded_key == published_key,
        }
        logger.info("Audit verdict: " + json.dumps(verdict))
        failed = [name for name, ok in verdict.items() if ok is not True]
        if failed:
            raise AssertionError(
                f"The challenged ballot does not open: {failed}; {self.audit['verification_error']}"
            )

    @keyword("its plaintext should select only ${names}, ranked first, with no blank, invalid or declined flag")
    def check_plaintext(self, names):
        meaning = seen.decoded_meaning(self.audit["contests"], self.election.names)
        logger.info("Decoded challenged ballot: " + json.dumps(meaning))
        if self.audit["decode_error"]:
            raise AssertionError(f"The ballot did not decode: {self.audit['decode_error']}")
        chosen = sorted(name.strip() for name in names.split(","))
        expected = [{"selected": chosen, "ranks": {n: 0 for n in chosen}, "flags": [], "errors": []}]
        if meaning != expected:
            raise AssertionError(f"Decoded meaning {meaning}, expected {expected}")
        (contest,) = self.audit["contests"]
        if contest["contest_id"] != self.election.contest:
            raise AssertionError("The ballot opened for a different contest")
        # The portal's DOM carries no candidate id (Candidate.tsx uses React useId), so
        # identity is checked here: the stored ids of the named candidates, from import.
        wanted = sorted(i for i, name in self.election.names.items() if name in chosen)
        if len(wanted) != len(chosen) or sorted(contest["selected_candidate_ids"]) != wanted:
            raise AssertionError("The decoded selection is not the stored ids of " + ", ".join(chosen))
        logger.info("The decoded selection is the stored candidate id of " + ", ".join(chosen) + ".")

    @keyword("the challenged ballot should carry the under-vote alert: ${flagged}")
    def check_alert(self, flagged):
        (contest,) = self.audit["contests"]
        actual = "yes" if UNDER_VOTE in contest["invalid_alerts"] else "no"
        if actual != flagged:
            raise AssertionError(f"Under-vote alert in the ballot: {actual}, expected {flagged}")

    @keyword("its ballot ID should be the one the review screen displayed")
    def check_ballot_id(self):
        """Without signed receipts the review shows the ballot hash, which the tool recomputes.
        With them it shows the ballot box's ID, which the box signed for that same hash: the
        download's receipt must name both the review's ID and the recomputed hash."""
        received = self._received()
        if not (self.audit["ballot_id_matches_file"] and self.audit["ballot_id_matches_expected"]):
            raise AssertionError(
                f"Recomputed ID {self.audit['ballot_id']}, file {self.audit['ballot_id_in_file']}, "
                f"review {self.challenged_id}"
            )
        if received is None:
            logger.info(f"The recomputed ballot ID equals the review's {self.challenged_id}.")
            return
        if received.get("ballot_id") != self.challenged_id:
            raise AssertionError(
                f"The ballot box's receipt names {received.get('ballot_id')}, the review showed {self.challenged_id}"
            )
        logger.info(
            f"The review's ballot-box ID {self.challenged_id} is the receipt's, for the recomputed hash."
        )

    @keyword("a copy with an altered opening should fail verification")
    def check_altered(self):
        altered = audit_tool.run(
            "tamper", {"auditable_ballot": self.challenged, "part": "randomness"}, self.private
        )["auditable_ballot"]
        verdict = self._verify(altered)["ciphertext_verified"]
        logger.info(f"Negative control, altered opening: verified = {verdict}.")
        if verdict is not False:
            raise AssertionError("The negative control verified")

    def _stored_votes(self):
        """The event's accepted ballots as [{ballot_id, status, election_id}]. OVCS dropped
        `sequent_backend_cast_vote` (hasura/migrations/backend-db/1791308916074_drop_table_
        sequent_backend_cast_vote); the ballot box keeps them (`ballot_box_ballot`, harvest
        routes/ballot_privacy.rs), read through the shared BatteryElection library. Release 10.1:
        the same library reads the administrator's accepted sequent_backend_cast_vote rows."""
        return self.election.stored_ballots()

    @keyword("no ballot should be stored for the voter")
    def check_nothing_stored(self):
        rows = self._stored_votes()
        if rows:
            raise AssertionError(f"{len(rows)} ballot(s) stored after the challenge")
        logger.info("The event's cast_vote table holds no ballot.")

    @keyword("the voter starts again")
    def start_again(self):
        self.page.locator(RESTART).click()
        self.start_voting()

    @keyword("the voter casts the ballot")
    def cast(self):
        self.page.locator(REVIEW_CAST).click()
        kind = self._first_visible(
            {"unfilled": UNFILLED_OK, "confirm": CONFIRM_OK, "none": CONFIRMATION_SCREEN}
        )
        entries = []
        if kind == "unfilled":
            items = self.page.locator(UNFILLED_ITEM)
            for index in range(items.count()):
                item = items.nth(index)
                entries.append(
                    seen.unfilled_entry(
                        item.locator(".unfilled-contest-name").inner_text(),
                        item.locator(".unfilled-contest-count").inner_text(),
                    )
                )
        self.cast_seen = seen.cast_dialog(kind, entries)
        self.open_dialog = kind if kind in DIALOGS_AT_CAST else None
        logger.info(f"After Cast the voter met: {self.cast_seen}.")

    @keyword("the dialog at cast should be ${expected}")
    def check_cast_dialog(self, expected):
        if self.cast_seen != expected:
            raise AssertionError(f"At cast the voter met {self.cast_seen!r}, expected {expected!r}")

    @keyword("the voter accepts the dialog")
    def accept(self):
        if self.open_dialog is None:
            raise AssertionError("No dialog is open to accept")
        paper = session.the_one(self.page.locator(dialog_paper(self.open_dialog)), "The open dialog")
        paper.locator(".ok-button").click()
        # MUI keeps the closing dialog visible while it fades out.
        paper.wait_for(state="hidden")
        self.open_dialog = None
        self.after_accept = self._first_visible(
            {"the cast confirmation": CONFIRM_OK, "the receipt": CONFIRMATION_SCREEN}
        )
        if self.after_accept == "the cast confirmation":
            self.open_dialog = "confirm"
        logger.info(f"After accepting, the voter met {self.after_accept}.")

    @keyword("the ballot should be cast without a second confirmation")
    def no_second_dialog(self):
        if self.after_accept != "the receipt":
            raise AssertionError(f"After accepting, the voter met {self.after_accept}")

    @keyword("the receipt should show a ballot ID")
    def read_receipt(self):
        self.page.locator(RECEIPT_ID).wait_for(timeout=session.TRANSITION_MS)
        self.receipt_id = seen.ballot_id(self.page.locator(RECEIPT_ID).inner_text())
        logger.info(f"The receipt shows ballot ID {self.receipt_id}.")

    @keyword("exactly one ballot should be stored: the fresh one on the receipt")
    def check_one_stored(self):
        """One valid ballot in the case's election. Its ID is compared with the receipt only when
        the row carries the ballot box's own ID (`ballot_id_source` "box"); a row that only
        repeats the receipt's ID proves nothing about it, so the case fails rather than compare it."""
        rows = self._stored_votes()
        stored = [(row["status"], row["election_id"]) for row in rows]
        if stored != [("valid", self.election.election)]:
            raise AssertionError(f"Stored ballots {stored}, expected one valid ballot in the case's election")
        (row,) = rows
        if row.get("ballot_id_source") != "box":
            raise AssertionError(
                f"The stored ballot carries a {row.get('ballot_id_source')!r} ID, not the ballot box's; "
                "the receipt cannot be checked against it"
            )
        if row["ballot_id"] != self.receipt_id:
            raise AssertionError(f"Stored ballot {row['ballot_id']}, the receipt shows {self.receipt_id}")
        if self.receipt_id == self.challenged_id:
            raise AssertionError("The receipt shows the challenged ballot's ID, not a fresh one")
        logger.info("One valid ballot is stored with the receipt's ID; the challenged ID is not stored.")

    @keyword("exactly one valid ballot should be stored in the election")
    def check_one_stored_hidden(self):
        """Under signed receipts the ballot box withholds the stored ballot's ID from the reads
        the harness has (`ballot_id_source` "hidden"), so this checks the voter, the election and
        the status; the receipt on screen is checked by its own step, not against the box."""
        rows = self._stored_votes()
        stored = [(row["status"], row["election_id"], row.get("voter")) for row in rows]
        expected = [("valid", self.election.election, 1)]
        if stored != expected:
            raise AssertionError(f"Stored ballots {stored}, expected {expected}")
        logger.info(f"One valid ballot of voter 1 is stored (ballot ID source: {rows[0].get('ballot_id_source')}).")

    @keyword("the receipt should show the ballot box's short ID")
    def check_receipt_short(self):
        if seen.ballot_id_kind(self.receipt_id or "") != "ballot box":
            raise AssertionError(f"The receipt shows {self.receipt_id}, not a ballot-box ID")
        if self.receipt_id == self.challenged_id:
            raise AssertionError("The receipt shows the challenged ballot's ID, not a fresh one")
