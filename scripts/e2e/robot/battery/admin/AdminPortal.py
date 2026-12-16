# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""The battery's administrator in a real browser on the admin portal of the product under test
(OVCS or release-10.1, see common/product.py).

Each case signs in at the portal's root with a fresh browser context, then reaches
the data form of a record of its own election event (see BatteryElection) the way
an administrator does: the sidebar's event search and tree, the record's tabs, or
the Settings menu entry. It changes one setting through the form's own control,
saves, leaves the form and opens it again through the same navigation, and reads
the control. After sign-in the page is never loaded by address, so the browser
does not go back through the sign-in redirect. Inputs are found by the
react-admin `source` they are bound to; README.md lists every selector with the
OVCS file and line it comes from (the same sources exist on release-10.1 unless a
case is tagged product:ovcs). Credentials and one-time codes are passed
as Python values and never logged or captured.
"""

import contextlib
import copy
import datetime
import json
import os
import re
import time
import urllib.parse
import uuid
import zoneinfo

from robot.api import logger
from robot.api.deco import keyword, library
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.journeys import diagnostics
from scripts.e2e.robot.battery.admin import framing
from scripts.e2e.robot.battery.common.product import is_ovcs
from scripts.e2e.robot.battery.common.settings import english_name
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
    "candidate": "candidate-write",
    "area": "area-write",
    "settings": "tenant-write",
}
# release-10.1 draws the candidate form's Save button for contest-write
# (release-10.1 Candidate/CandidateDataForm.tsx:95, :378).
RELEASE_SAVE_PERMISSION = {**SAVE_PERMISSION, "candidate": "contest-write"}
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
# The page that holds a record's tabs (ElectionEventTabs.tsx:707, ElectionTabs.tsx:327). Both pages
# have a Data tab, and the event page can still be drawn while the election page replaces it, so
# the tab and the form are looked up on the page of the record being opened.
RECORD_PAGES = {"event": ".events-box", "election": ".election-box"}
# The mutation that writes each form's record. The event form sends others first (custom URLs,
# voter authentication, realm attributes, results website), so the save is this one.
WRITES = {
    "event": r"\bupdate_sequent_backend_election_event(_by_pk)?\b",
    "election": r"\bupdate_sequent_backend_election(_by_pk)?\b",
    "contest": r"\bupdate_sequent_backend_contest(_by_pk)?\b",
    "candidate": r"\bupdate_sequent_backend_candidate(_by_pk)?\b",
    "area": r"\bupsert_area\b",
    "settings": r"\bupdate_sequent_backend_tenant(_by_pk)?\b",
}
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


def save_permission(form):
    """The permission the product's form needs to draw its Save button."""
    return (SAVE_PERMISSION if is_ovcs() else RELEASE_SAVE_PERMISSION)[form]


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


def bound_radio(source, value):
    """A radio of a group named by its react-admin source (RadioButtonGroupInput, useInput)."""
    return f'input[type="radio"][name="{source}"][value="{value}"]'


def labelled_radio(label_id, value):
    """A radio of an unnamed MUI RadioGroup, found by the element that labels the group."""
    return f'[role="radiogroup"][aria-labelledby="{label_id}"] input[type="radio"][value="{value}"]'


def listbox_option(value):
    """An option of the open menu of a plain MUI Select (no react-admin source to name it)."""
    return f'[role="listbox"] li[role="option"][data-value="{value}"]'


def zone_city(zone):
    """The city part of an IANA zone, as the time zone picker writes it."""
    return zone.rsplit("/", 1)[-1].replace("_", " ")


def control_kind(checkboxes, radios):
    """How a react-admin source is edited: BooleanInput (a checkbox), RadioButtonGroupInput or
    useInput radios (named by the source), otherwise a SelectInput."""
    if checkboxes:
        return "switch"
    if radios:
        return "radio"
    return "select"


def switch_state(value):
    if value not in ("true", "false"):
        raise ValueError(f"A switch setting is true or false, not {value!r}")
    return "on" if value == "true" else "off"


def same_json(shown, expected):
    """Whether the text a field shows is the expected JSON value, whatever its layout."""
    try:
        return json.loads(shown) == json.loads(expected)
    except ValueError:
        return False


