// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A real browser for keyword libraries, shared by the portal and admin
//! lanes. Ported from `scripts/e2e/robot/battery/portal/browser_session.py`
//! (with `observations.launch_options` and `capture_refusal`).
//!
//! One browser per run, on the Playwright run-server that
//! `PORTAL_BROWSER_WS_ENDPOINT` names; one fresh context, with no cookies or
//! storage, per case. Credentials reach [`keycloak_login`] as Rust values,
//! never as Robot arguments, and nothing here logs a URL query, a field value
//! or a header.
//!
//! The Python module could also launch a local Chromium (through
//! `CHROMIUM_EXECUTABLE_PATH`) when no endpoint was set. That is dropped: the
//! driver speaks Playwright's protocol to a server, and the lane always has one.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use serde_json::{json, Value};

use super::client::{
    Browser, ContextOptions, EventKind, Listener, Page, PageEvent, Response, Viewport,
};
use super::error::Error;
use super::locator::{Click, Filter, Locator, Screenshot, WaitFor};
use super::protocol::{RoleOptions, TextMatch};
use crate::exec::Ctx;
use crate::libraries::journeys::diagnostics::redact;
use crate::libraries::py;
use crate::library::Failure;

/// How long a page transition may take (sign-in, a route change), in ms.
pub const TRANSITION_MS: f64 = 90_000.0;
/// How long one action may take, in ms; every new page's default timeout.
pub const ACTION_MS: f64 = 30_000.0;
/// The variable naming the Playwright run-server.
pub const ENDPOINT_VARIABLE: &str = "PORTAL_BROWSER_WS_ENDPOINT";

thread_local! {
    static SHARED: RefCell<Option<Browser>> = const { RefCell::new(None) };
    static STAGED: RefCell<Vec<Staged>> = const { RefCell::new(Vec::new()) };
}

/// A screenshot taken during the case, kept or dropped when it ends.
struct Staged {
    file: PathBuf,
    name: String,
    keep_on_failure: bool,
}

/// `observations.launch_options()`: headless, Playwright's bundled Chromium.
pub fn launch_options() -> Value {
    json!({"headless": true})
}

/// The run's browser, connected on first use (and again after it was lost).
///
/// # Errors
/// When `PORTAL_BROWSER_WS_ENDPOINT` is not set, or the server cannot be
/// reached; the next call tries again.
pub fn browser() -> Result<Browser, Failure> {
    browser_at(
        std::env::var(ENDPOINT_VARIABLE)
            .ok()
            .filter(|endpoint| !endpoint.is_empty()),
    )
}

fn browser_at(endpoint: Option<String>) -> Result<Browser, Failure> {
    if let Some(shared) = SHARED
        .with(|shared| shared.borrow().clone())
        .filter(Browser::is_connected)
    {
        return Ok(shared);
    }
    let endpoint = endpoint.ok_or_else(|| {
        Failure::fail(format!(
            "{ENDPOINT_VARIABLE} is not set: step-robot drives the browser through a Playwright run-server"
        ))
    })?;
    let options = py::dumps(&launch_options());
    let started = Browser::connect(
        &endpoint,
        &[("x-playwright-launch-options", options.as_str())],
    )?;
    SHARED.with(|shared| *shared.borrow_mut() = Some(started.clone()));
    Ok(started)
}

/// Closes the run's browser (Python's `atexit` handler). Dropping the process
/// closes the socket too, and the server then closes the browser.
pub fn stop() {
    if let Some(browser) = SHARED.with(|shared| shared.borrow_mut().take()) {
        browser.close();
    }
}

/// A fresh context and page; close it with [`close_page`].
///
/// # Errors
/// As [`browser`], or when the browser refuses a new context.
pub fn new_page() -> Result<Page, Failure> {
    let context = browser()?.new_context(
        ContextOptions::default()
            .viewport(Viewport {
                width: 1280,
                height: 900,
            })
            .locale("en-US")
            .accept_downloads(true),
    )?;
    let page = context.new_page()?;
    page.set_default_timeout(ACTION_MS);
    Ok(page)
}

/// Closes the page's context; a failure is the warning to log, which names
/// only the error's class.
pub fn close_page(page: Option<&Page>) -> Option<String> {
    let page = page?;
    page.context()
        .close()
        .err()
        .map(|error| format!("Closing the browser context failed: {}", error.name))
}

/// [`close_page`], logging the warning.
pub fn close_page_logged(ctx: &mut Ctx<'_>, page: Option<&Page>) {
    if let Some(warning) = close_page(page) {
        ctx.warn(warning);
    }
}

/// What the session's helpers need from a set of elements: a [`Locator`] in
/// the driver, a fake in tests.
pub trait Elements: Sized + Clone {
    /// `count()`.
    ///
    /// # Errors
    /// The driver's error.
    fn count(&self) -> Result<usize, Error>;
    /// `nth(index)`.
    fn nth(&self, index: usize) -> Self;
    /// `.first`.
    fn first(&self) -> Self;
    /// `is_visible()`.
    ///
    /// # Errors
    /// The driver's error.
    fn is_visible(&self) -> Result<bool, Error>;
    /// `inner_text()`.
    ///
    /// # Errors
    /// The driver's error.
    fn inner_text(&self) -> Result<String, Error>;
    /// `fill(value)`.
    ///
    /// # Errors
    /// The driver's error.
    fn fill(&self, value: &str) -> Result<(), Error>;
    /// `click()`.
    ///
    /// # Errors
    /// The driver's error.
    fn click(&self) -> Result<(), Error>;
    /// `press_sequentially(text)`.
    ///
    /// # Errors
    /// The driver's error.
    fn press_sequentially(&self, text: &str) -> Result<(), Error>;
    /// `wait_for(timeout=…)`: until visible.
    ///
    /// # Errors
    /// The driver's error.
    fn wait_visible(&self, timeout: f64) -> Result<(), Error>;
    /// `evaluate(expression)` with the element.
    ///
    /// # Errors
    /// The driver's error.
    fn evaluate(&self, expression: &str) -> Result<Value, Error>;
    /// `locator(selector)` within these elements.
    fn locator(&self, selector: &str) -> Self;
    /// `all()`: each matching element.
    ///
    /// # Errors
    /// The driver's error.
    fn all(&self) -> Result<Vec<Self>, Error>;
    /// `all_inner_texts()`.
    ///
    /// # Errors
    /// The driver's error.
    fn all_inner_texts(&self) -> Result<Vec<String>, Error>;
    /// `get_attribute(name)`.
    ///
    /// # Errors
    /// The driver's error.
    fn get_attribute(&self, name: &str) -> Result<Option<String>, Error>;
    /// `is_checked()`.
    ///
    /// # Errors
    /// The driver's error.
    fn is_checked(&self) -> Result<bool, Error>;
    /// `press(key)`.
    ///
    /// # Errors
    /// The driver's error.
    fn press(&self, key: &str) -> Result<(), Error>;
}

