# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The battery's administrator in a real browser on the release admin portal.

Each case signs in at the portal's root with a fresh browser context, then reaches
the data form of a record of its own election event (see BatteryElection) the way
an administrator does: the sidebar's event search and tree, the record's tabs, or
the Settings menu entry. It changes one setting through the form's own control,
saves, leaves the form and opens it again through the same navigation, and reads
the control. After sign-in the page is never loaded by address, so the browser
does not go back through the sign-in redirect. Inputs are found by the
react-admin `source` they are bound to; README.md lists every selector with the
release file and line it comes from. Credentials and one-time codes are passed
as Python values and never logged or captured.
"""

import contextlib
import json
import os
import re
import time
import urllib.parse

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.journeys import diagnostics
from scripts.e2e.robot.battery.admin import framing
from scripts.e2e.robot.battery.portal import browser_session as session
from scripts.e2e.robot.battery.portal import observations as seen

OTP_FORM = "#kc-message-code-login-form"
OTP_DIGITS = ".otp-input"
OTP_SUBMIT = "#kc-form-submit"
TOOLBAR = '[role="toolbar"]'
FORM_TOOLBAR = f"form {TOOLBAR}"
SAVE = f"{FORM_TOOLBAR} button"
SAVE_PERMISSION = {
    "event": "election-event-write",
    "election": "election-write",
    "contest": "contest-write",
    "candidate": "contest-write",
    "area": "area-write",
    "settings": "tenant-write",
}
PORTAL_READY = "#root .layout"
ACCORDION = 'xpath=ancestor::div[contains(concat(" ", @class, " "), " MuiAccordion-root ")][1]'
ACCORDION_SUMMARY = ".MuiAccordionSummary-root"
AREA_EDIT = ".edit-area-icon"
AREA_DRAWER = ".MuiDrawer-paper"
SIDEBAR = ".RaSidebar-paper"
TREE_SEARCH = "Search"
SETTINGS_MENU = 'a[href="/settings"]'
EVENTS_MENU = 'a[href="/sequent_backend_election_event"]'
TREE = [
    ("event", "sequent_backend_election_event"),
    ("election", "sequent_backend_election"),
    ("contest", "sequent_backend_contest"),
    ("candidate", "sequent_backend_candidate"),
]
DATA_TABS = {"event": "Data", "election": "Data"}
# Selectors Playwright evaluates inside another element (locator.locator, filter(has=...)).
# They are relative to that element, so none may start with the scope element itself.
SCOPED = {
    "form": (TOOLBAR,),
    "accordion": (ACCORDION_SUMMARY,),
    "sidebar": (SETTINGS_MENU, EVENTS_MENU),
}
SCREENSHOTS = "admin-screenshots"
# CustomLayout keeps the app bar drawn at the top while the page scrolls; its actions hold the
# account menu ("Welcome, <name>"), version and language.
APP_BAR = ".MuiAppBar-root"
ACCOUNT = f"{APP_BAR} .header-actions"
SETTINGS_TABS = {"look and feel": "Look & Feel", "integrations": "Integrations", "languages": "LANGUAGES"}
ADMIN_LANGUAGES = ["en", "es", "cat", "fr", "tl", "gl", "nl", "eu"]
LANGUAGE_SWITCH = "input.MuiSwitch-input"
_NORMAL_MODE = {}


def select_box(source, scope="form"):
    """The combobox of the innermost MUI FormControl holding the select's hidden input[name=<source>]."""
    holds = f'input[name="{source}"]'
    control = (
        f"div.MuiFormControl-root:has({holds})"
        f":not(:has(div.MuiFormControl-root {holds}))"
    )
    return f'{scope} {control} [role="combobox"]'


def select_option(source, value):
    return f'[id="menu-{source}"] li[role="option"][data-value="{value}"]'


def bound_input(source):
    return f'input[name="{source}"], textarea[name="{source}"]'


