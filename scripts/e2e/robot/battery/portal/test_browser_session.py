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