/// What the session's helpers need from a page.
pub trait Surface {
    /// The page's element sets.
    type Found: Elements;
    /// `locator(selector)`.
    fn locator(&self, selector: &str) -> Self::Found;
    /// `locator(selector, has_text=text)`.
    fn locator_has_text(&self, selector: &str, text: &str) -> Self::Found;
    /// [`shown`]: what the page shows of `selector`, for a failure text.
    fn shown(&self, selector: &str) -> String;
    /// `keyboard.press(key)`.
    ///
    /// # Errors
    /// The driver's error.
    fn press_key(&self, key: &str) -> Result<(), Error>;
    /// `wait_for_timeout(ms)`.
    ///
    /// # Errors
    /// The driver's error.
    fn wait_for_timeout(&self, timeout: f64) -> Result<(), Error>;
    /// `evaluate(expression)`.
    ///
    /// # Errors
    /// The driver's error.
    fn evaluate(&self, expression: &str) -> Result<Value, Error>;
    /// `time.monotonic()` in seconds: [`first_visible`]'s clock, which a fake may replace.
    fn monotonic(&self) -> f64 {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        START.elapsed().as_secs_f64()
    }
}

impl Elements for Locator {
    fn count(&self) -> Result<usize, Error> {
        Locator::count(self)
    }
    fn nth(&self, index: usize) -> Self {
        Locator::nth(self, index as i64)
    }
    fn first(&self) -> Self {
        Locator::first(self)
    }
    fn is_visible(&self) -> Result<bool, Error> {
        Locator::is_visible(self)
    }
    fn inner_text(&self) -> Result<String, Error> {
        Locator::inner_text(self)
    }
    fn fill(&self, value: &str) -> Result<(), Error> {
        Locator::fill(self, value)
    }
    fn click(&self) -> Result<(), Error> {
        Locator::click(self)
    }
    fn press_sequentially(&self, text: &str) -> Result<(), Error> {
        Locator::press_sequentially(self, text)
    }
    fn wait_visible(&self, timeout: f64) -> Result<(), Error> {
        self.wait_for_with(WaitFor::default().timeout(timeout))
    }
    fn evaluate(&self, expression: &str) -> Result<Value, Error> {
        Locator::evaluate(self, expression)
    }
    fn locator(&self, selector: &str) -> Self {
        Locator::locator(self, selector)
    }
    fn all(&self) -> Result<Vec<Self>, Error> {
        Locator::all(self)
    }
    fn all_inner_texts(&self) -> Result<Vec<String>, Error> {
        Locator::all_inner_texts(self)
    }
    fn get_attribute(&self, name: &str) -> Result<Option<String>, Error> {
        Locator::get_attribute(self, name)
    }
    fn is_checked(&self) -> Result<bool, Error> {
        Locator::is_checked(self)
    }
    fn press(&self, key: &str) -> Result<(), Error> {
        Locator::press(self, key)
    }
}

impl Surface for Page {
    type Found = Locator;
    fn locator(&self, selector: &str) -> Locator {
        Page::locator(self, selector)
    }
    fn locator_has_text(&self, selector: &str, text: &str) -> Locator {
        Page::locator_with(self, selector, Filter::default().has_text(text))
    }
    fn shown(&self, selector: &str) -> String {
        shown(self, selector)
    }
    fn press_key(&self, key: &str) -> Result<(), Error> {
        self.keyboard().press(key)
    }
    fn wait_for_timeout(&self, timeout: f64) -> Result<(), Error> {
        Page::wait_for_timeout(self, timeout)
    }
    fn evaluate(&self, expression: &str) -> Result<Value, Error> {
        Page::evaluate(self, expression)
    }
}

/// The page path without query or fragment, which may carry OAuth codes.
pub fn path_of<P: Surface>(page: &P) -> String {
    match page.evaluate("window.location.pathname") {
        Ok(Value::String(path)) => path,
        Ok(other) => py::str(&other),
        Err(error) => format!("unknown ({})", error.name),
    }
}

/// Waits until one of the `(name, selector)` choices is visible and returns its name.
///
/// # Errors
/// `None of <names> appeared within <s>s (page path <path>)`, or the driver's error.
pub fn first_visible<'a, P: Surface>(
    page: &P,
    choices: &[(&'a str, &str)],
    timeout_ms: f64,
) -> Result<&'a str, Failure> {
    let deadline = page.monotonic() + timeout_ms / 1000.0;
    while page.monotonic() < deadline {
        for (name, selector) in choices {
            if page.locator(selector).first().is_visible()? {
                return Ok(name);
            }
        }
        page.wait_for_timeout(250.0)?;
    }
    let names: Vec<&str> = choices.iter().map(|(name, _)| *name).collect();
    Err(Failure::fail(format!(
        "None of {} appeared within {}s (page path {})",
        names.join(", "),
        (timeout_ms / 1000.0).floor(),
        path_of(page)
    )))
}

/// Fills a Keycloak login page: named text fields, then the password and submit.
///
/// `fields` maps input names (for example `username`) to values. The password
/// goes into the plain field or the structured PIN field, whichever the realm renders.
///
/// # Errors
/// When the realm asks for a PIN and the password is not digits, a field is
/// missing or repeated, or the driver fails.
pub fn keycloak_login<P: Surface>(
    page: &P,
    fields: &[(&str, &str)],
    password: &str,
) -> Result<(), Failure> {
    page.locator("#kc-login").wait_visible(TRANSITION_MS)?;
    let pin = page.locator("#structured-password");
    let pin_shown =
        |pin: &P::Found| -> Result<bool, Error> { Ok(pin.count()? > 0 && pin.is_visible()?) };
    let digits = !password.is_empty() && password.chars().all(char::is_numeric);
    if pin_shown(&pin)? && !digits {
        return Err(Failure::fail(
            "The realm asks for a structured PIN and this password is not one",
        ));
    }
    for (name, value) in fields {
        let field = page.locator(&format!("input[name=\"{name}\"]"));
        let count = field.count()?;
        if count != 1 {
            return Err(Failure::fail(format!(
                "The login form has {count} fields named {}",
                py::repr_str(name)
            )));
        }
        field.fill(value)?;
    }
    if pin_shown(&pin)? {
        pin.click()?;
        pin.press_sequentially(password)?;
    } else {
        page.locator("input[name=\"password\"]").fill(password)?;
    }
    page.locator("#kc-login").click()?;
    Ok(())
}

