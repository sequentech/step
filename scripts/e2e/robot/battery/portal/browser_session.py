# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""A real browser for Robot keyword libraries, shared by the portal and admin lanes.

One browser process per Robot run (reached through PORTAL_BROWSER_WS_ENDPOINT,
or launched locally); one fresh context, with no cookies or storage, per case.
Credentials are passed to `keycloak_login` as Python values, never as Robot
arguments, and nothing here logs a URL query, a field value or a header.
"""

import atexit
import json
import os
import re
import shutil
import tempfile
import time
from pathlib import Path

from robot.api import logger
from robot.libraries.BuiltIn import BuiltIn

from scripts.e2e.robot.battery.portal import observations as seen

TRANSITION_MS = 90_000
ACTION_MS = 30_000

_shared = {}
_staged = []


def _stop():
    browser, playwright = _shared.pop("browser", None), _shared.pop("playwright", None)
    if browser is not None:
        browser.close()
    if playwright is not None:
        playwright.stop()


def browser():
    """The run's browser, started on first use."""
    if "browser" not in _shared:
        from playwright.sync_api import sync_playwright

        options = seen.launch_options()
        playwright = sync_playwright().start()
        try:
            endpoint = os.environ.get("PORTAL_BROWSER_WS_ENDPOINT")
            if endpoint:
                started = playwright.chromium.connect(
                    endpoint, headers={"x-playwright-launch-options": json.dumps(options)}
                )
            else:
                started = playwright.chromium.launch(
                    executable_path=os.environ.get("CHROMIUM_EXECUTABLE_PATH") or None, **options
                )
        except Exception:
            # A failed connection leaves the sync API's event loop running.
            # Release it so the next story can start a browser of its own.
            playwright.stop()
            raise
        _shared.update(playwright=playwright, browser=started)
        atexit.register(_stop)
    return _shared["browser"]


def new_page():
    """A fresh context and page; close it with `close_page`."""
    context = browser().new_context(
        viewport={"width": 1280, "height": 900}, locale="en-US", accept_downloads=True
    )
    page = context.new_page()
    page.set_default_timeout(ACTION_MS)
    return page


def close_page(page):
    if page is not None:
        try:
            page.context.close()
        except Exception as error:  # noqa: BLE001 - teardown keeps going
            logger.warn(f"Closing the browser context failed: {type(error).__name__}")


def path_of(page):
    """The page path without query or fragment, which may carry OAuth codes."""
    try:
        return page.evaluate("window.location.pathname")
    except Exception as error:  # noqa: BLE001 - diagnostics only
        return f"unknown ({type(error).__name__})"


def first_visible(page, choices, timeout_ms=TRANSITION_MS):
    """Wait until one of {name: selector} is visible and return its name."""
    deadline = time.monotonic() + timeout_ms / 1000
    while time.monotonic() < deadline:
        for name, selector in choices.items():
            if page.locator(selector).first.is_visible():
                return name
        page.wait_for_timeout(250)
    raise AssertionError(
        f"None of {', '.join(choices)} appeared within {timeout_ms // 1000}s "
        f"(page path {path_of(page)})"
    )


def keycloak_login(page, fields, password):
    """Fill a Keycloak login page: named text fields, then the password and submit.

    `fields` maps input names (for example `username`) to values. The password goes
    into the plain field or the structured PIN field, whichever the realm renders.
    """
    page.locator("#kc-login").wait_for(timeout=TRANSITION_MS)
    pin = page.locator("#structured-password")
    if pin.count() and pin.is_visible() and not password.isdigit():
        raise AssertionError("The realm asks for a structured PIN and this password is not one")
    for name, value in fields.items():
        box = page.locator(f'input[name="{name}"]')
        if box.count() != 1:
            raise AssertionError(f"The login form has {box.count()} fields named {name!r}")
        box.fill(value)
    if pin.count() and pin.is_visible():
        pin.click()
        pin.press_sequentially(password)
    else:
        page.locator('input[name="password"]').fill(password)
    page.locator("#kc-login").click()


