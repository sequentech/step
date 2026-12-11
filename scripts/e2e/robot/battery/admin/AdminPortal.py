# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The battery's administrator in a real browser on the release admin portal.

Each case signs in with a fresh browser context, opens the data form of a record
of its own election event (see BatteryElection), changes one setting through the
form's own control, saves, reloads the page and reads the control again. Inputs
are found by the react-admin `source` they are bound to; README.md lists every
selector with the release file and line it comes from. Credentials and one-time
codes are passed as Python values and never logged or captured.
"""

import contextlib
import os
import urllib.parse

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import observations as seen

OTP_FORM = "#kc-message-code-login-form"
OTP_DIGITS = ".otp-input"
OTP_SUBMIT = "#kc-form-submit"
SAVE = ".RaToolbar-root button"
PORTAL_READY = "#root .layout"
ACCORDION = 'xpath=ancestor::div[contains(concat(" ", @class, " "), " MuiAccordion-root ")][1]'
ACCORDION_SUMMARY = ".MuiAccordionSummary-root"
AREA_EDIT = ".edit-area-icon"
AREA_DRAWER = ".MuiDrawer-paper"
FORMS = {
    "event": ("sequent_backend_election_event", "Data"),
    "election": ("sequent_backend_election", "Data"),
    "contest": ("sequent_backend_contest", None),
    "candidate": ("sequent_backend_candidate", None),
}
SCREENSHOTS = "admin-screenshots"
SETTINGS_TABS = {"look and feel": "Look & Feel", "integrations": "Integrations", "languages": "LANGUAGES"}
ADMIN_LANGUAGES = ["en", "es", "cat", "fr", "tl", "gl", "nl", "eu"]
LANGUAGE_SWITCH = "input.MuiSwitch-input"
_NORMAL_MODE = {}


def select_box(source):
    return f'[id="mui-component-select-{source}"]'


def select_option(source, value):
    return f'[id="menu-{source}"] li[role="option"][data-value="{value}"]'


def bound_input(source):
    return f'input[name="{source}"], textarea[name="{source}"]'


def admin_origin(url):
    parts = urllib.parse.urlsplit(url)
    return f"{parts.scheme}://{parts.netloc}"


def on_admin_portal(url, origin):
    parts = urllib.parse.urlsplit(url)
    return f"{parts.scheme}://{parts.netloc}" == origin and "/realms/" not in parts.path


@library(scope="TEST")
class AdminPortal:
    """Admin form keywords; the election event comes from BatteryElection."""

    def __init__(self):
        self.page = None
        self.form = None
        self.owner = None

    @property
    def election(self):
        return BuiltIn().get_library_instance("BatteryElection")

    @property
    def url(self):
        return os.environ["ADMIN_PORTAL_URL"].rstrip("/")

    @contextlib.contextmanager
    def _one_time_codes(self):
        """The tenant's email code step in its test mode, as the stack bootstrap enrolls it."""
        runtime = self.election
        runtime._runtime()
        keycloak = runtime.client.Keycloak()
        config = runtime.bootstrap.email_otp_config(keycloak)
        path = f"{runtime.client.TENANT_REALM}/authentication/config/{config['id']}"
        original = config["config"].get("test-mode", "false")
        _NORMAL_MODE.setdefault("test-mode", original)
        config["config"]["test-mode"] = "true"
        keycloak.admin("PUT", path, config, expect=(204,))
        try:
            yield config["config"].get("test-mode-code", "123456")
        finally:
            config["config"]["test-mode"] = original
            keycloak.admin("PUT", path, config, expect=(204,))

    @keyword("the administrator signs in to the admin portal")
    def sign_in(self):
        self.election._runtime()
        env = self.election.client.ENV
        self.page = session.new_page()
        origin = admin_origin(self.url)
        with self._one_time_codes() as code:
            self.page.goto(self.url + "/")
            session.keycloak_login(
                self.page, {"username": env["ADMIN_USERNAME"]}, env["ADMIN_PASSWORD"]
            )
            step = session.first_visible(self.page, {"code": OTP_FORM, "portal": PORTAL_READY})
            if step == "code":
                self.page.locator(OTP_DIGITS).first.click()
                self.page.keyboard.type(code)
                self.page.locator(OTP_SUBMIT).click()
            self.page.wait_for_url(
                lambda url: on_admin_portal(url, origin), timeout=session.TRANSITION_MS
            )
        logger.info(f"The administrator is on the admin portal at {session.path_of(self.page)}.")

    def _record_id(self, owner):
        return self.election.stored_item(owner, "id")["id"]

    def _open(self, form, owner):
        resource, tab = FORMS[form]
        self.page.goto(f"{self.url}/{resource}/{self._record_id(owner)}")
        if tab:
            self.page.get_by_role("tab", name=tab, exact=True).click(timeout=session.TRANSITION_MS)
        self.page.locator(SAVE).first.wait_for(timeout=session.TRANSITION_MS)
        self.form, self.owner = form, owner

    def _open_area(self):
        resource, _ = FORMS["event"]
        self.page.goto(f"{self.url}/{resource}/{self.election.event}")
        self.page.get_by_role("tab", name="Areas", exact=True).click(timeout=session.TRANSITION_MS)
        self.page.locator(AREA_EDIT).first.click(timeout=session.TRANSITION_MS)
        self.page.locator(f"{AREA_DRAWER} {SAVE}").first.wait_for(timeout=session.TRANSITION_MS)
        self.form, self.owner = "area", "area"

    def _open_settings(self, tab):
        self.page.goto(f"{self.url}/settings/")
        self.page.get_by_role("tab", name=SETTINGS_TABS[tab], exact=True).click(
            timeout=session.TRANSITION_MS
        )
        self.form, self.owner = "settings", tab

    @keyword("the tenant administrator opens the ${tab:look and feel|integrations|languages} settings")
    def open_settings(self, tab):
        self._open_settings(tab)
        if tab != "languages":
            self.page.locator(SAVE).first.wait_for(timeout=session.TRANSITION_MS)
        else:
            self.page.locator(LANGUAGE_SWITCH).first.wait_for(timeout=session.TRANSITION_MS)

    def _language_switch(self, code):
        return self.page.locator(LANGUAGE_SWITCH).nth(ADMIN_LANGUAGES.index(code))

    @keyword('the tenant administrator turns the language "${code}" ${state}')
    def turn_language(self, code, state):
        if state not in ("on", "off"):
            raise ValueError(f"A language is turned on or off, not {state!r}")
        box = self._language_switch(code)
        if box.is_checked() == (state == "on"):
            raise AssertionError(f"The language {code} is already {state}")
        with self._saved():
            box.click(force=True)

    @keyword('the language "${code}" should be ${state} in the settings')
    def check_language(self, code, state):
        actual = "on" if self._language_switch(code).is_checked() else "off"
        if actual != state:
            raise AssertionError(f"The settings show the language {code} {actual}, not {state}")

    @keyword("the administrator opens the ${form:event|election|contest} data form")
    def open_form(self, form):
        self._open(form, form)

    @keyword("the administrator opens the data form of candidate ${name}")
    def open_candidate(self, name):
        self._open("candidate", f"candidate {name}")

    @keyword("the administrator opens the area form from the event's areas")
    def open_area(self):
        self._open_area()

    def _reveal(self, selector):
        control = self.page.locator(selector).first
        control.wait_for(state="attached", timeout=session.TRANSITION_MS)
        accordion = control.locator(ACCORDION)
        if accordion.count():
            summary = accordion.locator(ACCORDION_SUMMARY).first
            if summary.get_attribute("aria-expanded") != "true":
                summary.click()
        return control

    @keyword('the administrator chooses "${value}" for "${source}"')
    def choose(self, value, source):
        self._reveal(select_box(source)).click()
        self.page.locator(select_option(source, value)).click()
        self.page.locator(f'[id="menu-{source}"]').wait_for(state="hidden")

    @keyword('the administrator turns "${source}" ${state}')
    def turn(self, source, state):
        if state not in ("on", "off"):
            raise ValueError(f"A switch is turned on or off, not {state!r}")
        self._reveal(bound_input(source)).set_checked(state == "on", force=True)

    @keyword('the administrator writes "${text}" in "${source}"')
    def write(self, text, source):
        self._reveal(bound_input(source)).fill(text)

    @contextlib.contextmanager
    def _saved(self):
        with self.page.expect_response(
            lambda response: response.request.method == "POST"
            and "/v1/graphql" in response.url
            and "mutation" in (response.request.post_data or ""),
            timeout=session.TRANSITION_MS,
        ) as saved:
            yield
        response = saved.value
        if response.status != 200 or "errors" in response.json():
            raise AssertionError(f"The admin portal's save returned HTTP {response.status} with errors")

    @keyword("the administrator saves the form")
    def save(self):
        scope = f"{AREA_DRAWER} " if self.form == "area" else ""
        with self._saved():
            self.page.locator(f"{scope}{SAVE}").first.click()

    @keyword("the administrator reloads the form")
    def reload(self):
        if self.form == "area":
            self._open_area()
        elif self.form == "settings":
            self.open_settings(self.owner)
        else:
            self._open(self.form, self.owner)

    @keyword('the form should show "${value}" for "${source}"')
    def check_value(self, value, source):
        actual = self._reveal(bound_input(source)).input_value()
        if actual != value:
            raise AssertionError(f"The {self.form} form shows {actual!r} for {source}, not {value!r}")
        logger.info(f"The {self.form} form shows {value!r} for {source}.")

    @keyword('the switch "${source}" should be ${state}')
    def check_switch(self, source, state):
        actual = "on" if self._reveal(bound_input(source)).is_checked() else "off"
        if actual != state:
            raise AssertionError(f"The {self.form} form shows {source} {actual}, not {state}")
        logger.info(f"The {self.form} form shows {source} {state}.")

    @keyword("a screenshot of the admin form named ${name} is saved")
    def screenshot(self, name):
        reason = seen.capture_refusal(
            self.page.url,
            os.environ.get("KEYCLOAK_URL", ""),
            self.page.locator('input[type="password"]').count(),
        )
        if reason:
            raise AssertionError(f"No screenshot: {reason}")
        session.screenshot(self.page, SCREENSHOTS, name)

    @keyword("the sign-in code step is back to its normal mode")
    def restore_code_step(self):
        """Put back the mode seen before the first sign-in, in case a case stopped inside one."""
        if "test-mode" not in _NORMAL_MODE:
            return
        runtime = self.election
        runtime._runtime()
        keycloak = runtime.client.Keycloak()
        config = runtime.bootstrap.email_otp_config(keycloak)
        if config["config"].get("test-mode") != _NORMAL_MODE["test-mode"]:
            config["config"]["test-mode"] = _NORMAL_MODE["test-mode"]
            path = f"{runtime.client.TENANT_REALM}/authentication/config/{config['id']}"
            keycloak.admin("PUT", path, config, expect=(204,))

    @keyword("the admin browser session is closed")
    def close(self):
        session.close_page(self.page)
        self.page = None