/// The selectors of Keycloak's error texts.
pub const LOGIN_ERRORS: [&str; 6] = [
    "#input-error",
    "#structured-credential-error",
    ".kc-feedback-text",
    ".pf-c-alert__title",
    ".pf-v5-c-alert__title",
    ".alert-error",
];

/// The visible error text of a Keycloak page (never field values), or `none`.
///
/// # Errors
/// The driver's error.
pub fn login_error<P: Surface>(page: &P) -> Result<String, Failure> {
    let mut texts: Vec<String> = Vec::new();
    for selector in LOGIN_ERRORS {
        let found = page.locator(selector);
        for index in 0..found.count()? {
            if found.nth(index).is_visible()? {
                let text = found
                    .nth(index)
                    .inner_text()?
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if !text.is_empty() && !texts.contains(&text) {
                    texts.push(text);
                }
            }
        }
    }
    let joined = py::head(&texts.join("; "), 300);
    Ok(if joined.is_empty() {
        "none".into()
    } else {
        joined
    })
}

/// A page function naming an element by role and accessible name.
pub const NAME_OF: &str = r#"element => {
    const labelled = element.getAttribute("aria-labelledby");
    const label = labelled && document.getElementById(labelled.split(" ")[0]);
    const name = element.getAttribute("aria-label") || (label ? label.textContent : "");
    return `${element.getAttribute("role") || element.tagName.toLowerCase()} "${name.trim()}"`;
}"#;

/// The locator when it matches exactly one element; otherwise fail naming the
/// matches by role and accessible name (titles and labels, never field values).
///
/// # Errors
/// `<what> matched <n> elements[: role "name", …]`, or the driver's error.
pub fn the_one<E: Elements>(locator: &E, what: &str) -> Result<E, Failure> {
    let count = locator.count()?;
    if count == 1 {
        return Ok(locator.clone());
    }
    let mut names = Vec::new();
    for index in 0..count {
        names.push(py::str(&locator.nth(index).evaluate(NAME_OF)?));
    }
    let listed = if names.is_empty() {
        String::new()
    } else {
        format!(": {}", names.join(", "))
    };
    Err(Failure::fail(format!(
        "{what} matched {count} elements{listed}"
    )))
}

/// A page function describing what the page shows around a control.
pub const SHOWN: &str = r#"(selector) => {
    const words = (text) => (text || "").replace(/\s+/g, " ").trim();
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
}"#;

static UUID: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
        .expect("valid pattern")
});
/// How much of a dialog's text a failure message keeps.
pub const DIALOG_CHARS: usize = 160;

/// Credentials redacted, then identifiers (tenant, event, election ids in paths) masked.
pub fn masked(text: &str) -> String {
    UUID.replace_all(&redact(text), "<id>").into_owned()
}

/// `json.dumps(value, ensure_ascii=False)`.
fn dumps(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(dumps).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!(
                    "{}: {}",
                    super::protocol::json_string(key),
                    dumps(item)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::String(text) => super::protocol::json_string(text),
        Value::Number(number) if number.is_f64() => {
            py::float_repr(number.as_f64().unwrap_or_default())
        }
        other => other.to_string(),
    }
}

/// The page state read by [`SHOWN`] as one line: masked first, then each dialog cut short.
pub fn describe(state: &Value) -> String {
    let mut state = state.as_object().cloned().unwrap_or_default();
    let path = state
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    state.insert("path".into(), json!(masked(&path)));
    let dialogs: Vec<Value> = state
        .get("dialogs")
        .and_then(Value::as_array)
        .map(|dialogs| {
            dialogs
                .iter()
                .map(|dialog| json!(py::head(&masked(&py::str(dialog)), DIALOG_CHARS)))
                .collect()
        })
        .unwrap_or_default();
    state.insert("dialogs".into(), Value::Array(dialogs));
    masked(&dumps(&Value::Object(state)))
}

/// What the page shows around a control, for a failure message: the path, the
/// control's disabled state, position and what is on top of it, and open
/// dialogs (redacted).
pub fn shown(page: &Page, selector: &str) -> String {
    match page.evaluate_with(SHOWN, selector) {
        Ok(state) => describe(&state),
        Err(error) => format!("(the page could not be read: {})", error.name),
    }
}

/// The GraphQL operations the OVCS ballot list sends (voting-portal
/// `routes/ElectionSelectionScreen.tsx`).
pub const CHOOSER_OPERATIONS: [&str; 4] = [
    "GetVoterStatus",
    "GetCastVotes",
    "GetSupportMaterials",
    "GetSupportMaterialsAcknowledgment",
];
/// Hasura's `extensions.code` values, by category; any other code is `other`.
pub const ERROR_CATEGORIES: [(&str, &str); 14] = [
    ("access-denied", "access-denied"),
    ("permission-error", "access-denied"),
    ("validation-failed", "validation-failed"),
    ("parse-failed", "validation-failed"),
    ("invalid-jwt", "jwt"),
    ("jwt-invalid-claims", "jwt"),
    ("jwt-missing-role-claims", "jwt"),
    ("invalid-headers", "jwt"),
    ("unexpected", "unexpected"),
    ("internal-error", "unexpected"),
    ("unexpected-payload", "action-failure"),
    ("postgres-error", "database"),
    ("data-exception", "database"),
    ("constraint-violation", "database"),
];
/// How many requests a [`RequestLog`] keeps.
pub const MAX_REQUESTS: usize = 20;
/// The label of the ballot list's JSON file downloads.
pub const PUBLICATION_FILE: &str = "JSON file";
/// The largest answer a [`RequestLog`] reads.
pub const MAX_BODY_BYTES: usize = 256 * 1024;

/// The operation name, or `other` when it is not on the allowlist.
pub fn operation_label(operation: Option<&str>) -> String {
    match operation {
        Some(name) if CHOOSER_OPERATIONS.contains(&name) => name.to_string(),
        _ => "other".into(),
    }
}