def field_root(source, scope="form"):
    """The innermost MUI FormControl holding the field bound to <source>: its label and control."""
    holds = bound_input(source)
    nested = ", ".join(f"div.MuiFormControl-root {part.strip()}" for part in holds.split(","))
    return f"{scope} div.MuiFormControl-root:has({holds}):not(:has({nested}))"


def edited_control(source, kind, scope="form"):
    """What a screenshot of an edited control shows: a switch with its label, or the field's root."""
    if kind == "switch":
        return f'{scope} label:has(input[name="{source}"])'
    return field_root(source, scope)


def tree_link(resource, record_id):
    return f'a[href="/{resource}/{record_id}"]'


def tree_levels(form):
    """The tree levels clicked, from the event down, to reach a form."""
    kinds = [kind for kind, _ in TREE]
    return TREE[: kinds.index(form) + 1]


def capture(page, name, element, mask=()):
    """Stage <SCREENSHOTS>/<name>.png of one element through the portal's screenshot rules."""
    if isinstance(mask, str):
        raise TypeError("mask is a list of selectors, not one string")
    session.screenshot(page, name=f"{SCREENSHOTS}/{name}", mask=tuple(mask), element=element)


def switch_label(source):
    """The label MUI's FormControlLabel wraps around a react-admin BooleanInput's switch."""
    return f'form label:has(input[name="{source}"])'


def toggle(target, switch, want, what, wait, timeout_ms=10_000, step_ms=100):
    """Click `target` as a user would and require `switch` to reach `want` (True for on)."""
    before = switch.is_checked()
    state = "on" if before else "off"
    if switch.is_disabled():
        raise AssertionError(
            f"The release form does not let this administrator change {what}: "
            f"the switch is disabled, state stayed {state}"
        )
    if before == want:
        raise AssertionError(f"{what} is already {state}")
    target.click()
    waited = 0
    while switch.is_checked() != want:
        if waited >= timeout_ms:
            raise AssertionError(
                f"The release form does not let this administrator change {what}: "
                f"state stayed {state} after the click"
            )
        wait(step_ms)
        waited += step_ms


def on_route(path, href):
    """The router shows `href`'s page, possibly with a tab segment after it."""
    path, href = path.rstrip("/"), href.rstrip("/")
    return path == href or path.startswith(href + "/")


def reads_record(method, url, body, table, record):
    """A GraphQL query (not a mutation) that names the record's table and id."""
    body = body or ""
    return (
        method == "POST"
        and "/v1/graphql" in url
        and "mutation" not in body
        and table in body
        and record in body
    )


def is_event_list(url):
    """The Election Events list route itself, not an event's own page under it."""
    path = urllib.parse.urlsplit(url).path.rstrip("/")
    return path == EVENTS_MENU.split('"')[1]


FRAMES = "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())))"
POLL_MS = 100
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.IGNORECASE)
EMAIL = re.compile(r"[\w.+-]+@[\w-]+(\.[\w-]+)+")
NUMBER = re.compile(r"\d{4,}")
PAGE_STATE = """node => ({
  path: location.pathname,
  edited_form_connected: node.isConnected,
  forms_with_toolbar: [...document.querySelectorAll('form')].filter(f => f.querySelector('[role="toolbar"]')).length,
  tab: (document.querySelector('[role="tab"][aria-selected="true"]') || {}).textContent || '',
  dialogs: [...document.querySelectorAll('[role="dialog"], [role="alertdialog"]')].map(d => d.innerText),
  alerts: [...document.querySelectorAll('[role="alert"], .MuiSnackbar-root')].map(a => a.innerText),
})"""


QUOTE_LIMIT = 160


def redact(text):
    """Tokens and credentials (journeys/diagnostics.py), then identifiers, addresses and long numbers."""
    text = diagnostics.redact(str(text))
    return NUMBER.sub("<n>", EMAIL.sub("<email>", UUID.sub("<id>", text)))


