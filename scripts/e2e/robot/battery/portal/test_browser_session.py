# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from scripts.e2e.robot.battery.portal import browser_session as session


class Element:
    def __init__(self, text="", visible=True):
        self.text, self.visible, self.value, self.clicked, self.typed = text, visible, None, False, ""

    def is_visible(self):
        return self.visible

    def inner_text(self):
        return self.text

    def fill(self, value):
        self.value = value

    def click(self):
        self.clicked = True

    def press_sequentially(self, value):
        self.typed += value

    def wait_for(self, **_):
        pass


class Found:
    def __init__(self, elements):
        self.elements = elements

    def count(self):
        return len(self.elements)

    def nth(self, index):
        return self.elements[index]

    def __getattr__(self, name):
        (element,) = self.elements
        return getattr(element, name)


class Page:
    def __init__(self, elements):
        self.elements = elements

    def locator(self, selector):
        return Found(self.elements.get(selector, []))


class BrowserStartup(unittest.TestCase):
    def test_failed_connection_releases_the_sync_loop_for_the_next_case(self):
        api = mock.Mock()
        driver = api.sync_playwright.return_value.start.return_value
        driver.chromium.connect.side_effect = ConnectionError("browser unavailable")
        with (
            mock.patch.dict("sys.modules", {"playwright.sync_api": api}),
            mock.patch.dict("os.environ", {"PORTAL_BROWSER_WS_ENDPOINT": "ws://browser"}),
            mock.patch.object(session, "_shared", {}),
        ):
            with self.assertRaisesRegex(ConnectionError, "browser unavailable"):
                session.browser()
            driver.stop.assert_called_once_with()
            self.assertEqual({}, session._shared)


class Login(unittest.TestCase):
    def form(self, pin=False):
        elements = {"#kc-login": [Element()], 'input[name="username"]': [Element()],
                    'input[name="password"]': [Element()]}
        if pin:
            elements["#structured-password"] = [Element()]
        return Page(elements)

    def test_plain_form_gets_username_and_password(self):
        page = self.form()
        session.keycloak_login(page, {"username": "voter"}, "secret")
        self.assertEqual(page.elements['input[name="username"]'][0].value, "voter")
        self.assertEqual(page.elements['input[name="password"]'][0].value, "secret")
        self.assertTrue(page.elements["#kc-login"][0].clicked)

    def test_a_missing_field_stops_before_submitting(self):
        page = self.form()
        del page.elements['input[name="username"]']
        with self.assertRaisesRegex(AssertionError, "0 fields named 'username'"):
            session.keycloak_login(page, {"username": "voter"}, "secret")
        self.assertFalse(page.elements["#kc-login"][0].clicked)

    def test_a_pin_form_refuses_a_password_that_is_not_digits(self):
        page = self.form(pin=True)
        with self.assertRaisesRegex(AssertionError, "structured PIN"):
            session.keycloak_login(page, {"username": "voter"}, "secret")
        self.assertFalse(page.elements["#kc-login"][0].clicked)

    def test_a_pin_form_takes_digits(self):
        page = self.form(pin=True)
        session.keycloak_login(page, {"username": "voter"}, "123456")
        self.assertEqual(page.elements["#structured-password"][0].typed, "123456")


class Named(Element):
    def __init__(self, name):
        super().__init__()
        self.name = name

    def evaluate(self, script):
        assert "aria-labelledby" in script
        return self.name


class TheOne(unittest.TestCase):
    def test_a_unique_match_is_returned(self):
        found = Found([Named('dialog "Some selections are unfilled"')])
        self.assertIs(session.the_one(found, "The open dialog"), found)

    def test_an_ambiguous_match_names_each_element(self):
        found = Found([Named('dialog "Some selections are unfilled"'), Named('dialog "Cast your ballot?"')])
        with self.assertRaisesRegex(
            AssertionError,
            'The open dialog matched 2 elements: dialog "Some selections are unfilled", dialog "Cast your ballot\\?"',
        ):
            session.the_one(found, "The open dialog")

    def test_no_match_says_so(self):
        with self.assertRaisesRegex(AssertionError, "^The open dialog matched 0 elements$"):
            session.the_one(Found([]), "The open dialog")


