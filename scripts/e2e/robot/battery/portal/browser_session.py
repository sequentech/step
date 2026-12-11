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
        endpoint = os.environ.get("PORTAL_BROWSER_WS_ENDPOINT")
        if endpoint:
            started = playwright.chromium.connect(
                endpoint, headers={"x-playwright-launch-options": json.dumps(options)}
            )
        else:
            started = playwright.chromium.launch(
                executable_path=os.environ.get("CHROMIUM_EXECUTABLE_PATH") or None, **options
            )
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
