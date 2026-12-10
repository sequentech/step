# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""One synthetic voter in a real browser on the release voting portal.

Each case gets a fresh browser context and the first synthetic voter of the
case's own election event (see BatteryElection). The challenged ballot is
downloaded into a private temporary directory and opened with the release
sequent-core tool outside the portal session; only its meaning and the
verification verdict are logged. The cast ballot is never opened. Nothing
logged or captured contains a password, a token or a cookie.
"""

import json
import os
import shutil
import tempfile
import time
from pathlib import Path

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.portal import audit_tool
from scripts.e2e.robot.battery.portal import observations as seen

TRANSITION_MS = 90_000
ACTION_MS = 30_000
UNDER_VOTE = "errors.implicit.underVote"

# Selectors, each from the release source; README.md lists file and line.
LOGIN_BUTTON = "#kc-login"
LOGIN_PASSWORD = 'input[name="password"]'
LOGIN_STRUCTURED_PIN = "#structured-password"
CLICK_TO_VOTE = ".election-item .click-to-vote-button"
START_VOTING = ".start-voting-button"
DEMO_DIALOG = ".demo-dialog"
ELIGIBILITY_CHECKBOX = ".security-confirmation-checkbox input[type=checkbox]"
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
UNFILLED_OK = ".unfilled-contests-dialog .ok-button"
UNFILLED_ITEM = ".unfilled-contests-dialog .unfilled-contest"
CONFIRM_OK = ".confirm-cast-ballot-dialog .ok-button"
RECEIPT_ID = ".confirmation-screen .ballot-id-value-desktop"
CONFIRMATION_SCREEN = ".confirmation-screen"


@library(scope="TEST")
class PortalVoter:
    """Browser keywords; the election itself comes from BatteryElection."""

    def __init__(self):
        self.playwright = self.browser = self.context = self.page = None
        self.private = None
        self.next_dialog = None
        self.cast_seen = None
        self.after_accept = None
        self.review_id = None
        self.audit = None
        self.challenged = None
        self.receipt_id = None

    # Session

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    def _env(self, name):
        value = os.environ.get(name)
        if not value:
            raise AssertionError(f"{name} is not set for the browser lane")
        return value.rstrip("/")

    def _open_browser(self):
        from playwright.sync_api import sync_playwright

        portal = self._env("VOTING_PORTAL_URL")
        options = seen.launch_options(portal, self._env("KEYCLOAK_URL"))
        self.playwright = sync_playwright().start()
        endpoint = os.environ.get("PORTAL_BROWSER_WS_ENDPOINT")
        if endpoint:
            self.browser = self.playwright.chromium.connect(
                endpoint, headers={"x-playwright-launch-options": json.dumps(options)}
            )
        else:
            self.browser = self.playwright.chromium.launch(
                executable_path=os.environ.get("CHROMIUM_EXECUTABLE_PATH") or None, **options
            )
        self.context = self.browser.new_context(
            viewport={"width": 1280, "height": 900}, locale="en-US", accept_downloads=True
        )
        self.page = self.context.new_page()
        self.page.set_default_timeout(ACTION_MS)
        self.private = Path(tempfile.mkdtemp(prefix="portal-voter-"))

    def _first_visible(self, choices, timeout_ms=TRANSITION_MS):
        """Wait until one of {name: selector} is visible and return its name."""
        deadline = time.monotonic() + timeout_ms / 1000
        while time.monotonic() < deadline:
            for name, selector in choices.items():
                if self.page.locator(selector).first.is_visible():
                    return name
            self.page.wait_for_timeout(250)
        raise AssertionError(
            f"None of {', '.join(choices)} appeared within {timeout_ms // 1000}s "
            f"(page path {self._path()})"
        )

    def _path(self):
        """The page path without query or fragment, which may carry OAuth codes."""
        try:
            return self.page.evaluate("window.location.pathname")
        except Exception as error:  # noqa: BLE001 - diagnostics only
            return f"unknown ({type(error).__name__})"

    @keyword("a fresh browser session is opened for the voter")
    def fresh_session(self):
        self._open_browser()
        logger.info("Opened a new browser context with no cookies or storage.")

    @keyword("the browser session is closed")
    def close(self):
        for closer in (self.context, self.browser):
            if closer is not None:
                try:
                    closer.close()
                except Exception as error:  # noqa: BLE001 - teardown keeps going
                    logger.warn(f"Closing the browser failed: {type(error).__name__}")
        if self.playwright is not None:
            self.playwright.stop()
        if self.private is not None:
            shutil.rmtree(self.private, ignore_errors=True)
        self.playwright = self.browser = self.context = self.page = self.private = None

    @keyword("a screenshot named ${name} is saved")
    def screenshot(self, name):
        """Save the visible page under portal/ in the Robot output directory."""
        output = Path(BuiltIn().get_variable_value("${OUTPUT DIR}")) / "portal"
        output.mkdir(parents=True, exist_ok=True)
        target = output / f"{name}.png"
        self.page.screenshot(path=str(target))
        logger.info(
            f'<a href="portal/{name}.png"><img src="portal/{name}.png" width="640"></a>', html=True
        )

    # Voter journey

    @keyword("the voter signs in to the voting portal")
    def sign_in(self):
        election = self.election
        username = election.voter(1)
        tenant = os.environ["SUPER_ADMIN_TENANT_ID"]
        portal = self._env("VOTING_PORTAL_URL")
        self.page.goto(f"{portal}/tenant/{tenant}/event/{election.event}/login?lang=en")
        if self._first_visible({"login": LOGIN_BUTTON, "chooser": CLICK_TO_VOTE}) == "login":
            username_box = self.page.locator('input[name="username"]')
            if username_box.count():
                username_box.fill(username)
            pin = self.page.locator(LOGIN_STRUCTURED_PIN)
            if pin.count() and pin.is_visible():
                pin.click()
                pin.press_sequentially(username)
            else:
                # The synthetic census sets each voter's password to the username.
                self.page.locator(LOGIN_PASSWORD).fill(username)
            self.page.locator(LOGIN_BUTTON).click()
        self._first_visible({"chooser": CLICK_TO_VOTE})
        if not self.page.evaluate("window.isSecureContext"):
            raise AssertionError("The portal did not run as a secure context")
        logger.info("Voter 1 signed in through the event realm's login form.")

    @keyword("the voter starts voting")
    def start_voting(self):
        if self._first_visible({"chooser": CLICK_TO_VOTE, "start": START_VOTING}) == "chooser":
            self.page.locator(CLICK_TO_VOTE).first.click()
        if self._first_visible({"start": START_VOTING, "demo": DEMO_DIALOG}) == "demo":
            raise AssertionError("The portal treats the election as a demo")
        checkbox = self.page.locator(ELIGIBILITY_CHECKBOX)
        if checkbox.count() and checkbox.is_visible():
            checkbox.check()
        self.page.locator(START_VOTING).click()
        self.page.locator(VOTING_CANDIDATE).first.wait_for(timeout=TRANSITION_MS)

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
        self.page.locator(NEXT_BUTTON).click()
        self.next_dialog = self._first_visible({"warning": NEXT_WARNING, "none": REVIEW_CAST})
        logger.info(f"After Next the voter met: {self.next_dialog}.")

    @keyword("no warning should appear before the review")
    def no_next_warning(self):
        if self.next_dialog != "none":
            raise AssertionError(f"A {self.next_dialog} dialog appeared at Next")

    @keyword("the review should show only ${names}")
    def check_review(self, names):
        expected = sorted(name.strip() for name in names.split(","))
        actual = sorted(t.strip() for t in self.page.locator(REVIEW_CANDIDATE_TITLE).all_inner_texts())
        if actual != expected:
            raise AssertionError(f"The review shows {actual}, expected {expected}")
        self.review_id = seen.ballot_id(self.page.locator(REVIEW_BALLOT_ID).inner_text())
        logger.info(f"The review shows {', '.join(actual)} with ballot ID {self.review_id}.")

    def _help_dialog_has_audit(self):
        self.page.locator(REVIEW_HELP_BUTTON).click()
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
        self.page.locator(AUDIT_CONFIRM).click()
        download_button = self.page.locator(AUDIT_SCREEN_DOWNLOAD)
        download_button.wait_for(timeout=TRANSITION_MS)
        with self.page.expect_download() as pending:
            download_button.click()
        target = self.private / "challenged-ballot.json"
        pending.value.save_as(str(target))
        self.challenged = json.loads(target.read_text())
        logger.info("The challenged ballot was downloaded to a private directory.")

    def _verify(self, ballot):
        return audit_tool.run(
            "verify",
            {
                "auditable_ballot": ballot,
                "ballot_style": self.election.published_style(),
                "expected_ballot_id": self.review_id,
            },
            self.private,
        )

    @keyword("the downloaded ballot should open correctly against the published election key")
    def check_opens(self):
        self.audit = self._verify(self.challenged)
        published_key = self.election.published_style()["public_key"]["public_key"]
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

    @keyword("the review should have flagged the council contest as under-voted: ${flagged}")
    def check_alert(self, flagged):
        (contest,) = self.audit["contests"]
        actual = "yes" if UNDER_VOTE in contest["invalid_alerts"] else "no"
        if actual != flagged:
            raise AssertionError(f"Under-vote alert in the ballot: {actual}, expected {flagged}")

    @keyword("its ballot ID should be the one the review screen displayed")
    def check_ballot_id(self):
        if not (self.audit["ballot_id_matches_file"] and self.audit["ballot_id_matches_expected"]):
            raise AssertionError(
                f"Recomputed ID {self.audit['ballot_id']}, file {self.audit['ballot_id_in_file']}, "
                f"review {self.review_id}"
            )
        logger.info(f"The recomputed ballot ID equals the review's {self.review_id}.")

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
        return self.election.admin.query(
            """query ($event: uuid!) {
              rows: sequent_backend_cast_vote(where: {election_event_id: {_eq: $event}}) {
                ballot_id status election_id
              }
            }""",
            {"event": self.election.event},
        )["rows"]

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
        logger.info(f"After Cast the voter met: {self.cast_seen}.")

    @keyword("the dialog at cast should be ${expected}")
    def check_cast_dialog(self, expected):
        if self.cast_seen != expected:
            raise AssertionError(f"At cast the voter met {self.cast_seen!r}, expected {expected!r}")

    @keyword("the voter accepts the dialog")
    def accept(self):
        if self.page.locator(UNFILLED_OK).is_visible():
            self.page.locator(UNFILLED_OK).click()
        else:
            self.page.locator(CONFIRM_OK).click()
        self.after_accept = self._first_visible(
            {"the cast confirmation": CONFIRM_OK, "the receipt": CONFIRMATION_SCREEN}
        )
        logger.info(f"After accepting, the voter met {self.after_accept}.")

    @keyword("the ballot should be cast without a second confirmation")
    def no_second_dialog(self):
        if self.after_accept != "the receipt":
            raise AssertionError(f"After accepting, the voter met {self.after_accept}")

    @keyword("the receipt should show a ballot ID")
    def read_receipt(self):
        self.page.locator(RECEIPT_ID).wait_for(timeout=TRANSITION_MS)
        self.receipt_id = seen.ballot_id(self.page.locator(RECEIPT_ID).inner_text())
        logger.info(f"The receipt shows ballot ID {self.receipt_id}.")

    @keyword("exactly one ballot should be stored: the fresh one on the receipt")
    def check_one_stored(self):
        rows = self._stored_votes()
        stored = [(row["ballot_id"], row["status"], row["election_id"]) for row in rows]
        expected = [(self.receipt_id, "valid", self.election.election)]
        if stored != expected:
            raise AssertionError(f"Stored ballots {stored}, expected {expected}")
        if self.receipt_id == self.review_id:
            raise AssertionError("The receipt shows the first review's ballot ID, not a fresh one")
        logger.info("One valid ballot is stored with the receipt's ID, a fresh ballot ID.")