class ScreenshotArguments(unittest.TestCase):
    def page(self):
        page = mock.MagicMock()
        page.url = "http://localhost:3000/tenant/t/event/e/election-chooser"
        page.locator.return_value.count.return_value = 0
        return page

    def test_a_string_mask_is_rejected_before_capturing(self):
        page = self.page()
        for mask in ("case-name", b"case-name"):
            with self.assertRaisesRegex(TypeError, "mask must be a sequence of selectors"):
                session.screenshot(page, "browser/x", mask=mask)
        page.screenshot.assert_not_called()

    def test_options_cannot_be_passed_by_position(self):
        with self.assertRaises(TypeError):
            session.screenshot(self.page(), "browser/x", [".audit-screen .auditable-ballot-data"])

    def test_options_bind_by_keyword(self):
        page = self.page()
        page.locator.return_value.count.side_effect = [0, 1]
        with mock.patch.dict(session.os.environ, {"KEYCLOAK_URL": "http://keycloak:8090/"}):
            session.screenshot(page, "browser/x", mask=[".auditable-ballot-data"], keep_on_failure=True)
        staged, name, diagnostic = session._staged.pop()
        self.assertEqual((name, diagnostic), ("browser/x", True))
        self.assertEqual(len(page.screenshot.call_args.kwargs["mask"]), 1)