/// `2xx`, `4xx`… or `no response`.
pub fn status_class(status: Option<u16>) -> String {
    match status {
        Some(status) if status > 0 => format!("{}xx", status / 100),
        _ => "no response".into(),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// From a GraphQL answer's bytes, only whether it carried errors and their
/// categories: `("unknown", [])` when it cannot be read within the limit.
pub fn error_reading(body: Option<&[u8]>, limit: usize) -> (String, Vec<String>) {
    let unknown = || ("unknown".to_string(), Vec::new());
    let Some(body) = body.filter(|body| body.len() <= limit) else {
        return unknown();
    };
    let Ok(document) = serde_json::from_slice::<Value>(body) else {
        return unknown();
    };
    let errors = document
        .as_object()
        .and_then(|object| object.get("errors"))
        .filter(|errors| truthy(errors));
    let Some(errors) = errors else {
        return ("false".into(), Vec::new());
    };
    let listed = match errors {
        Value::Array(items) => items.clone(),
        other => vec![other.clone()],
    };
    let mut categories: Vec<String> = Vec::new();
    for error in &listed {
        let extensions = error
            .as_object()
            .and_then(|error| error.get("extensions"))
            .filter(|e| truthy(e));
        let code = match extensions {
            Some(Value::Object(extensions)) => extensions.get("code").and_then(Value::as_str),
            Some(_) => return unknown(),
            None => None,
        };
        let category = code
            .and_then(|code| ERROR_CATEGORIES.iter().find(|(name, _)| *name == code))
            .map_or("other", |(_, category)| category);
        if !categories.iter().any(|seen| seen == category) {
            categories.push(category.to_string());
        }
    }
    ("true".into(), categories)
}

/// An answer the log may read when it writes its summary.
pub trait Answer {
    /// A response header, by lower-case name.
    fn header(&self, name: &str) -> Option<String>;
    /// The body.
    ///
    /// # Errors
    /// When the body is gone.
    fn body(&self) -> Result<Vec<u8>, Error>;
}

impl Answer for Response {
    fn header(&self, name: &str) -> Option<String> {
        self.headers().get(name).cloned()
    }
    fn body(&self) -> Result<Vec<u8>, Error> {
        Response::body(self)
    }
}

struct Entry {
    operation: String,
    status: String,
    answer: Option<Box<dyn Answer>>,
}

/// The ballot list's requests while the voter enters, at most [`MAX_REQUESTS`]:
/// each GraphQL request by allowlisted operation name (any other is `other`),
/// its HTTP status class, whether the answer carried GraphQL errors and their
/// categories. Answers are read only when the summary is written, then
/// dropped; variables, messages, data, addresses and tokens are never kept. An
/// answer whose `Content-Length` exceeds [`MAX_BODY_BYTES`] is not read. JSON
/// file downloads are kept as their status class only. A failure inside the
/// log never decides a case.
#[derive(Default)]
pub struct RequestLog {
    entries: Rc<RefCell<Vec<Entry>>>,
    page: Option<Page>,
    listeners: Vec<Listener>,
}

impl RequestLog {
    /// A log of the page's responses and failed requests from now on.
    ///
    /// # Errors
    /// When the page cannot be subscribed to network events.
    pub fn new(page: &Page) -> Result<Self, Failure> {
        let mut log = Self {
            page: Some(page.clone()),
            ..Self::default()
        };
        let entries = log.entries.clone();
        log.listeners
            .push(page.on(EventKind::Response, move |event| {
                if let PageEvent::Response(response) = event {
                    let request = response.request();
                    record(
                        &entries,
                        Some(&request.url()),
                        &request.resource_type(),
                        request.post_data_json(),
                        Some(response.status()),
                        Some(Box::new(response.clone())),
                    );
                }
            })?);
        let entries = log.entries.clone();
        log.listeners
            .push(page.on(EventKind::RequestFailed, move |event| {
                if let PageEvent::RequestFailed(request) = event {
                    record(
                        &entries,
                        Some(&request.url()),
                        &request.resource_type(),
                        request.post_data_json(),
                        None,
                        None,
                    );
                }
            })?);
        Ok(log)
    }

    /// Records one request; `status` `None` for a failed request.
    pub fn record(
        &self,
        url: Option<&str>,
        resource_type: &str,
        post_data_json: Option<Value>,
        status: Option<u16>,
        answer: Option<Box<dyn Answer>>,
    ) {
        record(
            &self.entries,
            url,
            resource_type,
            post_data_json,
            status,
            answer,
        );
    }

    /// Stops listening.
    pub fn stop(&mut self) {
        if let Some(page) = &self.page {
            for listener in self.listeners.drain(..) {
                let _ = page.remove_listener(&listener);
            }
        }
    }

    /// How many requests it holds.
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `[(operation, status class, carried errors, categories)]`, answers read now and dropped.
    pub fn readings(&self) -> Vec<(String, String, String, Vec<String>)> {
        self.entries
            .borrow()
            .iter()
            .map(|entry| {
                let (errors, categories) = read(&entry.operation, entry.answer.as_deref());
                (
                    entry.operation.clone(),
                    entry.status.clone(),
                    errors,
                    categories,
                )
            })
            .collect()
    }

    /// The readings as one line.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .readings()
            .into_iter()
            .map(|(operation, status, errors, categories)| {
                let listed = if categories.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", categories.join(", "))
                };
                format!("{operation} {status} errors={errors}{listed}")
            })
            .collect();
        if parts.is_empty() {
            "no ballot list requests recorded".into()
        } else {
            parts.join(", ")
        }
    }
}

fn operation_of(
    url: Option<&str>,
    resource_type: &str,
    post_data_json: Option<&Value>,
) -> Option<String> {
    let url = url?;
    let path = url.split('?').next().unwrap_or_default();
    if resource_type != "fetch" && resource_type != "xhr" {
        return None;
    }
    if path.ends_with(".json") {
        return Some(PUBLICATION_FILE.into());
    }
    if !path.ends_with("/graphql") {
        return None;
    }
    let operation = post_data_json
        .and_then(Value::as_object)
        .and_then(|body| body.get("operationName"))
        .and_then(Value::as_str);
    Some(operation_label(operation))
}

fn record(
    entries: &RefCell<Vec<Entry>>,
    url: Option<&str>,
    resource_type: &str,
    post_data_json: Option<Value>,
    status: Option<u16>,
    answer: Option<Box<dyn Answer>>,
) {
    if entries.borrow().len() >= MAX_REQUESTS {
        return;
    }
    if let Some(operation) = operation_of(url, resource_type, post_data_json.as_ref()) {
        entries.borrow_mut().push(Entry {
            operation,
            status: status_class(status),
            answer,
        });
    }
}

fn read(operation: &str, answer: Option<&dyn Answer>) -> (String, Vec<String>) {
    if operation == PUBLICATION_FILE {
        return ("n/a".into(), Vec::new());
    }
    let Some(answer) = answer else {
        return ("unknown".into(), Vec::new());
    };
    if let Some(length) = answer.header("content-length") {
        match length.trim().parse::<usize>() {
            Ok(length) if length > MAX_BODY_BYTES => return ("unknown".into(), Vec::new()),
            Ok(_) => {}
            Err(_) => return ("unknown".into(), Vec::new()),
        }
    }
    match answer.body() {
        Ok(body) => error_reading(Some(&body), MAX_BODY_BYTES),
        Err(_) => ("unknown".into(), Vec::new()),
    }
}