LOGIN_ERRORS = (
    "#input-error",
    "#structured-credential-error",
    ".kc-feedback-text",
    ".pf-c-alert__title",
    ".pf-v5-c-alert__title",
    ".alert-error",
)


def login_error(page):
    """The visible error text of a Keycloak page (never field values), or "none"."""
    texts = []
    for selector in LOGIN_ERRORS:
        found = page.locator(selector)
        for index in range(found.count()):
            if found.nth(index).is_visible():
                text = " ".join(found.nth(index).inner_text().split())
                if text and text not in texts:
                    texts.append(text)
    return "; ".join(texts)[:300] or "none"


NAME_OF = """element => {
    const labelled = element.getAttribute("aria-labelledby");
    const label = labelled && document.getElementById(labelled.split(" ")[0]);
    const name = element.getAttribute("aria-label") || (label ? label.textContent : "");
    return `${element.getAttribute("role") || element.tagName.toLowerCase()} "${name.trim()}"`;
}"""


def the_one(locator, what):
    """The locator when it matches exactly one element; otherwise fail naming the matches
    by role and accessible name (titles and labels, never field values)."""
    count = locator.count()
    if count == 1:
        return locator
    names = [locator.nth(index).evaluate(NAME_OF) for index in range(count)]
    raise AssertionError(f"{what} matched {count} elements" + (f": {', '.join(names)}" if names else ""))


SHOWN = """(selector) => {
    const words = (text) => (text || "").replace(/\\s+/g, " ").trim();
    const classes = (element) => element
        ? `${element.tagName.toLowerCase()}.${[...element.classList].filter((c) => !c.startsWith("css-")).join(".")}`
        : "nothing";
    const targets = [...document.querySelectorAll(selector)];
    const control = targets.map((element) => {
        const box = element.getBoundingClientRect();
        const top = box.width && box.height
            ? document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)
            : null;
        return {
            disabled: element.disabled === true || element.getAttribute("aria-disabled") === "true",
            box: [Math.round(box.left), Math.round(box.top), Math.round(box.width), Math.round(box.height)],
            on_top: top && (top === element || element.contains(top)) ? "itself" : classes(top),
        };
    });
    const dialogs = [...document.querySelectorAll("[role=dialog]")]
        .filter((dialog) => dialog.getBoundingClientRect().height > 0)
        .map((dialog) => `${classes(dialog.closest(".MuiDialog-root") || dialog)}: ${words(dialog.innerText)}`);
    return {
        path: window.location.pathname,
        viewport: [window.innerWidth, window.innerHeight],
        matches: control,
        dialogs,
    };
}"""


UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.IGNORECASE)
DIALOG_CHARS = 160


def masked(text):
    """Credentials redacted, then identifiers (tenant, event, election ids in paths) masked."""
    from scripts.e2e.journeys.diagnostics import redact

    return UUID.sub("<id>", redact(text))


def describe(state):
    """The page state read by SHOWN as one line: masked first, then each dialog cut short."""
    state = dict(state)
    state["path"] = masked(state.get("path", ""))
    state["dialogs"] = [masked(dialog)[:DIALOG_CHARS] for dialog in state.get("dialogs", [])]
    return masked(json.dumps(state, ensure_ascii=False))


def shown(page, selector):
    """What the page shows around a control, for a failure message: the path, the control's
    disabled state, position and what is on top of it, and open dialogs (redacted)."""
    try:
        return describe(page.evaluate(SHOWN, selector))
    except Exception as error:  # noqa: BLE001 - diagnostics only
        return f"(the page could not be read: {type(error).__name__})"