def permission_refusal(result):
    """Hasura must reject the new row's permission check, with no other errors or data."""
    errors = result.get("errors") or []
    return (
        result.get("data") is None
        and len(errors) == 1
        and errors[0].get("extensions", {}).get("code") == "permission-error"
        and "check constraint of an insert/update permission" in errors[0].get("message", "")
    )


def writes_record(method, url, body, form):
    """A GraphQL mutation that writes the record of `form` (see WRITES)."""
    body = body or ""
    return (
        method == "POST"
        and "/v1/graphql" in url
        and re.search(r"\bmutation\b", body) is not None
        and re.search(WRITES[form], body) is not None
    )


def _zone(zone):
    try:
        return zoneinfo.ZoneInfo(zone)
    except (zoneinfo.ZoneInfoNotFoundError, ValueError) as error:
        raise ValueError(f"Unknown time zone {zone!r}") from error


def pin_time_zone(page, zone):
    """Make the page's clock read `zone`, whatever the machine's zone. Chromium's own emulation;
    the override lasts while the returned session is kept."""
    _zone(zone)
    cdp = page.context.new_cdp_session(page)
    cdp.send("Emulation.setTimezoneOverride", {"timezoneId": zone})
    return cdp


def local_minutes(instant, zone):
    """What a datetime-local input shows for a stored instant in `zone`."""
    moment = datetime.datetime.fromisoformat(instant.replace("Z", "+00:00"))
    return moment.astimezone(_zone(zone)).strftime("%Y-%m-%dT%H:%M")


def stored_instant(local, zone):
    """The instant `new Date(local).toISOString()` gives for a datetime-local value in `zone`."""
    moment = datetime.datetime.fromisoformat(local).replace(tzinfo=_zone(zone))
    return moment.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")


def autocomplete_input(source, scope="form"):
    """React-admin names the input after its source. MUI generates a fresh id."""
    return f'{scope} input[role="combobox"][name="{source}"]'


def autocomplete_chips(source, scope="form"):
    return f'{scope} .MuiAutocomplete-root:has(input[role="combobox"][name="{source}"]) .MuiChip-label'


def area_edit(name):
    """The edit icon of the Areas list row whose name column reads `name` (Area/ListArea.tsx:236, :311)."""
    return f'tr:has(.area-name:text-is("{name}")) {AREA_EDIT}'


def add_area(document, name):
    """Add an area to an import document: a copy of its first area, with a new id, no parent,
    no annotations and no contests."""
    if any(area.get("name") == name for area in document["areas"]):
        raise ValueError(f"The fixture already has an area named {name!r}")
    area = copy.deepcopy(document["areas"][0])
    area.update(id=str(uuid.uuid4()), name=name, parent_id=None, annotations={})
    document["areas"].append(area)
    return area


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

    def settle(self, timeout_ms, after="the save"):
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
                        f"The admin portal did not settle after {after}: open GraphQL requests {names}, "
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


def leave_for_event_list(page, link, node):
    """Follow `link` to the Election Events list and see the edited content itself go.

    The release list sends the administrator straight on to the newest event
    (ElectionEventList.tsx:67-73), which can be the event just edited, so a
    toolbar may be drawn again at once. The destination is known by the
    navigation to the list route, and the departure by the edited DOM node
    being disconnected: a form drawn afresh is another node.
    """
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
    await_event_list_redirect(page)


EVENT_RESOURCE = EVENTS_MENU.split('"')[1]


def is_event_page(url):
    """An election event's own page: the list route followed by a record id."""
    path = urllib.parse.urlsplit(url).path
    prefix = EVENT_RESOURCE + "/"
    return path.startswith(prefix) and bool(path[len(prefix):].strip("/"))