/// Clicks the one element matching `selector` once Playwright finds it
/// actionable; when it never does, fails with what the page shows instead of
/// the bare timeout.
///
/// # Errors
/// `<what> could not be clicked within <s>s; the page shows …`, or another driver error.
pub fn click(page: &Page, selector: &str, what: &str, timeout_ms: f64) -> Result<(), Failure> {
    match page
        .locator(selector)
        .click_with(Click::default().timeout(timeout_ms))
    {
        Err(error) if error.is_timeout() => Err(Failure::fail(format!(
            "{what} could not be clicked within {}s; the page shows {}",
            (timeout_ms / 1000.0).floor(),
            shown(page, selector)
        ))),
        other => Ok(other?),
    }
}

/// `observations.capture_refusal`: why a screenshot of this page must not be
/// taken, or `None` when it may. Never on a Keycloak page, never with a
/// password field on screen, never while the address carries OAuth
/// parameters. The reason never repeats the URL.
pub fn capture_refusal(
    url: &str,
    keycloak_url: &str,
    password_fields: usize,
) -> Option<&'static str> {
    const SECRET_MARKERS: [&str; 5] = ["code=", "state=", "token", "session_state", "password"];
    let page = urlsplit(url);
    let keycloak = urlsplit(keycloak_url);
    if !keycloak.netloc.is_empty() && page.netloc == keycloak.netloc {
        return Some("the page is served by Keycloak");
    }
    if page.path.contains("/realms/") || page.path.contains("/protocol/openid-connect") {
        return Some("the page is a Keycloak realm page");
    }
    if password_fields > 0 {
        return Some("a password field is on the page");
    }
    let carried = format!("{}{}", page.query, page.fragment).to_lowercase();
    if SECRET_MARKERS.iter().any(|marker| carried.contains(marker)) {
        return Some("the address carries authentication parameters");
    }
    if page.scheme != "http" && page.scheme != "https" {
        return Some("the page is not a portal page");
    }
    None
}

/// Python's `urllib.parse.urlsplit`, for the parts the refusal reads.
struct Split {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
}

fn urlsplit(url: &str) -> Split {
    let (rest, fragment) = url.split_once('#').unwrap_or((url, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (scheme, rest) = match rest.split_once(':') {
        Some((scheme, after))
            if scheme
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) =>
        {
            (scheme.to_lowercase(), after)
        }
        _ => (String::new(), rest),
    };
    let (netloc, path) = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find('/').unwrap_or(after.len());
            (
                after.get(..end).unwrap_or_default().to_string(),
                after.get(end..).unwrap_or_default().to_string(),
            )
        }
        None => (String::new(), rest.to_string()),
    };
    Split {
        scheme,
        netloc,
        path,
        query: query.to_string(),
        fragment: fragment.to_string(),
    }
}

/// [`screenshot`]'s keyword options.
#[derive(Clone, Copy, Default)]
pub struct Shot<'a> {
    /// Selectors painted over; each must match exactly one element.
    pub mask: &'a [&'a str],
    /// Capture only this element (a locator matching one element).
    pub element: Option<&'a Locator>,
    /// A diagnostic, kept only when the case fails.
    pub keep_on_failure: bool,
}

/// The color masked areas are painted.
pub const MASK_COLOR: &str = "#9e9e9e";

/// Captures the visible page as `<name>.png`, kept only if the case passes
/// (or, with `keep_on_failure`, only if it fails): see [`publish_screenshots`].
///
/// # Errors
/// Refused on login pages and authentication addresses, or when a mask does
/// not match exactly one element; or the driver's error.
pub fn screenshot(page: &Page, name: &str, shot: Shot<'_>) -> Result<(), Failure> {
    let keycloak = std::env::var("KEYCLOAK_URL").unwrap_or_default();
    let passwords = page.locator("input[type=\"password\"]").count()?;
    if let Some(reason) = capture_refusal(&page.url(), &keycloak, passwords) {
        return Err(Failure::fail(format!(
            "Screenshot {name} refused: {reason}"
        )));
    }
    let mut covers = Vec::new();
    for selector in shot.mask {
        let cover = page.locator(selector);
        if cover.count()? != 1 {
            return Err(Failure::fail(format!(
                "Screenshot {name} refused: cannot mask {selector}"
            )));
        }
        covers.push(cover);
    }
    let directory = tempfile::Builder::new()
        .prefix("screenshot-")
        .tempdir()
        .map_err(|error| Failure::fail(format!("Screenshot {name}: {error}")))?
        .keep();
    let file = directory.join("page.png");
    let options = Screenshot::default()
        .path(file.clone())
        .mask(covers)
        .mask_color(MASK_COLOR);
    match shot.element {
        Some(element) => {
            the_one(element, &format!("Screenshot {name}"))?.screenshot(options)?;
        }
        None => {
            page.screenshot(options)?;
        }
    }
    STAGED.with(|staged| {
        staged.borrow_mut().push(Staged {
            file,
            name: name.to_string(),
            keep_on_failure: shot.keep_on_failure,
        })
    });
    Ok(())
}

/// Moves the case's screenshots to `<output>/<name>.png`: evidence when the
/// case passed, diagnostics when it failed; drops the others. Returns the
/// HTML to log for each kept one.
pub fn publish_to(output: &Path, passed: bool) -> Vec<String> {
    let staged: Vec<Staged> = STAGED.with(|staged| staged.borrow_mut().drain(..).collect());
    let mut logged = Vec::new();
    for shot in staged {
        if passed != shot.keep_on_failure {
            let target = output.join(format!("{}.png", shot.name));
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::rename(&shot.file, &target).is_err() {
                let _ = std::fs::copy(&shot.file, &target);
            }
            let link = format!("{}.png", shot.name);
            logged.push(format!(
                "{}<br><a href=\"{link}\"><img src=\"{link}\" width=\"640\"></a>",
                shot.name
            ));
        }
        if let Some(directory) = shot.file.parent() {
            let _ = std::fs::remove_dir_all(directory);
        }
    }
    logged
}

/// [`publish_to`] the run's output directory, logging each kept screenshot.
pub fn publish_screenshots(ctx: &mut Ctx<'_>, passed: bool) {
    let output = ctx.output_dir().to_path_buf();
    for html in publish_to(&output, passed) {
        ctx.info_html(html);
    }
}

/// Visible inner texts of the elements with an ARIA role (optionally an accessible name).
///
/// # Errors
/// The driver's error.
pub fn texts_by_role(page: &Page, role: &str, name: Option<&str>) -> Result<Vec<String>, Failure> {
    let options = name.map(RoleOptions::name).unwrap_or_default();
    Ok(page
        .get_by_role(role, &options)
        .all_inner_texts()?
        .into_iter()
        .map(|text| text.trim().to_string())
        .collect())
}