# The GraphQL operations the OVCS ballot list sends (voting-portal routes/ElectionSelectionScreen.tsx):
# GetVoterStatus through useVoterContext (queries/GetVoterStatus.ts:12), GetCastVotes (:421,
# queries/GetCastVotes.ts:7), GetSupportMaterials (:364, queries/GetSupportMaterials.ts:7) and
# GetSupportMaterialsAcknowledgment (:372, queries/GetSupportMaterialsAcknowledgment.ts:7). The
# data-fetch warning comes from an error of the first two (:577-582).
CHOOSER_OPERATIONS = ("GetVoterStatus", "GetCastVotes", "GetSupportMaterials", "GetSupportMaterialsAcknowledgment")
# Hasura's `extensions.code` values, by category; any other code is "other".
ERROR_CATEGORIES = {
    "access-denied": "access-denied",
    "permission-error": "access-denied",
    "validation-failed": "validation-failed",
    "parse-failed": "validation-failed",
    "invalid-jwt": "jwt",
    "jwt-invalid-claims": "jwt",
    "jwt-missing-role-claims": "jwt",
    "invalid-headers": "jwt",
    "unexpected": "unexpected",
    "internal-error": "unexpected",
    "unexpected-payload": "action-failure",
    "postgres-error": "database",
    "data-exception": "database",
    "constraint-violation": "database",
}
MAX_REQUESTS = 20
# The ballot list also downloads the publication files (and other JSON); only their status class is kept.
PUBLICATION_FILE = "JSON file"
MAX_BODY_BYTES = 256 * 1024


def operation_label(operation, allowed=CHOOSER_OPERATIONS):
    return operation if operation in allowed else "other"


def status_class(status):
    return "no response" if not status else f"{status // 100}xx"


def error_reading(body, limit=MAX_BODY_BYTES):
    """From a GraphQL answer's bytes, only whether it carried errors and their categories:
    ("unknown", ()) when it cannot be read within the limit. Nothing else is kept."""
    if body is None or len(body) > limit:
        return "unknown", ()
    try:
        document = json.loads(body)
    except ValueError:
        return "unknown", ()
    errors = document.get("errors") if isinstance(document, dict) else None
    if not errors:
        return "false", ()
    categories = []
    for error in errors if isinstance(errors, list) else [errors]:
        code = ((error.get("extensions") or {}) if isinstance(error, dict) else {}).get("code")
        category = ERROR_CATEGORIES.get(code, "other") if isinstance(code, str) else "other"
        if category not in categories:
            categories.append(category)
    return "true", tuple(categories)


class RequestLog:
    """The ballot list's requests while the voter enters, at most MAX_REQUESTS: each GraphQL
    request by allowlisted operation name (any other is "other"), its HTTP status class, whether the
    answer carried GraphQL errors and their categories. Answers are read in this process only
    when the summary is written, then dropped; variables, messages, data, addresses and tokens
    are never kept. An answer whose Content-Length exceeds MAX_BODY_BYTES is not read; without
    that header the whole answer is loaded and only one within the limit is parsed. JSON file
    downloads are kept as their status class only. A failure inside the log never decides a case."""

    def __init__(self, page):
        self.page = page
        self.entries = []
        page.on("response", self._response)
        page.on("requestfailed", self._failed)

    def stop(self):
        for event, handler in (("response", self._response), ("requestfailed", self._failed)):
            try:
                self.page.remove_listener(event, handler)
            except Exception:  # noqa: BLE001 - diagnostics only
                pass

    @staticmethod
    def _operation(request):
        try:
            path = request.url.split("?", 1)[0]
            if request.resource_type not in ("fetch", "xhr"):
                return None
            if path.endswith(".json"):
                return PUBLICATION_FILE
            if not path.endswith("/graphql"):
                return None
            operation = (request.post_data_json or {}).get("operationName")
            return operation_label(operation if isinstance(operation, str) else None)
        except Exception:  # noqa: BLE001 - a request that cannot be read is not recorded
            return None

    def _record(self, request, status, response):
        if len(self.entries) >= MAX_REQUESTS:
            return
        operation = self._operation(request)
        if operation:
            self.entries.append((operation, status, response))

    def _response(self, response):
        try:
            self._record(response.request, status_class(response.status), response)
        except Exception:  # noqa: BLE001 - diagnostics only
            pass

    def _failed(self, request):
        try:
            self._record(request, "no response", None)
        except Exception:  # noqa: BLE001 - diagnostics only
            pass

    @staticmethod
    def _read(operation, response):
        if operation == PUBLICATION_FILE:
            return "n/a", ()
        if response is None:
            return "unknown", ()
        try:
            length = (response.headers or {}).get("content-length")
            if length is not None and int(length) > MAX_BODY_BYTES:
                return "unknown", ()
            return error_reading(response.body())
        except Exception:  # noqa: BLE001 - an unreadable answer is reported as unknown
            return "unknown", ()

    def readings(self):
        """[(operation, status class, carried errors, categories)], answers read now and dropped."""
        return [(operation, status, *self._read(operation, response)) for operation, status, response in self.entries]

    def summary(self):
        try:
            parts = [
                f"{operation} {status} errors={errors}" + (f" ({', '.join(categories)})" if categories else "")
                for operation, status, errors, categories in self.readings()
            ]
            return ", ".join(parts) or "no ballot list requests recorded"
        except Exception as error:  # noqa: BLE001 - diagnostics only
            return f"the requests could not be summarised ({type(error).__name__})"