class ExplorerBallotCapture(unittest.TestCase):
    def setUp(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        self.portal = voter_module
        self.voter = voter_module.PortalVoter()
        self.voter.page = mock.Mock()
        self.screen = self.voter.page.locator.return_value
        self.instructions = mock.Mock()
        self.instructions.count.return_value = 1
        self.instructions.inner_text.return_value = "Vote for no more than 2"
        self.marks = mock.Mock()
        self.marks.count.return_value = 0
        self.screen.locator.side_effect = {
            ".contest-description": self.instructions,
            f"{voter_module.CANDIDATE_INPUT}:checked": self.marks,
        }.__getitem__

    def test_only_the_unmarked_ballot_locator_is_captured(self):
        with mock.patch.object(self.voter, "check_order") as order, mock.patch.object(session, "screenshot") as capture:
            self.voter.capture_unmarked_council_ballot()
        order.assert_called_once_with("Alice", "Bob", "Carol")
        self.voter.page.locator.assert_called_once_with(self.portal.VOTING_SCREEN)
        capture.assert_called_once_with(self.voter.page, "browser/explorer-pc08/ballot-screen", element=self.screen)

    def test_old_instructions_and_selected_choices_prevent_capture(self):
        for instructions, marks in [("Vote for no more than 1", 0), ("Vote for no more than 2", 1)]:
            self.instructions.inner_text.return_value = instructions
            self.marks.count.return_value = marks
            with mock.patch.object(self.voter, "check_order"), mock.patch.object(session, "screenshot") as capture:
                with self.assertRaises(AssertionError):
                    self.voter.capture_unmarked_council_ballot()
                capture.assert_not_called()


class LoginError(unittest.TestCase):
    def test_visible_error_texts_only(self):
        page = Page({"#input-error": [Element(" Invalid  username or password. ")],
                     ".alert-error": [Element("hidden", visible=False)]})
        self.assertEqual(session.login_error(page), "Invalid username or password.")

    def test_no_error(self):
        self.assertEqual(session.login_error(Page({})), "none")


class Staging(unittest.TestCase):
    def run_case(self, passed):
        out = Path(tempfile.mkdtemp())
        for name, diagnostic in (("evidence", False), ("diagnostic", True)):
            staged = Path(tempfile.mkdtemp()) / "page.png"
            staged.write_bytes(b"png")
            session._staged.append((staged, f"browser/{name}", diagnostic))
        with mock.patch.object(session, "BuiltIn") as builtin, mock.patch.object(session, "logger"):
            builtin.return_value.get_variable_value.return_value = str(out)
            session.publish_screenshots(passed)
        return sorted(p.name for p in (out / "browser").glob("*.png")) if (out / "browser").exists() else []

    def test_a_passing_case_keeps_evidence_only(self):
        self.assertEqual(self.run_case(True), ["evidence.png"])

    def test_a_failing_case_keeps_diagnostics_only(self):
        self.assertEqual(self.run_case(False), ["diagnostic.png"])


if __name__ == "__main__":
    unittest.main()


class Shown(unittest.TestCase):
    STATE = {
        "path": "/tenant/90505c8a-23a9-4cdf-a26b-4e19f6a097d5/event/0D6F1A2B-3C4D-4E5F-8A9B-0C1D2E3F4A5B/election-chooser",
        "viewport": [1280, 900],
        "matches": [{"disabled": False, "box": [1, 2, 3, 4], "on_top": "itself"}],
        "dialogs": ["div.MuiDialog-root: Ballot " + "x" * 120 + " 11111111-2222-3333-4444-555555555555"],
    }

    def test_identifiers_in_the_path_and_dialogs_are_masked(self):
        text = session.describe(self.STATE)
        self.assertNotRegex(text, session.UUID)
        self.assertIn('"/tenant/<id>/event/<id>/election-chooser"', text)

    def test_a_dialog_is_masked_before_it_is_cut(self):
        (dialog,) = json.loads(session.describe(self.STATE))["dialogs"]
        self.assertTrue(dialog.endswith("<id>"))
        self.assertNotIn("1111", dialog)
        self.assertNotIn("5555", dialog)

    def test_credentials_are_redacted_too(self):
        state = dict(self.STATE, dialogs=["Bearer abcdefghijklmnopqrstuvwxyz0123456789"])
        self.assertNotIn("abcdefghijklmnopqrstuvwxyz0123456789", session.describe(state))


SECRETS = ("90505c8a-23a9-4cdf-a26b-4e19f6a097d5", "voter-0001", "eyJhbGciOi", "Could not verify", "$.selectionSet", "electionEventId")


def graphql(operation, status=200, body=None, readable=True):
    request = mock.Mock(url="http://h:8080/v1/graphql?x=1", resource_type="fetch",
                        post_data_json={"operationName": operation, "variables": {"electionEventId": SECRETS[0]}})
    response = mock.Mock(request=request, status=status, headers={})
    if readable:
        response.body.return_value = body if body is not None else json.dumps({"data": {"x": SECRETS[1]}}).encode()
    else:
        response.body.side_effect = RuntimeError("gone")
    return response


def errors(*codes):
    return json.dumps({"errors": [
        {"message": f"Could not verify JWT for {SECRETS[0]} {SECRETS[2]}", "extensions": {"code": code, "path": SECRETS[4]}}
        for code in codes
    ], "data": None}).encode()


class Requests(unittest.TestCase):
    def summary(self, *responses, failed=()):
        log = session.RequestLog(mock.Mock())
        for response in responses:
            log._response(response)
        for request in failed:
            log._failed(request)
        text = log.summary()
        for secret in SECRETS:
            self.assertNotIn(secret, text)
        return text

    def test_errors_on_the_voter_status_only(self):
        self.assertEqual(
            self.summary(graphql("GetVoterStatus", body=errors("invalid-jwt")), graphql("GetCastVotes")),
            "GetVoterStatus 2xx errors=true (jwt), GetCastVotes 2xx errors=false",
        )

    def test_errors_on_the_cast_votes_only(self):
        self.assertEqual(
            self.summary(graphql("GetVoterStatus"), graphql("GetCastVotes", body=errors("access-denied"))),
            "GetVoterStatus 2xx errors=false, GetCastVotes 2xx errors=true (access-denied)",
        )

    def test_errors_on_both(self):
        self.assertEqual(
            self.summary(graphql("GetVoterStatus", body=errors("unexpected", "validation-failed")),
                         graphql("GetCastVotes", body=errors("unexpected-payload"))),
            "GetVoterStatus 2xx errors=true (unexpected, validation-failed), GetCastVotes 2xx errors=true (action-failure)",
        )

    def test_an_answer_without_errors(self):
        self.assertEqual(self.summary(graphql("GetVoterStatus")), "GetVoterStatus 2xx errors=false")

    def test_an_answer_declared_over_the_limit_is_not_read(self):
        declared = graphql("GetVoterStatus", body=errors("invalid-jwt"))
        declared.headers = {"content-length": str(session.MAX_BODY_BYTES + 1)}
        self.assertEqual(self.summary(declared), "GetVoterStatus 2xx errors=unknown")
        declared.body.assert_not_called()

    def test_an_unreadable_or_oversized_answer_is_unknown(self):
        oversized = b"{" + b" " * session.MAX_BODY_BYTES + b"}"
        self.assertEqual(
            self.summary(graphql("GetVoterStatus", readable=False), graphql("GetCastVotes", body=oversized),
                         graphql("GetVoterStatus", body=b"<html>")),
            "GetVoterStatus 2xx errors=unknown, GetCastVotes 2xx errors=unknown, GetVoterStatus 2xx errors=unknown",
        )

    def test_an_operation_off_the_allowlist_is_other(self):
        self.assertEqual(self.summary(graphql("StealTokens", body=errors("invalid-jwt"))), "other 2xx errors=true (jwt)")

    def test_a_code_off_the_allowlist_is_other(self):
        self.assertEqual(
            self.summary(graphql("GetVoterStatus", body=errors(f"leak-{SECRETS[0]}"))),
            "GetVoterStatus 2xx errors=true (other)",
        )

    def test_publication_files_keep_only_their_status_class_and_other_requests_are_ignored(self):
        storage = mock.Mock(url=f"http://m/b/{SECRETS[0]}/summary.json?X-Amz-Signature=abc", resource_type="fetch")
        script = mock.Mock(request=mock.Mock(url="http://p/app.js", resource_type="script"), status=200)
        self.assertEqual(self.summary(script, failed=[storage]), "JSON file no response errors=n/a")

    def test_the_log_is_bounded_and_detaches(self):
        page = mock.Mock()
        log = session.RequestLog(page)
        for _ in range(session.MAX_REQUESTS + 5):
            log._response(graphql("GetCastVotes"))
        self.assertEqual(len(log.entries), session.MAX_REQUESTS)
        log.stop()
        self.assertEqual(page.remove_listener.call_args_list,
                         [mock.call("response", log._response), mock.call("requestfailed", log._failed)])

    def test_a_broken_request_never_breaks_the_log(self):
        broken = mock.Mock(request=mock.Mock(url=None, resource_type="fetch"), status=200)
        self.assertEqual(self.summary(broken), "no ballot list requests recorded")


class BallotListPage:
    """A page showing exactly the selectors in `visible`; the warning Alert reads `notice`."""

    def __init__(self, visible, notice=""):
        self.visible, self.notice = set(visible), notice

    def locator(self, selector):
        shown = selector in self.visible
        first = mock.Mock(is_visible=mock.Mock(return_value=shown), inner_text=mock.Mock(return_value=self.notice))
        return mock.Mock(first=first, count=mock.Mock(return_value=1 if shown else 0))

    def wait_for_timeout(self, _ms):
        pass


class Entry(unittest.TestCase):
    def enter(self, page):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        voter = voter_module.PortalVoter.__new__(voter_module.PortalVoter)
        voter.page, voter.language = page, "en"
        requests = mock.Mock(summary=mock.Mock(return_value="GetVoterStatus 2xx errors=true (jwt)"))
        clock = iter(range(0, 100_000, 50))
        with mock.patch.object(voter_module.PortalVoter, "_diagnose", return_value="screenshot sign-in.png"), \
             mock.patch.object(session.time, "monotonic", lambda: next(clock)):
            voter._enter_ballot_list(requests)
        return voter_module, voter

    def test_a_card_beside_a_transient_notice_enters(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        self.enter(BallotListPage({voter_module.CLICK_TO_VOTE, voter_module.CHOOSER_WARNING}, "The event is not published"))

    def test_a_card_beside_the_fetch_warning_still_enters(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        voter = voter_module.PortalVoter.__new__(voter_module.PortalVoter)
        voter.language = "en"
        self.enter(BallotListPage({voter_module.CLICK_TO_VOTE, voter._fetch_warning()}))

    def test_the_fetch_warning_without_a_card_is_a_distinct_product_failure(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        voter = voter_module.PortalVoter.__new__(voter_module.PortalVoter)
        voter.language = "en"
        with self.assertRaisesRegex(AssertionError, r"^PRODUCT WARNING at entry: the voter saw the portal's data-fetch warning on the ballot list, with no election card; requests: GetVoterStatus 2xx errors=true \(jwt\)"):
            self.enter(BallotListPage({voter._fetch_warning()}))

    def test_another_notice_without_a_card_waits_to_the_bound_and_is_a_harness_timeout(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        with self.assertRaisesRegex(AssertionError, r"^HARNESS TIMEOUT at entry: None of chooser, fetch warning appeared within 90s.*ballot list notice: 'The event is not published'"):
            self.enter(BallotListPage({voter_module.CHOOSER_WARNING}, "The event is not published"))

    def test_without_the_translation_the_case_keeps_the_bounded_wait(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        with mock.patch.object(voter_module, "TRANSLATIONS", Path("/nonexistent")), \
             self.assertRaisesRegex(AssertionError, r"^HARNESS TIMEOUT at entry: None of chooser appeared"):
            self.enter(BallotListPage({voter_module.CHOOSER_WARNING}, "There was a problem fetching the data."))

    def test_a_card_rendered_just_after_the_warning_still_enters(self):
        from scripts.e2e.robot.battery.portal import PortalVoter as voter_module

        voter = voter_module.PortalVoter.__new__(voter_module.PortalVoter)
        voter.language = "en"
        page = BallotListPage({voter._fetch_warning()})
        polls = {"card": 0}
        original = page.locator

        def locator(selector):
            found = original(selector)
            if selector == voter_module.CLICK_TO_VOTE:
                polls["card"] += 1
                found.first.is_visible.return_value = polls["card"] > 1
            return found

        page.locator = locator
        self.enter(page)