/// Whether some visible element carries the text.
///
/// # Errors
/// The driver's error.
pub fn shows_text(page: &Page, text: &str, exact: bool) -> Result<bool, Failure> {
    let found = page.get_by_text(TextMatch::from(text), exact);
    for index in 0..found.count()? {
        if found.nth(index as i64).is_visible()? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::HashMap;

    /// A fake element, as `test_browser_session.Element`.
    #[derive(Default)]
    struct Element {
        text: String,
        hidden: bool,
        value: RefCell<Option<String>>,
        clicked: Cell<bool>,
        typed: RefCell<String>,
        name: String,
    }

    #[derive(Clone)]
    struct Found {
        elements: Vec<Rc<Element>>,
        index: Option<usize>,
    }

    impl Found {
        fn one(&self) -> Result<&Rc<Element>, Error> {
            match self.index {
                Some(index) => self
                    .elements
                    .get(index)
                    .ok_or_else(|| Error::new("no element")),
                None if self.elements.len() == 1 => self
                    .elements
                    .first()
                    .ok_or_else(|| Error::new("no element")),
                None => Err(Error::new(format!("{} elements", self.elements.len()))),
            }
        }
    }

    impl Elements for Found {
        fn count(&self) -> Result<usize, Error> {
            Ok(self.elements.len())
        }
        fn nth(&self, index: usize) -> Self {
            Self {
                elements: self.elements.clone(),
                index: Some(index),
            }
        }
        fn first(&self) -> Self {
            self.nth(0)
        }
        fn is_visible(&self) -> Result<bool, Error> {
            Ok(self.one().is_ok_and(|element| !element.hidden))
        }
        fn inner_text(&self) -> Result<String, Error> {
            Ok(self.one()?.text.clone())
        }
        fn fill(&self, value: &str) -> Result<(), Error> {
            *self.one()?.value.borrow_mut() = Some(value.to_string());
            Ok(())
        }
        fn click(&self) -> Result<(), Error> {
            self.one()?.clicked.set(true);
            Ok(())
        }
        fn press_sequentially(&self, text: &str) -> Result<(), Error> {
            self.one()?.typed.borrow_mut().push_str(text);
            Ok(())
        }
        fn wait_visible(&self, _timeout: f64) -> Result<(), Error> {
            Ok(())
        }
        fn evaluate(&self, expression: &str) -> Result<Value, Error> {
            assert!(expression.contains("aria-labelledby"));
            Ok(json!(self.one()?.name))
        }
        fn locator(&self, _selector: &str) -> Self {
            Self {
                elements: Vec::new(),
                index: None,
            }
        }
        fn all(&self) -> Result<Vec<Self>, Error> {
            Ok((0..self.elements.len())
                .map(|index| self.nth(index))
                .collect())
        }
        fn all_inner_texts(&self) -> Result<Vec<String>, Error> {
            Ok(self.elements.iter().map(|e| e.text.clone()).collect())
        }
        fn get_attribute(&self, _name: &str) -> Result<Option<String>, Error> {
            Ok(None)
        }
        fn is_checked(&self) -> Result<bool, Error> {
            Ok(false)
        }
        fn press(&self, _key: &str) -> Result<(), Error> {
            Ok(())
        }
    }

    struct FakePage {
        elements: HashMap<String, Vec<Rc<Element>>>,
    }

    impl FakePage {
        fn new(entries: &[(&str, Vec<Element>)]) -> Self {
            Self {
                elements: entries
                    .iter()
                    .map(|(selector, elements)| {
                        (
                            selector.to_string(),
                            elements
                                .iter()
                                .map(|e| {
                                    Rc::new(Element {
                                        text: e.text.clone(),
                                        hidden: e.hidden,
                                        name: e.name.clone(),
                                        ..Element::default()
                                    })
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            }
        }

        fn element(&self, selector: &str) -> Rc<Element> {
            self.elements
                .get(selector)
                .and_then(|found| found.first())
                .cloned()
                .unwrap_or_default()
        }
    }

    impl Surface for FakePage {
        type Found = Found;
        fn locator(&self, selector: &str) -> Found {
            Found {
                elements: self.elements.get(selector).cloned().unwrap_or_default(),
                index: None,
            }
        }
        fn locator_has_text(&self, selector: &str, _text: &str) -> Found {
            self.locator(selector)
        }
        fn shown(&self, selector: &str) -> String {
            selector.to_string()
        }
        fn press_key(&self, _key: &str) -> Result<(), Error> {
            Ok(())
        }
        fn wait_for_timeout(&self, _timeout: f64) -> Result<(), Error> {
            Ok(())
        }
        fn evaluate(&self, _expression: &str) -> Result<Value, Error> {
            Ok(json!("/tenant/x"))
        }
    }

    fn form(pin: bool) -> FakePage {
        let mut entries = vec![
            ("#kc-login", vec![Element::default()]),
            ("input[name=\"username\"]", vec![Element::default()]),
            ("input[name=\"password\"]", vec![Element::default()]),
        ];
        if pin {
            entries.push(("#structured-password", vec![Element::default()]));
        }
        FakePage::new(&entries)
    }

    #[test]
    fn a_failed_connection_leaves_no_browser_for_the_next_case() {
        let error = browser_at(Some("ws://127.0.0.1:9/".into()))
            .err()
            .map(|failure| failure.message);
        assert!(error
            .is_some_and(|message| message.starts_with("BrowserType.connect: WebSocket error")));
        assert!(SHARED.with(|shared| shared.borrow().is_none()));
        let missing = browser_at(None)
            .err()
            .map(|failure| failure.message)
            .unwrap_or_default();
        assert!(
            missing.starts_with("PORTAL_BROWSER_WS_ENDPOINT is not set"),
            "{missing}"
        );
    }

    #[test]
    fn a_plain_form_gets_username_and_password() {
        let page = form(false);
        assert!(keycloak_login(&page, &[("username", "voter")], "secret").is_ok());
        assert_eq!(
            page.element("input[name=\"username\"]")
                .value
                .borrow()
                .as_deref(),
            Some("voter")
        );
        assert_eq!(
            page.element("input[name=\"password\"]")
                .value
                .borrow()
                .as_deref(),
            Some("secret")
        );
        assert!(page.element("#kc-login").clicked.get());
    }

    #[test]
    fn a_missing_field_stops_before_submitting() {
        let mut page = form(false);
        page.elements.remove("input[name=\"username\"]");
        let error = keycloak_login(&page, &[("username", "voter")], "secret")
            .err()
            .map(|f| f.message);
        assert_eq!(
            error.as_deref(),
            Some("The login form has 0 fields named 'username'")
        );
        assert!(!page.element("#kc-login").clicked.get());
    }

    #[test]
    fn a_pin_form_refuses_a_password_that_is_not_digits() {
        let page = form(true);
        let error = keycloak_login(&page, &[("username", "voter")], "secret")
            .err()
            .map(|f| f.message);
        assert!(error.is_some_and(|message| message.contains("structured PIN")));
        assert!(!page.element("#kc-login").clicked.get());
    }

    #[test]
    fn a_pin_form_takes_digits() {
        let page = form(true);
        assert!(keycloak_login(&page, &[("username", "voter")], "123456").is_ok());
        assert_eq!(
            page.element("#structured-password").typed.borrow().as_str(),
            "123456"
        );
    }

    fn named(names: &[&str]) -> Found {
        Found {
            elements: names
                .iter()
                .map(|name| {
                    Rc::new(Element {
                        name: name.to_string(),
                        ..Element::default()
                    })
                })
                .collect(),
            index: None,
        }
    }

    #[test]
    fn the_one_returns_a_unique_match() {
        let found = named(&["dialog \"Some selections are unfilled\""]);
        assert!(the_one(&found, "The open dialog").is_ok());
    }

    #[test]
    fn the_one_names_each_element_of_an_ambiguous_match() {
        let found = named(&[
            "dialog \"Some selections are unfilled\"",
            "dialog \"Cast your ballot?\"",
        ]);
        assert_eq!(
            the_one(&found, "The open dialog").err().map(|f| f.message).as_deref(),
            Some("The open dialog matched 2 elements: dialog \"Some selections are unfilled\", dialog \"Cast your ballot?\"")
        );
    }

    #[test]
    fn the_one_says_so_when_nothing_matches() {
        assert_eq!(
            the_one(&named(&[]), "The open dialog")
                .err()
                .map(|f| f.message)
                .as_deref(),
            Some("The open dialog matched 0 elements")
        );
    }

    #[test]
    fn login_error_reads_visible_error_texts_only() {
        let page = FakePage::new(&[
            (
                "#input-error",
                vec![Element {
                    text: " Invalid  username or password. ".into(),
                    ..Element::default()
                }],
            ),
            ("..alert-error", vec![]),
            (
                ".alert-error",
                vec![Element {
                    text: "hidden".into(),
                    hidden: true,
                    ..Element::default()
                }],
            ),
        ]);
        assert_eq!(
            login_error(&page).ok().as_deref(),
            Some("Invalid username or password.")
        );
        assert_eq!(
            login_error(&FakePage::new(&[])).ok().as_deref(),
            Some("none")
        );
    }

    #[test]
    fn first_visible_names_the_choice_or_fails_with_the_path() {
        let page = FakePage::new(&[("#portal", vec![Element::default()])]);
        assert_eq!(
            first_visible(&page, &[("code", "#otp"), ("portal", "#portal")], 1000.0).ok(),
            Some("portal")
        );
        let error = first_visible(&page, &[("code", "#otp")], 1.0)
            .err()
            .map(|f| f.message);
        assert_eq!(
            error.as_deref(),
            Some("None of code appeared within 0s (page path /tenant/x)")
        );
    }

    fn stage(name: &str, keep_on_failure: bool) {
        let directory = tempfile::tempdir()
            .map(|dir| dir.keep())
            .unwrap_or_default();
        let file = directory.join("page.png");
        let _ = std::fs::write(&file, b"png");
        STAGED.with(|staged| {
            staged.borrow_mut().push(Staged {
                file,
                name: name.into(),
                keep_on_failure,
            })
        });
    }

    fn published(passed: bool) -> Vec<String> {
        let output = tempfile::tempdir()
            .map(|dir| dir.keep())
            .unwrap_or_default();
        stage("browser/evidence", false);
        stage("browser/diagnostic", true);
        let logged = publish_to(&output, passed);
        assert_eq!(logged.len(), 1);
        let mut names: Vec<String> = std::fs::read_dir(output.join("browser"))
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        let _ = std::fs::remove_dir_all(output);
        names
    }

    #[test]
    fn a_passing_case_keeps_evidence_only() {
        assert_eq!(published(true), ["evidence.png"]);
    }

    #[test]
    fn a_failing_case_keeps_diagnostics_only() {
        assert_eq!(published(false), ["diagnostic.png"]);
    }

    fn state() -> Value {
        json!({
            "path": "/tenant/90505c8a-23a9-4cdf-a26b-4e19f6a097d5/event/0D6F1A2B-3C4D-4E5F-8A9B-0C1D2E3F4A5B/election-chooser",
            "viewport": [1280, 900],
            "matches": [{"disabled": false, "box": [1, 2, 3, 4], "on_top": "itself"}],
            "dialogs": [format!("div.MuiDialog-root: Ballot {} 11111111-2222-3333-4444-555555555555", "x".repeat(120))],
        })
    }

    #[test]
    fn identifiers_in_the_path_and_dialogs_are_masked() {
        let text = describe(&state());
        assert!(!UUID.is_match(&text));
        assert!(
            text.contains("\"/tenant/<id>/event/<id>/election-chooser\""),
            "{text}"
        );
        assert!(text.starts_with("{\"path\": "), "{text}");
    }

    #[test]
    fn a_dialog_is_masked_before_it_is_cut() {
        let described: Value = serde_json::from_str(&describe(&state())).unwrap_or_default();
        let dialog = described["dialogs"][0]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(dialog.ends_with("<id>"), "{dialog}");
        assert!(!dialog.contains("1111") && !dialog.contains("5555"));
    }

    #[test]
    fn credentials_are_redacted_too() {
        let mut state = state();
        state["dialogs"] = json!(["Bearer abcdefghijklmnopqrstuvwxyz0123456789"]);
        assert!(!describe(&state).contains("abcdefghijklmnopqrstuvwxyz0123456789"));
    }

    const SECRETS: [&str; 6] = [
        "90505c8a-23a9-4cdf-a26b-4e19f6a097d5",
        "voter-0001",
        "eyJhbGciOi",
        "Could not verify",
        "$.selectionSet",
        "electionEventId",
    ];

    struct FakeAnswer {
        headers: HashMap<String, String>,
        body: Option<Vec<u8>>,
        reads: Rc<Cell<usize>>,
    }

    impl Answer for FakeAnswer {
        fn header(&self, name: &str) -> Option<String> {
            self.headers.get(name).cloned()
        }
        fn body(&self) -> Result<Vec<u8>, Error> {
            self.reads.set(self.reads.get() + 1);
            self.body.clone().ok_or_else(|| Error::new("gone"))
        }
    }

    struct Graphql {
        operation: String,
        body: Option<Vec<u8>>,
        headers: HashMap<String, String>,
        reads: Rc<Cell<usize>>,
    }

    fn graphql(operation: &str, body: Option<Vec<u8>>) -> Graphql {
        Graphql {
            operation: operation.into(),
            body: Some(
                body.unwrap_or_else(|| json!({"data": {"x": SECRETS[1]}}).to_string().into_bytes()),
            ),
            headers: HashMap::new(),
            reads: Rc::new(Cell::new(0)),
        }
    }

    fn unreadable(operation: &str) -> Graphql {
        Graphql {
            body: None,
            ..graphql(operation, None)
        }
    }

    fn errors(codes: &[&str]) -> Vec<u8> {
        let errors: Vec<Value> = codes
            .iter()
            .map(|code| {
                json!({"message": format!("Could not verify JWT for {} {}", SECRETS[0], SECRETS[2]),
                       "extensions": {"code": code, "path": SECRETS[4]}})
            })
            .collect();
        json!({"errors": errors, "data": null})
            .to_string()
            .into_bytes()
    }

    fn respond(log: &RequestLog, response: &Graphql) {
        log.record(
            Some("http://h:8080/v1/graphql?x=1"),
            "fetch",
            Some(json!({"operationName": response.operation, "variables": {"electionEventId": SECRETS[0]}})),
            Some(200),
            Some(Box::new(FakeAnswer {
                headers: response.headers.clone(),
                body: response.body.clone(),
                reads: response.reads.clone(),
            })),
        );
    }

    fn summary(responses: &[Graphql]) -> String {
        let log = RequestLog::default();
        for response in responses {
            respond(&log, response);
        }
        let text = log.summary();
        for secret in SECRETS {
            assert!(!text.contains(secret), "{text}");
        }
        text
    }

    #[test]
    fn errors_on_the_voter_status_only() {
        assert_eq!(
            summary(&[
                graphql("GetVoterStatus", Some(errors(&["invalid-jwt"]))),
                graphql("GetCastVotes", None)
            ]),
            "GetVoterStatus 2xx errors=true (jwt), GetCastVotes 2xx errors=false"
        );
    }

    #[test]
    fn errors_on_the_cast_votes_only() {
        assert_eq!(
            summary(&[
                graphql("GetVoterStatus", None),
                graphql("GetCastVotes", Some(errors(&["access-denied"])))
            ]),
            "GetVoterStatus 2xx errors=false, GetCastVotes 2xx errors=true (access-denied)"
        );
    }

    #[test]
    fn errors_on_both() {
        assert_eq!(
            summary(&[
                graphql("GetVoterStatus", Some(errors(&["unexpected", "validation-failed"]))),
                graphql("GetCastVotes", Some(errors(&["unexpected-payload"]))),
            ]),
            "GetVoterStatus 2xx errors=true (unexpected, validation-failed), GetCastVotes 2xx errors=true (action-failure)"
        );
    }

    #[test]
    fn an_answer_without_errors() {
        assert_eq!(
            summary(&[graphql("GetVoterStatus", None)]),
            "GetVoterStatus 2xx errors=false"
        );
    }

    #[test]
    fn an_answer_declared_over_the_limit_is_not_read() {
        let mut declared = graphql("GetVoterStatus", Some(errors(&["invalid-jwt"])));
        declared
            .headers
            .insert("content-length".into(), (MAX_BODY_BYTES + 1).to_string());
        let reads = declared.reads.clone();
        assert_eq!(summary(&[declared]), "GetVoterStatus 2xx errors=unknown");
        assert_eq!(reads.get(), 0);
    }

    #[test]
    fn an_unreadable_or_oversized_answer_is_unknown() {
        let mut oversized = b"{".to_vec();
        oversized.extend(std::iter::repeat_n(b' ', MAX_BODY_BYTES));
        oversized.push(b'}');
        assert_eq!(
            summary(&[
                unreadable("GetVoterStatus"),
                graphql("GetCastVotes", Some(oversized)),
                graphql("GetVoterStatus", Some(b"<html>".to_vec())),
            ]),
            "GetVoterStatus 2xx errors=unknown, GetCastVotes 2xx errors=unknown, GetVoterStatus 2xx errors=unknown"
        );
    }

    #[test]
    fn an_operation_off_the_allowlist_is_other() {
        assert_eq!(
            summary(&[graphql("StealTokens", Some(errors(&["invalid-jwt"])))]),
            "other 2xx errors=true (jwt)"
        );
    }

    #[test]
    fn a_code_off_the_allowlist_is_other() {
        let code = format!("leak-{}", SECRETS[0]);
        assert_eq!(
            summary(&[graphql("GetVoterStatus", Some(errors(&[code.as_str()])))]),
            "GetVoterStatus 2xx errors=true (other)"
        );
    }

    #[test]
    fn publication_files_keep_only_their_status_class_and_other_requests_are_ignored() {
        let log = RequestLog::default();
        log.record(Some("http://p/app.js"), "script", None, Some(200), None);
        log.record(
            Some(&format!(
                "http://m/b/{}/summary.json?X-Amz-Signature=abc",
                SECRETS[0]
            )),
            "fetch",
            None,
            None,
            None,
        );
        assert_eq!(log.summary(), "JSON file no response errors=n/a");
    }

    #[test]
    fn the_log_is_bounded() {
        let log = RequestLog::default();
        for _ in 0..MAX_REQUESTS + 5 {
            respond(&log, &graphql("GetCastVotes", None));
        }
        assert_eq!(log.len(), MAX_REQUESTS);
    }

    #[test]
    fn a_broken_request_never_breaks_the_log() {
        let log = RequestLog::default();
        log.record(None, "fetch", None, Some(200), None);
        assert_eq!(log.summary(), "no ballot list requests recorded");
    }

    #[test]
    fn screenshots_are_refused_on_sign_in_pages() {
        let keycloak = "http://keycloak:8090/";
        assert_eq!(
            capture_refusal("http://keycloak:8090/x", keycloak, 0),
            Some("the page is served by Keycloak")
        );
        assert_eq!(
            capture_refusal("http://p/realms/t/login", "", 0),
            Some("the page is a Keycloak realm page")
        );
        assert_eq!(
            capture_refusal("http://p/x", keycloak, 1),
            Some("a password field is on the page")
        );
        assert_eq!(
            capture_refusal("http://p/x?code=1", keycloak, 0),
            Some("the address carries authentication parameters")
        );
        assert_eq!(
            capture_refusal("about:blank", keycloak, 0),
            Some("the page is not a portal page")
        );
        assert_eq!(
            capture_refusal(
                "http://localhost:3000/tenant/t/event/e/election-chooser",
                keycloak,
                0
            ),
            None
        );
    }

    #[test]
    fn launch_options_are_headless_and_sent_as_python_wrote_them() {
        assert_eq!(py::dumps(&launch_options()), "{\"headless\": true}");
    }
}