def await_event_list_redirect(page):
    """On the root or the Election Events list, wait until the list has sent the administrator on,
    and on an event's page, until the page has drawn the event.

    The root redirects to the list (App.tsx:150-155), and the list navigates to its first event as
    soon as its rows load (ElectionEventList.tsx:84-95). A battery event always exists, so the list
    always moves on; a click made before it does would be overridden by that navigation.

    The event's page shows a spinner until its record loads, and once it draws the event it
    navigates to its own path (ElectionEventTabs.tsx, "Clean URL on mount"). A sidebar link clicked
    in between is undone: the address moves to the link's page and, some 15 ms later, back to the
    event. So the administrator waits, as a person would, for the event to be on the page.
    """
    url = page.url
    if urllib.parse.urlsplit(url).path == "/" or is_event_list(url):
        page.wait_for_url(is_event_page, timeout=session.TRANSITION_MS)
    if is_event_page(page.url):
        page.locator(RECORD_PAGES["event"]).wait_for(timeout=session.TRANSITION_MS)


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
        self._area_node = None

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
        await_event_list_redirect(self.page)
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
        """Open the form and let its reads answer: a form whose record changes while they
        answer is reset to it, dropping what was already written (the release 10.1 candidate
        form reads its election by the tenant id until its contest answers,
        Candidate/CandidateDataForm.tsx:110-113)."""
        traffic = GraphqlTraffic(self.page)
        try:
            self._follow_tree(form, owner)
            tab, record_page = DATA_TABS.get(form), RECORD_PAGES.get(form)
            if tab:
                page = self.page.locator(record_page).first
                page.wait_for(timeout=session.TRANSITION_MS)
                page.get_by_role("tab", name=tab, exact=True).click(timeout=session.TRANSITION_MS)
            self._save_offered(f"{record_page} " if record_page else "", form)
        except BaseException:
            traffic.close()
            raise
        traffic.settle(session.TRANSITION_MS, after=f"opening the {form} form")
        self.form, self.owner = form, owner

    def _open_area(self, name=None):
        self._follow_tree("event", "event")
        self.page.get_by_role("tab", name="Areas", exact=True).click(timeout=session.TRANSITION_MS)
        edit = self.page.locator(area_edit(name) if name else AREA_EDIT).first
        edit.click(timeout=session.TRANSITION_MS)
        self._save_offered(f"{AREA_DRAWER} ", "area")
        self.form, self.owner = "area", f"area {name}" if name else "area"
        # FormContent.tsx closes the drawer after saving. By the time the
        # request settles, the edited form may already have left the DOM.
        self._area_node = self._form().element_handle(timeout=session.TRANSITION_MS)

    def _save_offered(self, scope, form):
        """The form's toolbar is drawn; its Save button only for an administrator allowed to save."""
        self.page.locator(f"{scope}{FORM_TOOLBAR}").first.wait_for(timeout=session.TRANSITION_MS)
        if not self.page.locator(f"{scope}{SAVE}").count():
            raise AssertionError(
                f"The {form} form offers no Save button to this administrator; the release shows it "
                f"only with the {save_permission(form)} permission"
            )

    @keyword('the tenant settings should offer a tab named "${caption}"')
    def translated_settings_tab(self, caption):
        self._go(SETTINGS_MENU)
        self.page.get_by_role("tab", name=caption, exact=True).wait_for(timeout=session.TRANSITION_MS)

    @keyword('the administrator starts an automatic key ceremony named "${name}"')
    def start_named_ceremony(self, name):
        _, output = self.election.step(
            "start-key-ceremony", "--election-event-id", self.election.event, "--threshold", "2",
            "--name", name, "--automatic",
        )
        identifier = self.election.client.StepCli.last_id(output)
        self.election.completed("sequent_backend_keys_ceremony", identifier, "Automatic key ceremony", 600)
        self.ceremony_id = identifier

    @keyword("the ceremony should be available without a permission label")
    def derived_ceremony_labels(self):
        (ceremony,) = self.election.admin.query(
            """query ($id: uuid!) {
              rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { permission_label }
            }""",
            {"id": self.ceremony_id},
        )["rows"]
        if ceremony["permission_label"] != []:
            raise AssertionError(f"Expected no permission labels, got {ceremony['permission_label']!r}")

    @keyword('the Keys tab should list the ceremony named "${name}"')
    def ceremony_row(self, name):
        self._follow_tree("event", "event")
        self.page.get_by_role("tab", name="Keys", exact=True).click(timeout=session.TRANSITION_MS)
        self.page.get_by_role("cell", name=name, exact=True).wait_for(timeout=session.TRANSITION_MS)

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
        with self._saved("settings"):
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

    @keyword('the administrator opens the form of area "${name}" from the event\'s areas')
    def open_named_area(self, name):
        self._open_area(name)

    @keyword('the fixture adds the area "${name}"')
    def fixture_area(self, name):
        """A second area of the imported event, with no parent and no contests."""
        add_area(self.election.document, name)

    @keyword("the admin browser keeps time in ${zone}")
    def keep_time_in(self, zone):
        """Pin the page's time zone so datetime fields read the same on every machine."""
        self._zone_session = pin_time_zone(self.page, zone)
        self.zone = zone
        logger.info(f"The admin browser keeps time in {zone}.")

    @keyword('the form should show the local time of ${instant} for "${source}"')
    def check_local_time(self, instant, source):
        self.check_value(local_minutes(instant, self.zone), source)

    @keyword('the stored ${owner} setting "${path}" should be the instant of ${local} in the pinned zone')
    def check_pinned_instant(self, owner, path, local):
        self.election.check_stored(owner, path, json.dumps(stored_instant(local, self.zone)))

    def _autocomplete_scope(self):
        return f"{AREA_DRAWER} form" if self.form == "area" else "form"

    @keyword('the administrator picks "${text}" in the autocomplete "${source}"')
    def pick_autocomplete(self, text, source):
        field = self._reveal(autocomplete_input(source, self._autocomplete_scope()))
        field.click()
        field.fill(text)
        option = self.page.get_by_role("option", name=text, exact=True)
        option.wait_for(timeout=session.TRANSITION_MS)
        option.click()
        self.edited = (source, "field")

    @keyword('the autocomplete "${source}" should show "${text}"')
    def check_autocomplete(self, source, text):
        shown = self._reveal(autocomplete_input(source, self._autocomplete_scope())).input_value()
        if shown != text:
            raise AssertionError(f"The {self.form} form shows {shown!r} in {source}, not {text!r}")
        logger.info(f"The {self.form} form shows {text!r} in {source}.")

    @keyword('the autocomplete "${source}" should list ${names}')
    def check_autocomplete_chips(self, source, names):
        self._reveal(autocomplete_input(source, self._autocomplete_scope()))
        chips = self.page.locator(autocomplete_chips(source, self._autocomplete_scope())).all_inner_texts()
        expected = [name.strip() for name in names.split(",")]
        if sorted(chips) != sorted(expected):
            raise AssertionError(f"The {self.form} form lists {chips} in {source}, not {expected}")
        logger.info(f"The {self.form} form lists {', '.join(expected)} in {source}.")

    @keyword("the stored area ${name} should have the parent ${parent}")
    def check_area_parent(self, name, parent):
        rows = self.election.stored_rows("area", "id name parent_id")
        ids = {row["name"]: row["id"] for row in rows}
        (child,) = [row for row in rows if row["name"] == name]
        if child["parent_id"] != ids[parent]:
            raise AssertionError(f"The stored area {name} has the parent id {child['parent_id']}, not {parent}'s")
        logger.info(f"The stored area {name} has the parent {parent}.")

    @keyword("the stored area ${name} should be linked to the contests ${names}")
    def check_area_contests(self, name, names):
        (area,) = [row for row in self.election.stored_rows("area", "id name") if row["name"] == name]
        links = self.election.admin.query(
            """query ($area: uuid!) {
                rows: sequent_backend_area_contest(where: {area_id: {_eq: $area}}) { contest_id }
            }""",
            {"area": area["id"]},
        )["rows"]
        contests = {row["id"]: row for row in self.election.stored_rows("contest", "id presentation")}
        linked = sorted(english_name(contests[row["contest_id"]]) for row in links)
        expected = sorted(item.strip() for item in names.split(","))
        if linked != expected:
            raise AssertionError(f"The stored area {name} is linked to {linked}, not {expected}")
        logger.info(f"The stored area {name} is linked to {', '.join(expected)}.")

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

    def _kind(self, source):
        checkboxes = self.page.locator(f'input[type="checkbox"][name="{source}"]').count()
        radios = self.page.locator(f'input[type="radio"][name="{source}"]').count()
        return control_kind(checkboxes, radios)

    def _attached(self, source):
        self.page.locator(f'input[name="{source}"], textarea[name="{source}"]').first.wait_for(
            state="attached", timeout=session.TRANSITION_MS
        )

    @keyword("the administrator sets in the form")
    def set_in_form(self, **settings):
        """Each `source=value` in order, through the control bound to the source: a select's
        option, a switch turned to true or false, or a radio of the group."""
        for source, value in settings.items():
            self._attached(source)
            kind = self._kind(source)
            if kind == "switch":
                self.turn(source, switch_state(value))
            elif kind == "radio":
                self.pick(value, source)
            else:
                self.choose(value, source)
        self.edited = None

    @keyword("the event form should omit the paper voting switch")
    def check_event_channels(self):
        # EditElectionEventDataForm creates controls from the four entries in defaultChannels.
        self.page.locator('input[name="voting_channels[online]"]').first.wait_for(state="attached")
        if self.page.locator('input[name="voting_channels[paper]"]').count():
            raise AssertionError("The event form now offers a paper switch. Check its saving behaviour.")

    @keyword("the form should show the settings")
    def check_form_settings(self, **settings):
        wrong = []
        for source, value in settings.items():
            self._attached(source)
            kind = self._kind(source)
            if kind == "switch":
                shown = "true" if self._reveal(bound_input(source)).is_checked() else "false"
            elif kind == "radio":
                shown = value if self._radio(value, source=source).is_checked() else "another value"
            else:
                shown = self._reveal(bound_input(source)).input_value()
            if shown != value:
                wrong.append(f"{source} shows {shown!r}, not {value!r}")
        if wrong:
            raise AssertionError(f"The {self.form} form after reopening: " + "; ".join(wrong))
        logger.info(f"The {self.form} form shows {len(settings)} saved settings.")

    @keyword('the form should show the JSON ${value} for "${source}"')
    def check_json(self, value, source):
        shown = self._reveal(bound_input(source)).input_value()
        if not same_json(shown, value):
            raise AssertionError(f"The {self.form} form shows {quote(shown)!r} for {source}, not {value}")

    @keyword('the time zone list "${label}" should show ${zones}')
    def check_zone_list(self, label, zones):
        """The chips of a multiple time zone picker (EventTimeZoneSettings.tsx renderValue)."""
        root = self._zone_field(label).locator('xpath=ancestor::div[contains(@class, "MuiAutocomplete-root")][1]')
        chips = root.locator(".MuiChip-label").all_inner_texts()
        missing = [zone for zone in zones.split(",") if not any(zone_city(zone.strip()) in chip for chip in chips)]
        if missing:
            raise AssertionError(f"The time zone list {label!r} shows {chips}, without {missing}")

    @keyword('the tenant setting labelled "${label}" should show "${value}"')
    def check_tenant_setting_shown(self, label, value):
        box = self.page.get_by_role("combobox", name=label)
        native = box.locator('xpath=following-sibling::input[contains(@class, "MuiSelect-nativeInput")]')
        shown = native.input_value(timeout=session.TRANSITION_MS)
        if shown != value:
            raise AssertionError(f"The setting {label!r} shows {shown!r}, not {value!r}")

    @keyword('the administrator opens the "${title}" section')
    def open_section(self, title):
        """Expand a collapsed section by its header; some sections mount their controls only
        while expanded (EditElectionEventDataForm.tsx:1839-1841, the Privacy section)."""
        summary = self.page.get_by_role("button", name=title, exact=True)
        if summary.count() != 1:
            raise AssertionError(f"The section header {title!r} matched {summary.count()} buttons, not one")
        if summary.get_attribute("aria-expanded") != "true":
            summary.click(timeout=session.TRANSITION_MS)
        summary.locator("xpath=self::*[@aria-expanded='true']").wait_for(timeout=session.TRANSITION_MS)

    def _radio(self, value, source=None, group=None):
        selector = bound_radio(source, value) if source else labelled_radio(group, value)
        radios = self.page.locator(selector)
        radios.first.wait_for(state="attached", timeout=session.TRANSITION_MS)
        if radios.count() != 1:
            raise AssertionError(f"The radio {value!r} matched {radios.count()} inputs, not one")
        return self._reveal(selector)

    @keyword('the administrator picks "${value}" for "${source}"')
    def pick(self, value, source):
        radio = self._radio(value, source=source)
        if radio.is_disabled():
            raise AssertionError(f"The form does not let this administrator pick {value} for {source}")
        radio.click(timeout=session.TRANSITION_MS)
        if not radio.is_checked():
            raise AssertionError(f"{value} for {source} is not picked after the click")
        self.edited = None

    @keyword('the administrator picks "${value}" in the group labelled by "${group}"')
    def pick_in_group(self, value, group):
        radio = self._radio(value, group=group)
        if radio.is_disabled():
            raise AssertionError(f"The form does not let this administrator pick {value} in {group}")
        radio.click(timeout=session.TRANSITION_MS)
        if not radio.is_checked():
            raise AssertionError(f"{value} in {group} is not picked after the click")
        self.edited = None

    @keyword('the form should have "${value}" picked for "${source}"')
    def check_picked(self, value, source):
        if not self._radio(value, source=source).is_checked():
            raise AssertionError(f"The {self.form} form does not have {value} picked for {source}")

    @keyword('the form should have "${value}" picked in the group labelled by "${group}"')
    def check_picked_in_group(self, value, group):
        if not self._radio(value, group=group).is_checked():
            raise AssertionError(f"The {self.form} form does not have {value} picked in {group}")

    def _zone_field(self, label):
        # MUI gives the opened listbox and its search input the same label.
        field = self.page.get_by_role("combobox", name=label, exact=True)
        if field.count() != 1:
            raise AssertionError(f"The time zone field {label!r} matched {field.count()} inputs, not one")
        return field

    def _type_zone(self, zone, label):
        """The multiple picker has no auto-highlight. Select the matching city in either picker."""
        field = self._zone_field(label)
        field.scroll_into_view_if_needed(timeout=session.TRANSITION_MS)
        field.click(timeout=session.TRANSITION_MS)
        field.fill(zone_city(zone))
        self.page.get_by_role("option", name=zone_city(zone)).click(timeout=session.TRANSITION_MS)

    @keyword('the administrator picks the time zone ${zone} in "${label}"')
    def pick_zone(self, zone, label):
        self._type_zone(zone, label)
        self.edited = None

    @keyword('the tenant administrator picks the time zone ${zone} in "${label}"')
    def pick_tenant_zone(self, zone, label):
        """The Languages tab saves a picked logs time zone at once (SettingsLanguages.tsx:136-144)."""
        with self._saved("settings"):
            self._type_zone(zone, label)

    @keyword('the time zone field "${label}" should show ${zone}')
    def check_zone(self, label, zone):
        shown = self._zone_field(label).input_value()
        if zone_city(zone) not in shown:
            raise AssertionError(f"The time zone field {label!r} shows {shown!r}, not {zone}")

    @keyword('the tenant administrator chooses "${value}" for the setting labelled "${label}"')
    def choose_tenant_setting(self, value, label):
        """A plain MUI Select of the Languages tab, which saves on change (SettingsLanguages.tsx:72-110)."""
        # Its name is the label followed by the shown value (aria-labelledby names both).
        box = self.page.get_by_role("combobox", name=label)
        if box.count() != 1:
            raise AssertionError(f"The select {label!r} matched {box.count()} comboboxes, not one")
        box.click(timeout=session.TRANSITION_MS)
        with self._saved("settings"):
            self.page.locator(listbox_option(value)).click(timeout=session.TRANSITION_MS)

    @contextlib.contextmanager
    def _saved(self, form=None, *, expect_permission_refusal=False):
        form = form or self.form
        with self.page.expect_response(
            lambda response: writes_record(
                response.request.method, response.url, response.request.post_data, form
            ),
            timeout=session.TRANSITION_MS,
        ) as saved:
            yield
        response = saved.value
        if expect_permission_refusal:
            if response.status != 200 or not permission_refusal(response.json()):
                raise AssertionError("Expected Hasura to refuse the new election label on the permission check")
        elif response.status != 200 or "errors" in response.json():
            raise AssertionError(f"The admin portal's save returned HTTP {response.status} with errors")

    @keyword("saving the election with this label should be refused for lack of permission")
    def refuse_election_label(self):
        if self.form != "election":
            raise AssertionError("The election form must be open")
        with self._saved(expect_permission_refusal=True):
            self.page.locator(SAVE).first.click()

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
        if self.form == "area":
            node = self._area_node
        else:
            content = self.page.locator(LANGUAGE_SWITCH).first if self.owner == "languages" else self._form()
            node = content.element_handle(timeout=session.TRANSITION_MS)
        link = self.page.locator(SIDEBAR).locator(EVENTS_MENU).first
        leave_for_event_list(self.page, link, node)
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
                self._open_area(self.owner.partition(" ")[2] or None)
            else:
                self._open(self.form, self.owner)
        logger.info(f"The {self.form} form was opened again after the portal read {table} again.")

    def _record_of_form(self):
        if self.form == "settings":
            return "sequent_backend_tenant", self.election.client.TENANT_ID
        if self.form == "area":
            return "sequent_backend_area", self.election.stored_item(self.owner, "id")["id"]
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