def click(page, selector, what, timeout_ms=ACTION_MS):
    """Click the one element matching `selector` once Playwright finds it actionable; when it
    never does, fail with what the page shows instead of the bare timeout."""
    from playwright.sync_api import TimeoutError as PlaywrightTimeout

    try:
        page.locator(selector).click(timeout=timeout_ms)
    except PlaywrightTimeout:
        raise AssertionError(
            f"{what} could not be clicked within {timeout_ms // 1000}s; the page shows {shown(page, selector)}"
        ) from None


def screenshot(page, name, *, mask=(), element=None, keep_on_failure=False):
    """Capture the visible page as <name>.png, kept only if the case passes.

    Refused (an assertion error) on login pages and authentication addresses.
    Each selector in `mask` must match exactly one element, which is painted over.
    With `element` (a locator matching one element) only that element is captured.
    With `keep_on_failure` the screenshot is a diagnostic, kept only when the case fails.
    """
    if isinstance(mask, (str, bytes)):
        raise TypeError("mask must be a sequence of selectors, not a single string")
    reason = seen.capture_refusal(
        page.url,
        os.environ.get("KEYCLOAK_URL", ""),
        page.locator('input[type="password"]').count(),
    )
    if reason:
        raise AssertionError(f"Screenshot {name} refused: {reason}")
    covers = []
    for selector in mask:
        cover = page.locator(selector)
        if cover.count() != 1:
            raise AssertionError(f"Screenshot {name} refused: cannot mask {selector}")
        covers.append(cover)
    staged = Path(tempfile.mkdtemp(prefix="screenshot-")) / "page.png"
    if element is not None:
        the_one(element, f"Screenshot {name}").screenshot(path=str(staged), mask=covers, mask_color="#9e9e9e")
    else:
        page.screenshot(path=str(staged), mask=covers, mask_color="#9e9e9e")
    _staged.append((staged, name, keep_on_failure))


def publish_screenshots(passed):
    """Move the case's screenshots to <Robot output>/<name>.png: evidence when the case
    passed, diagnostics when it failed."""
    output = Path(BuiltIn().get_variable_value("${OUTPUT DIR}"))
    for staged, name, diagnostic in _staged:
        if passed != diagnostic:
            target = output / f"{name}.png"
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.move(str(staged), target)
            link = f"{name}.png"
            logger.info(f'{name}<br><a href="{link}"><img src="{link}" width="640"></a>', html=True)
        shutil.rmtree(staged.parent, ignore_errors=True)
    _staged.clear()


def texts_by_role(page, role, name=None):
    """Visible inner texts of the elements with an ARIA role (optionally an accessible name)."""
    found = page.get_by_role(role, name=name) if name else page.get_by_role(role)
    return [text.strip() for text in found.all_inner_texts()]


def shows_text(page, text, exact=True):
    """Whether some visible element carries the text."""
    found = page.get_by_text(text, exact=exact)
    return any(found.nth(i).is_visible() for i in range(found.count()))