def quote(text, limit=QUOTE_LIMIT):
    """Page text for a diagnostic: redacted whole, then cut, so a cut never keeps part of a secret."""
    return redact(" ".join(str(text).split()))[:limit]


def describe_page(seen):
    parts = [
        f"route {redact(seen.get('path'))}",
        "edited form still on the page" if seen.get("edited_form_connected") else "edited form gone",
        f"{seen.get('forms_with_toolbar')} form(s) with a toolbar",
        f"selected tab {quote(seen.get('tab') or 'none')!r}",
    ]
    for kind in ("dialogs", "alerts"):
        texts = [quote(text) for text in seen.get(kind) or []]
        parts.append(f"{kind}: {texts}" if texts else f"no {kind}")
    return "; ".join(parts)


def operation(request):
    body = request.post_data or ""
    try:
        name = json.loads(body).get("operationName")
    except (ValueError, AttributeError):
        name = None
    if not name:
        found = re.search(r"\b(query|mutation)\s+(\w+)", body)
        name = found.group(2) if found else "unnamed operation"
    return name


class GraphqlTraffic:
    """The admin portal's GraphQL requests from the moment a save is clicked.

    A saved form's onSuccess refreshes every query react-admin holds (for the event
    form: EditElectionEventData.tsx:105-112), and the event editor navigates again
    whenever its record changes (ElectionEventTabs.tsx:276-281). Leaving while that
    refresh is still answering lets the editor's own navigation supersede the
    administrator's, and the edited form stays. `settle` returns once two animation
    frames pass with no GraphQL request open and no route change.
    """

    EVENTS = ("request", "requestfinished", "requestfailed")

    def __init__(self, page):
        self.page, self.pending = page, []
        self._handlers = dict(zip(self.EVENTS, (self._started, self._ended, self._ended)))
        for event, handler in self._handlers.items():
            page.on(event, handler)

    def _started(self, request):
        if request.method == "POST" and "/v1/graphql" in request.url:
            self.pending.append(request)

    def _ended(self, request):
        if request in self.pending:
            self.pending.remove(request)

    def settle(self, timeout_ms):
        deadline = time.monotonic() + timeout_ms / 1000
        try:
            while True:
                quiet, before = not self.pending, self.page.url
                self.page.evaluate(FRAMES)
                if quiet and not self.pending and self.page.url == before:
                    return
                if time.monotonic() >= deadline:
                    names = sorted({operation(request) for request in self.pending})
                    raise AssertionError(
                        f"The admin portal did not settle after the save: open GraphQL requests {names}, "
                        f"route {redact(urllib.parse.urlsplit(self.page.url).path)}"
                    )
                if self.pending:
                    self.page.wait_for_timeout(POLL_MS)
        finally:
            self.close()

    def close(self):
        for event, handler in self._handlers.items():
            self.page.remove_listener(event, handler)
        self._handlers = {}


def leave_for_event_list(page, link, content):
    """Follow `link` to the Election Events list and see the edited content itself go.

    The release list sends the administrator straight on to the newest event
    (ElectionEventList.tsx:67-73), which can be the event just edited, so a
    toolbar may be drawn again at once. The destination is known by the
    navigation to the list route, and the departure by the edited DOM node
    being disconnected: a form drawn afresh is another node.
    """
    node = content.element_handle(timeout=session.TRANSITION_MS)
    with page.expect_event(
        "framenavigated",
        predicate=lambda frame: frame == page.main_frame and is_event_list(frame.url),
        timeout=session.TRANSITION_MS,
    ):
        link.click(timeout=session.TRANSITION_MS)
    try:
        page.wait_for_function("node => !node.isConnected", arg=node, timeout=session.TRANSITION_MS)
    except Exception as error:
        if type(error).__name__ != "TimeoutError":
            raise
        raise AssertionError(
            "After the Election Events link the edited form was still on the page: "
            + describe_page(page.evaluate(PAGE_STATE, node))
        ) from None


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
        self.edited = None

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

    def _record_id(self, kind, owner):
        if kind == "event":
            return self.election.event
        return self.election.stored_item(owner, "id")["id"]

    def _event_name(self):
        row = self.election.stored_item("event", "presentation")
        return row["presentation"]["i18n"]["en"]["name"]

    def _go(self, link):
        """Click a sidebar link and wait for the router to show its page (a tab may follow its path)."""
        sidebar = self.page.locator(SIDEBAR)
        target = sidebar.locator(link).first
        href = target.get_attribute("href", timeout=session.TRANSITION_MS)
        target.click(timeout=session.TRANSITION_MS)
        self.page.wait_for_url(
            lambda url: on_route(urllib.parse.urlsplit(url).path, href),
            timeout=session.TRANSITION_MS,
        )

    def _follow_tree(self, form, owner):
        search = self.page.locator(SIDEBAR).get_by_label(TREE_SEARCH, exact=True)
        name = self._event_name()
        if search.input_value(timeout=session.TRANSITION_MS) != name:
            search.fill(name)
        for kind, resource in tree_levels(form):
            record_owner = owner if kind == form else kind
            self._go(tree_link(resource, self._record_id(kind, record_owner)))

    def _open(self, form, owner):
        self._follow_tree(form, owner)
        tab = DATA_TABS.get(form)
        if tab:
            self.page.get_by_role("tab", name=tab, exact=True).click(timeout=session.TRANSITION_MS)
        self._save_offered("", form)
        self.form, self.owner = form, owner

    def _open_area(self):
        self._follow_tree("event", "event")
        self.page.get_by_role("tab", name="Areas", exact=True).click(timeout=session.TRANSITION_MS)
        self.page.locator(AREA_EDIT).first.click(timeout=session.TRANSITION_MS)
        self._save_offered(f"{AREA_DRAWER} ", "area")
        self.form, self.owner = "area", "area"

    def _save_offered(self, scope, form):
        """The form's toolbar is drawn; its Save button only for an administrator allowed to save."""
        self.page.locator(f"{scope}{FORM_TOOLBAR}").first.wait_for(timeout=session.TRANSITION_MS)
        if not self.page.locator(f"{scope}{SAVE}").count():
            raise AssertionError(
                f"The {form} form offers no Save button to this administrator; the release shows it "
                f"only with the {SAVE_PERMISSION[form]} permission"
            )

    def _open_settings(self, tab):
        self._go(SETTINGS_MENU)
        self.page.get_by_role("tab", name=SETTINGS_TABS[tab], exact=True).click(
            timeout=session.TRANSITION_MS
        )
        self.form, self.owner = "settings", tab

    @keyword("the tenant administrator opens the ${tab:look and feel|integrations|languages} settings")
    def open_settings(self, tab):
        self._open_settings(tab)
        if tab != "languages":
            self._save_offered("", "settings")
        else:
            self.page.locator(LANGUAGE_SWITCH).first.wait_for(timeout=session.TRANSITION_MS)

    def _language_switch(self, code):
        return self.page.locator(LANGUAGE_SWITCH).nth(ADMIN_LANGUAGES.index(code))

    @keyword('the tenant administrator turns the language "${code}" ${state}')
    def turn_language(self, code, state):
        if state not in ("on", "off"):
            raise ValueError(f"A language is turned on or off, not {state!r}")
        box = self._language_switch(code)
        with self._saved():
            toggle(box, box, state == "on", f"the language {code}", self.page.wait_for_timeout)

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
        scope = f"{AREA_DRAWER} form" if self.form == "area" else "form"
        boxes = self.page.locator(select_box(source, scope))
        boxes.first.wait_for(state="attached", timeout=session.TRANSITION_MS)
        if boxes.count() != 1:
            raise AssertionError(f"The select for {source} matched {boxes.count()} comboboxes, not one")
        self._reveal(select_box(source, scope)).click()
        self.page.locator(select_option(source, value)).click()
        self.page.locator(f'[id="menu-{source}"]').wait_for(state="hidden")
        self.edited = (source, "field")

    @keyword('the administrator turns "${source}" ${state}')
    def turn(self, source, state):
        if state not in ("on", "off"):
            raise ValueError(f"A switch is turned on or off, not {state!r}")
        switch = self._reveal(bound_input(source))
        label = self.page.locator(switch_label(source))
        if label.count() != 1:
            raise AssertionError(f"The switch for {source} matched {label.count()} labels, not one")
        toggle(label, switch, state == "on", source, self.page.wait_for_timeout)
        self.edited = (source, "switch")

    @keyword('the administrator writes "${text}" in "${source}"')
    def write(self, text, source):
        self._reveal(bound_input(source)).fill(text)
        self.edited = (source, "field")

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
        traffic = GraphqlTraffic(self.page)
        try:
            with self._saved():
                self.page.locator(f"{scope}{SAVE}").first.click()
        except BaseException:
            traffic.close()
            raise
        traffic.settle(session.TRANSITION_MS)
        logger.info("The save was answered and the portal's follow-up requests have all answered.")

    @keyword("the administrator leaves the form and opens it again")
    def reopen(self):
        """Leave for the event list, see the edited form gone, and come back through the same navigation.

        The record is read again from the server while the form opens: a GraphQL query
        naming its table and id must answer, so the form shown is not the one left behind.
        """
        content = self.page.locator(LANGUAGE_SWITCH).first if self.owner == "languages" else self._form()
        link = self.page.locator(SIDEBAR).locator(EVENTS_MENU).first
        leave_for_event_list(self.page, link, content)
        logger.info("The portal reached the Election Events list and the edited form was gone.")
        table, record = self._record_of_form()
        with self.page.expect_response(
            lambda response: reads_record(
                response.request.method, response.url, response.request.post_data, table, record
            ),
            timeout=session.TRANSITION_MS,
        ):
            if self.form == "settings":
                self.open_settings(self.owner)
            elif self.form == "area":
                self._open_area()
            else:
                self._open(self.form, self.owner)
        logger.info(f"The {self.form} form was opened again after the portal read {table} again.")

    def _record_of_form(self):
        if self.form == "settings":
            return "sequent_backend_tenant", self.election.client.TENANT_ID
        if self.form == "area":
            return "sequent_backend_area", self.election.stored_item("area", "id")["id"]
        kind = self.form
        resource = dict(TREE)[kind]
        return resource, self._record_id(kind, self.owner)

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

    def _form(self):
        """The release form the case edits: the one holding a toolbar (in the area drawer)."""
        scope = f"{AREA_DRAWER} " if self.form == "area" else ""
        forms = self.page.locator(f"{scope}form").filter(has=self.page.locator(TOOLBAR))
        if forms.count() != 1:
            raise AssertionError(f"The edited form matched {forms.count()} forms with a toolbar, not one")
        return forms

    @keyword("a screenshot of the edited field named ${name} is saved")
    def screenshot(self, name):
        """Only the changed control with its label, clear of the app bar, the account menu masked."""
        reason = seen.capture_refusal(
            self.page.url,
            os.environ.get("KEYCLOAK_URL", ""),
            self.page.locator('input[type="password"]').count(),
        )
        if reason:
            raise AssertionError(f"No screenshot: {reason}")
        if self.edited is None:
            raise AssertionError("No screenshot: no control was changed in this case")
        source, kind = self.edited
        scope = f"{AREA_DRAWER} form" if self.form == "area" else "form"
        target = session.the_one(self.page.locator(edited_control(source, kind, scope)), f"The {source} control")
        framing.clear_of(self.page, target, APP_BAR, "app bar")
        capture(self.page, name, element=target, mask=(ACCOUNT,))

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
        session.publish_screenshots(BuiltIn().get_variable_value("${TEST STATUS}") == "PASS")
        session.close_page(self.page)
        self.page = None
