// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Browsers, contexts, pages and what they emit: the part of the Python sync
//! API the battery uses, over [`Connection`]. Ported from the Python client's
//! `browser_type.py`, `browser.py`, `browser_context.py`, `page.py`,
//! `frame.py`, `network.py`, `fetch.py`, `artifact.py`, `input.py`,
//! `cdp_session.py` and `waiter.py`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::{json, Value};

use super::connection::{Connection, Handler};
use super::error::{Error, Result};
use super::locator::{options, Filter, Locator, Screenshot, Wait, NO_TIMEOUT};
use super::protocol::{
    format_log_recording, get_by_label_selector, get_by_role_selector, get_by_text_selector,
    glob_to_regex_pattern, js_number, parse_serialized_value, serialize_argument,
    url_without_query, Arg, RoleOptions, TextMatch,
};

/// Playwright's default timeout for actions and navigations, in milliseconds.
pub const DEFAULT_TIMEOUT: f64 = 30_000.0;

fn guid_of(value: Option<&Value>) -> Option<String> {
    value?.get("guid")?.as_str().map(String::from)
}

/// The deadline of a wait of `timeout` ms; for Playwright's 0, the
/// unanswered-call `limit` from now. Fixed once per wait: a wait of several
/// steps (navigations, then a load state) shares it, rather than each step
/// starting the limit again.
fn deadline_of(timeout: f64, limit: Duration) -> Instant {
    let now = Instant::now();
    if timeout > 0.0 {
        now + Duration::from_secs_f64(timeout / 1000.0)
    } else {
        now + limit
    }
}

/// What a wait of `timeout` ms exceeded: its timeout, or for Playwright's 0
/// the unanswered-call limit that bounds it.
fn exceeded(timeout: f64, limit: Duration) -> String {
    if timeout > 0.0 {
        format!("Timeout {}ms exceeded", js_number(timeout))
    } else {
        format!(
            "No timeout was set, and nothing came within the {} s limit of an unanswered wait",
            js_number(limit.as_secs_f64())
        )
    }
}

/// A browser on a Playwright server.
#[derive(Clone)]
pub struct Browser {
    conn: Rc<Connection>,
    guid: String,
}

impl Browser {
    /// `chromium.connect(endpoint, headers=…)`: the browser a Playwright
    /// run-server launches for this connection, with the launch options of the
    /// `x-playwright-launch-options` header.
    ///
    /// # Errors
    /// When the server cannot be reached, refuses the client's version, or is
    /// not a run-server.
    pub fn connect(endpoint: &str, headers: &[(&str, &str)]) -> Result<Self> {
        let mut all = vec![("x-playwright-browser".to_string(), "chromium".to_string())];
        all.extend(
            headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        let conn = Connection::open(endpoint, &all, Duration::from_secs(30))
            .map_err(|error| error.in_call("BrowserType.connect"))?;
        let result = conn
            .call(
                "",
                "initialize",
                json!({"sdkLanguage": "python"}),
                NO_TIMEOUT,
            )
            .map_err(|error| error.in_call("BrowserType.connect"))?;
        let playwright = guid_of(result.get("playwright")).unwrap_or_default();
        let browser = conn
            .initializer(&playwright)
            .and_then(|initializer| guid_of(initializer.get("preLaunchedBrowser")));
        match browser {
            Some(guid) => Ok(Self { conn, guid }),
            None => {
                conn.close();
                Err(
                    Error::new("Malformed endpoint. Did you use BrowserType.launchServer method?")
                        .in_call("BrowserType.connect"),
                )
            }
        }
    }

    /// The browser's version, as `browser.version`.
    pub fn version(&self) -> String {
        self.conn
            .initializer(&self.guid)
            .and_then(|initializer| {
                initializer
                    .get("version")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_default()
    }

    /// `new_context(viewport=…, locale=…, accept_downloads=…, …)`: a fresh
    /// context, with no cookies or storage.
    ///
    /// # Errors
    /// When the browser is gone or refuses the options.
    pub fn new_context(&self, options: ContextOptions) -> Result<BrowserContext> {
        let params = json!({
            "noDefaultViewport": options.no_viewport.unwrap_or(false),
            "viewport": if options.no_viewport.unwrap_or(false) { Value::Null } else {
                options.viewport.map(|v| json!({"width": v.width, "height": v.height})).unwrap_or(Value::Null)
            },
            "ignoreHTTPSErrors": options.ignore_https_errors,
            "userAgent": options.user_agent,
            "locale": options.locale,
            "timezoneId": options.timezone_id,
            "deviceScaleFactor": options.device_scale_factor,
            "isMobile": options.is_mobile,
            "hasTouch": options.has_touch,
            "colorScheme": options.color_scheme,
            "acceptDownloads": options.accept_downloads.map(|accept| if accept { "accept" } else { "deny" }),
            "selectorEngines": [],
        });
        let result = self
            .conn
            .call(&self.guid, "newContext", params, NO_TIMEOUT)
            .map_err(|error| error.in_call("Browser.new_context"))?;
        let guid = guid_of(result.get("context"))
            .ok_or_else(|| Error::new("No context in the answer").in_call("Browser.new_context"))?;
        Ok(BrowserContext {
            conn: self.conn.clone(),
            guid,
        })
    }

    /// `close()`: closes the connection, and with it the browser the server
    /// launched for it.
    pub fn close(&self) {
        self.conn.close();
    }

    /// Whether the connection to the server still stands.
    pub fn is_connected(&self) -> bool {
        self.conn.closed_error().is_none()
    }
}

/// A viewport size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// Width in CSS pixels.
    pub width: u32,
    /// Height in CSS pixels.
    pub height: u32,
}

options! {
    /// `new_context(...)`'s options.
    ContextOptions {
        /// `viewport=`.
        viewport: Viewport,
        /// `no_viewport=`.
        no_viewport: bool,
        /// `ignore_https_errors=`.
        ignore_https_errors: bool,
        /// `user_agent=`.
        user_agent: String,
        /// `locale=`, such as `en-US`.
        locale: String,
        /// `timezone_id=`, such as `Europe/Madrid`.
        timezone_id: String,
        /// `device_scale_factor=`.
        device_scale_factor: f64,
        /// `is_mobile=`.
        is_mobile: bool,
        /// `has_touch=`.
        has_touch: bool,
        /// `color_scheme=`: `light`, `dark` or `no-preference`.
        color_scheme: String,
        /// `accept_downloads=`.
        accept_downloads: bool,
    }
}

/// A browser context: an isolated session with its own cookies and storage.
#[derive(Clone)]
pub struct BrowserContext {
    conn: Rc<Connection>,
    guid: String,
}

impl BrowserContext {
    /// `new_page()`.
    ///
    /// # Errors
    /// When the context is closed.
    pub fn new_page(&self) -> Result<Page> {
        let result = self
            .conn
            .call(&self.guid, "newPage", json!({}), NO_TIMEOUT)
            .map_err(|error| error.in_call("BrowserContext.new_page"))?;
        let guid = guid_of(result.get("page")).ok_or_else(|| {
            Error::new("No page in the answer").in_call("BrowserContext.new_page")
        })?;
        Page::new(self.clone(), guid)
    }

    /// `close()`: closes the context and its pages.
    ///
    /// # Errors
    /// When the server fails to close it; a context already gone is closed.
    pub fn close(&self) -> Result<()> {
        if let Some(request) = self.request_guid() {
            let _ = self.conn.call(&request, "dispose", json!({}), NO_TIMEOUT);
        }
        match self.conn.call(&self.guid, "close", json!({}), NO_TIMEOUT) {
            Err(error) if !error.is_target_closed() => Err(error.in_call("BrowserContext.close")),
            _ => Ok(()),
        }
    }

    fn request_guid(&self) -> Option<String> {
        guid_of(self.conn.initializer(&self.guid)?.get("requestContext"))
    }

    /// `request`: the context's API request context, which shares its cookies.
    pub fn request(&self) -> ApiRequestContext {
        ApiRequestContext {
            conn: self.conn.clone(),
            guid: self.request_guid().unwrap_or_default(),
        }
    }

    /// `new_cdp_session(page)`: a raw Chrome DevTools Protocol session.
    ///
    /// # Errors
    /// When the browser is not Chromium or the page is gone.
    pub fn new_cdp_session(&self, page: &Page) -> Result<CdpSession> {
        let result = self
            .conn
            .call(
                &self.guid,
                "newCDPSession",
                json!({"page": {"guid": page.inner.guid}}),
                NO_TIMEOUT,
            )
            .map_err(|error| error.in_call("BrowserContext.new_cdp_session"))?;
        let guid = guid_of(result.get("session")).ok_or_else(|| {
            Error::new("No session in the answer").in_call("BrowserContext.new_cdp_session")
        })?;
        Ok(CdpSession {
            conn: self.conn.clone(),
            guid,
        })
    }
}

/// The state `wait_for_url` and `goto` wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadState {
    /// The navigation committed.
    Commit,
    /// `DOMContentLoaded` fired.
    DomContentLoaded,
    /// `load` fired (Playwright's default).
    Load,
    /// No network connections for 500 ms.
    NetworkIdle,
}

impl LoadState {
    fn as_str(self) -> &'static str {
        match self {
            LoadState::Commit => "commit",
            LoadState::DomContentLoaded => "domcontentloaded",
            LoadState::Load => "load",
            LoadState::NetworkIdle => "networkidle",
        }
    }
}

options! {
    /// `goto(...)` and `reload(...)`'s options.
    Goto {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `wait_until=`.
        wait_until: LoadState,
        /// `referer=` (`goto` only).
        referer: String,
    }
}

options! {
    /// `wait_for_url(...)`'s options.
    WaitForUrl {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `wait_until=`.
        wait_until: LoadState,
    }
}

/// What `wait_for_url` waits for: a glob, a regex, or a predicate of the URL.
#[derive(Clone)]
pub enum UrlMatch {
    /// A glob such as `**/login`.
    Glob(String),
    /// A regex searched in the URL.
    Regex(regex::Regex),
    /// A predicate of the URL.
    Predicate(Rc<dyn Fn(&str) -> bool>),
}

impl UrlMatch {
    /// A predicate of the URL, as Python's `lambda url: …`.
    pub fn predicate(predicate: impl Fn(&str) -> bool + 'static) -> Self {
        UrlMatch::Predicate(Rc::new(predicate))
    }

    fn matches(&self, url: &str) -> Result<bool> {
        match self {
            UrlMatch::Glob(glob) if glob.is_empty() => Ok(true),
            UrlMatch::Glob(glob) => {
                let pattern = glob_to_regex_pattern(glob).map_err(Error::new)?;
                let regex =
                    regex::Regex::new(&pattern).map_err(|error| Error::new(error.to_string()))?;
                Ok(regex.is_match(url))
            }
            UrlMatch::Regex(regex) => Ok(regex.is_match(url)),
            UrlMatch::Predicate(predicate) => Ok(url::Url::parse(url).is_ok() && predicate(url)),
        }
    }
}

impl From<&str> for UrlMatch {
    fn from(glob: &str) -> Self {
        UrlMatch::Glob(glob.to_string())
    }
}

impl From<regex::Regex> for UrlMatch {
    fn from(regex: regex::Regex) -> Self {
        UrlMatch::Regex(regex)
    }
}

/// The page events the battery listens to, by their Python names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// `"request"`.
    Request,
    /// `"response"`.
    Response,
    /// `"requestfailed"`.
    RequestFailed,
    /// `"requestfinished"`.
    RequestFinished,
    /// `"framenavigated"`.
    FrameNavigated,
    /// `"download"`.
    Download,
    /// `"close"`.
    Close,
}

impl EventKind {
    /// The Python event name.
    pub fn name(self) -> &'static str {
        match self {
            EventKind::Request => "request",
            EventKind::Response => "response",
            EventKind::RequestFailed => "requestfailed",
            EventKind::RequestFinished => "requestfinished",
            EventKind::FrameNavigated => "framenavigated",
            EventKind::Download => "download",
            EventKind::Close => "close",
        }
    }

    /// The kind with this Python event name.
    pub fn from_name(name: &str) -> Option<Self> {
        [
            EventKind::Request,
            EventKind::Response,
            EventKind::RequestFailed,
            EventKind::RequestFinished,
            EventKind::FrameNavigated,
            EventKind::Download,
            EventKind::Close,
        ]
        .into_iter()
        .find(|kind| kind.name() == name)
    }

    /// The page's protocol subscription the event needs, if any.
    fn subscription(self) -> Option<&'static str> {
        match self {
            EventKind::Request => Some("request"),
            EventKind::Response => Some("response"),
            EventKind::RequestFailed => Some("requestFailed"),
            EventKind::RequestFinished => Some("requestFinished"),
            _ => None,
        }
    }

    /// The protocol event behind it: on the context, the page or any frame.
    fn source(self) -> (Source, &'static str) {
        match self {
            EventKind::Request => (Source::Context, "request"),
            EventKind::Response => (Source::Context, "response"),
            EventKind::RequestFailed => (Source::Context, "requestFailed"),
            EventKind::RequestFinished => (Source::Context, "requestFinished"),
            EventKind::FrameNavigated => (Source::Frames, "navigated"),
            EventKind::Download => (Source::Page, "download"),
            EventKind::Close => (Source::Page, "close"),
        }
    }
}

#[derive(Clone, Copy)]
enum Source {
    Context,
    Page,
    Frames,
}

/// An event of a page.
#[derive(Clone, Debug)]
pub enum PageEvent {
    /// A request was issued.
    Request(Request),
    /// A response's status and headers arrived.
    Response(Response),
    /// A request failed (no response).
    RequestFailed(Request),
    /// A request's response body finished downloading.
    RequestFinished(Request),
    /// A frame of the page navigated.
    FrameNavigated(Frame),
    /// A download started.
    Download(Download),
    /// The page closed.
    Close,
}

impl PageEvent {
    /// The event's kind.
    pub fn kind(&self) -> EventKind {
        match self {
            PageEvent::Request(_) => EventKind::Request,
            PageEvent::Response(_) => EventKind::Response,
            PageEvent::RequestFailed(_) => EventKind::RequestFailed,
            PageEvent::RequestFinished(_) => EventKind::RequestFinished,
            PageEvent::FrameNavigated(_) => EventKind::FrameNavigated,
            PageEvent::Download(_) => EventKind::Download,
            PageEvent::Close => EventKind::Close,
        }
    }
}

/// A registered listener, for [`Page::remove_listener`].
#[derive(Debug, PartialEq, Eq)]
pub struct Listener {
    id: u64,
    kind: EventKind,
}

#[derive(Default)]
struct Timeouts {
    default: Cell<Option<f64>>,
    navigation: Cell<Option<f64>>,
}

struct PageInner {
    conn: Rc<Connection>,
    guid: String,
    main_frame: String,
    context: BrowserContext,
    timeouts: Timeouts,
    subscriptions: RefCell<HashMap<EventKind, usize>>,
}

/// A page (a tab).
#[derive(Clone)]
pub struct Page {
    inner: Rc<PageInner>,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<Page {}>", self.inner.guid)
    }
}

impl PartialEq for Page {
    fn eq(&self, other: &Self) -> bool {
        self.inner.guid == other.inner.guid
    }
}

impl Page {
    fn new(context: BrowserContext, guid: String) -> Result<Self> {
        let conn = context.conn.clone();
        let main_frame = conn
            .initializer(&guid)
            .and_then(|initializer| guid_of(initializer.get("mainFrame")))
            .ok_or_else(|| Error::new("The page has no main frame"))?;
        Ok(Self {
            inner: Rc::new(PageInner {
                conn,
                guid,
                main_frame,
                context,
                timeouts: Timeouts::default(),
                subscriptions: RefCell::new(HashMap::new()),
            }),
        })
    }

    pub(crate) fn conn(&self) -> &Rc<Connection> {
        &self.inner.conn
    }

    /// `TimeoutSettings.timeout`: the explicit timeout, else the page's default.
    pub(crate) fn timeout(&self, timeout: Option<f64>) -> f64 {
        timeout
            .or(self.inner.timeouts.default.get())
            .unwrap_or(DEFAULT_TIMEOUT)
    }

    fn navigation_timeout(&self, timeout: Option<f64>) -> f64 {
        timeout
            .or(self.inner.timeouts.navigation.get())
            .or(self.inner.timeouts.default.get())
            .unwrap_or(DEFAULT_TIMEOUT)
    }

    fn frame_call(&self, api: &str, method: &str, params: Value, timeout: f64) -> Result<Value> {
        self.inner
            .conn
            .call(&self.inner.main_frame, method, params, timeout)
            .map_err(|error| error.in_call(api))
    }

    fn page_call(&self, api: &str, method: &str, params: Value, timeout: f64) -> Result<Value> {
        self.inner
            .conn
            .call(&self.inner.guid, method, params, timeout)
            .map_err(|error| error.in_call(api))
    }

    /// `context`.
    pub fn context(&self) -> &BrowserContext {
        &self.inner.context
    }

    /// `main_frame`.
    pub fn main_frame(&self) -> Frame {
        Frame {
            conn: self.inner.conn.clone(),
            guid: self.inner.main_frame.clone(),
        }
    }

    /// `url`: the main frame's URL.
    pub fn url(&self) -> String {
        self.main_frame().url()
    }

    /// `set_default_timeout(ms)`: for actions, and navigations without their own.
    pub fn set_default_timeout(&self, timeout: f64) {
        self.inner.timeouts.default.set(Some(timeout));
    }

    /// `set_default_navigation_timeout(ms)`.
    pub fn set_default_navigation_timeout(&self, timeout: f64) {
        self.inner.timeouts.navigation.set(Some(timeout));
    }

    /// `goto(url)`: the main resource's response, `None` for `about:blank` or a hash change.
    ///
    /// # Errors
    /// `TimeoutError`, or the navigation's error (`net::ERR_…`).
    pub fn goto(&self, url: &str) -> Result<Option<Response>> {
        self.goto_with(url, Goto::default())
    }

    /// `goto(url, timeout=…, wait_until=…, referer=…)`.
    ///
    /// # Errors
    /// As [`Page::goto`].
    pub fn goto_with(&self, url: &str, options: Goto) -> Result<Option<Response>> {
        let params = json!({
            "url": url,
            "waitUntil": options.wait_until.unwrap_or(LoadState::Load).as_str(),
            "referer": options.referer,
        });
        let result = self.frame_call(
            "Page.goto",
            "goto",
            params,
            self.navigation_timeout(options.timeout),
        )?;
        Ok(guid_of(result.get("response"))
            .and_then(|guid| Response::from_guid(&self.inner.conn, &guid)))
    }

    /// `reload()`.
    ///
    /// # Errors
    /// As [`Page::goto`].
    pub fn reload(&self) -> Result<Option<Response>> {
        self.reload_with(Goto::default())
    }

    /// `reload(timeout=…, wait_until=…)`.
    ///
    /// # Errors
    /// As [`Page::goto`].
    pub fn reload_with(&self, options: Goto) -> Result<Option<Response>> {
        let params = json!({"waitUntil": options.wait_until.unwrap_or(LoadState::Load).as_str()});
        let result = self.page_call(
            "Page.reload",
            "reload",
            params,
            self.navigation_timeout(options.timeout),
        )?;
        Ok(guid_of(result.get("response"))
            .and_then(|guid| Response::from_guid(&self.inner.conn, &guid)))
    }

    /// `set_content(html)`.
    ///
    /// # Errors
    /// `TimeoutError` when the page does not load in time.
    pub fn set_content(&self, html: &str) -> Result<()> {
        let params = json!({"html": html, "waitUntil": "load"});
        self.frame_call(
            "Page.set_content",
            "setContent",
            params,
            self.navigation_timeout(None),
        )
        .map(drop)
    }

    /// `title()`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn title(&self) -> Result<String> {
        let result = self.frame_call("Page.title", "title", json!({}), NO_TIMEOUT)?;
        Ok(result
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    /// `set_viewport_size({"width": …, "height": …})`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn set_viewport_size(&self, viewport: Viewport) -> Result<()> {
        let params = json!({"viewportSize": {"width": viewport.width, "height": viewport.height}});
        self.page_call(
            "Page.set_viewport_size",
            "setViewportSize",
            params,
            NO_TIMEOUT,
        )
        .map(drop)
    }

    /// `evaluate(expression)`: the page function's result as JSON (see
    /// [`parse_serialized_value`](super::protocol::parse_serialized_value)).
    ///
    /// # Errors
    /// The page function's error.
    pub fn evaluate(&self, expression: &str) -> Result<Value> {
        self.evaluate_inner(expression, None)
    }

    /// `evaluate(expression, arg)`.
    ///
    /// # Errors
    /// As [`Page::evaluate`].
    pub fn evaluate_with(&self, expression: &str, arg: impl Into<Arg>) -> Result<Value> {
        self.evaluate_inner(expression, Some(arg.into()))
    }

    fn evaluate_inner(&self, expression: &str, arg: Option<Arg>) -> Result<Value> {
        let params = json!({"expression": expression, "arg": serialize_argument(arg.as_ref())});
        let result = self.frame_call("Page.evaluate", "evaluateExpression", params, NO_TIMEOUT)?;
        parse_serialized_value(result.get("value").unwrap_or(&Value::Null))
            .map_err(|message| Error::new(message).in_call("Page.evaluate"))
    }

    /// `wait_for_function(expression, arg=…, timeout=…)`: until the page
    /// function returns a truthy value, which comes back as a handle.
    ///
    /// # Errors
    /// `TimeoutError`, or the page function's error.
    pub fn wait_for_function(
        &self,
        expression: &str,
        arg: Option<Arg>,
        options: Wait,
    ) -> Result<JsHandle> {
        let params = json!({"expression": expression, "arg": serialize_argument(arg.as_ref())});
        let result = self.frame_call(
            "Page.wait_for_function",
            "waitForFunction",
            params,
            self.timeout(options.timeout),
        )?;
        Ok(JsHandle {
            conn: self.inner.conn.clone(),
            guid: guid_of(result.get("handle")).unwrap_or_default(),
        })
    }

    /// `wait_for_timeout(ms)`: waits on the server, so events keep flowing.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn wait_for_timeout(&self, timeout: f64) -> Result<()> {
        self.frame_call(
            "Page.wait_for_timeout",
            "waitForTimeout",
            json!({"waitTimeout": timeout}),
            NO_TIMEOUT,
        )
        .map(drop)
    }

    /// `screenshot(path=…, mask=…, mask_color=…, full_page=…, clip=…, …)`.
    ///
    /// # Errors
    /// `TimeoutError`, or when the path's type is not an image type.
    pub fn screenshot(&self, options: Screenshot) -> Result<Vec<u8>> {
        let params = options
            .params(true)
            .map_err(|error| error.in_call("Page.screenshot"))?;
        let result = self.page_call(
            "Page.screenshot",
            "screenshot",
            params,
            self.timeout(options.timeout),
        )?;
        options
            .finish(&result)
            .map_err(|error| error.in_call("Page.screenshot"))
    }

    /// `locator(selector)`.
    pub fn locator(&self, selector: &str) -> Locator {
        self.locator_with(selector, Filter::default())
    }

    /// `locator(selector, has_text=…, has=…, …)`.
    pub fn locator_with(&self, selector: &str, filter: Filter) -> Locator {
        Locator::new(
            self.clone(),
            self.inner.main_frame.clone(),
            selector.to_string(),
            &filter,
        )
    }

    /// `get_by_role(role, name=…, exact=…, …)`.
    pub fn get_by_role(&self, role: &str, options: &RoleOptions) -> Locator {
        self.locator(&get_by_role_selector(role, options))
    }

    /// `get_by_text(text, exact=…)`.
    pub fn get_by_text(&self, text: impl Into<TextMatch>, exact: bool) -> Locator {
        self.locator(&get_by_text_selector(&text.into(), Some(exact)))
    }

    /// `get_by_label(text, exact=…)`.
    pub fn get_by_label(&self, text: impl Into<TextMatch>, exact: bool) -> Locator {
        self.locator(&get_by_label_selector(&text.into(), Some(exact)))
    }

    /// `keyboard`.
    pub fn keyboard(&self) -> Keyboard {
        Keyboard { page: self.clone() }
    }

    /// `mouse`.
    pub fn mouse(&self) -> Mouse {
        Mouse { page: self.clone() }
    }

    /// `request`: the context's API request context.
    pub fn request(&self) -> ApiRequestContext {
        self.inner.context.request()
    }

    /// `close()`: closes the page (its context stays).
    ///
    /// # Errors
    /// When the server fails to close it.
    pub fn close(&self) -> Result<()> {
        match self.page_call("Page.close", "close", json!({}), NO_TIMEOUT) {
            Err(error) if !error.is_target_closed() => Err(error),
            _ => Ok(()),
        }
    }

    /// `on(event, handler)`: calls `handler` for each event of this kind until
    /// [`Page::remove_listener`]. The handler runs while the driver reads the
    /// socket (inside another call); it should record what it needs and leave
    /// further driver calls (a response's `body()`) for later.
    ///
    /// # Errors
    /// When the page cannot be subscribed to network events.
    pub fn on(
        &self,
        kind: EventKind,
        handler: impl FnMut(&PageEvent) + 'static,
    ) -> Result<Listener> {
        let id = self.add_raw_listener(kind, handler)?;
        Ok(Listener { id, kind })
    }

    /// `remove_listener(event, handler)`.
    ///
    /// # Errors
    /// When the page cannot be unsubscribed.
    pub fn remove_listener(&self, listener: &Listener) -> Result<()> {
        self.remove_raw_listener(listener.kind, listener.id)
    }

    fn add_raw_listener(
        &self,
        kind: EventKind,
        mut handler: impl FnMut(&PageEvent) + 'static,
    ) -> Result<u64> {
        if let Some(subscription) = kind.subscription() {
            let first = {
                let mut counts = self.inner.subscriptions.borrow_mut();
                let count = counts.entry(kind).or_insert(0);
                *count += 1;
                *count == 1
            };
            if first {
                self.page_call(
                    "Page.on",
                    "updateSubscription",
                    json!({"event": subscription, "enabled": true}),
                    NO_TIMEOUT,
                )?;
            }
        }
        let (source, method) = kind.source();
        let weak: Weak<Connection> = Rc::downgrade(&self.inner.conn);
        let page = self.inner.guid.clone();
        let raw: Handler = Rc::new(RefCell::new(move |guid: &str, params: &Value| {
            let Some(conn) = weak.upgrade() else {
                return;
            };
            if let Some(event) = page_event(&conn, kind, &page, guid, params) {
                handler(&event);
            }
        }));
        let guid = match source {
            Source::Context => Some(self.inner.context.guid.as_str()),
            Source::Page => Some(self.inner.guid.as_str()),
            Source::Frames => None,
        };
        Ok(self.inner.conn.add_listener(guid, method, raw))
    }

    fn remove_raw_listener(&self, kind: EventKind, id: u64) -> Result<()> {
        self.inner.conn.remove_listener(id);
        if let Some(subscription) = kind.subscription() {
            let last = {
                let mut counts = self.inner.subscriptions.borrow_mut();
                let count = counts.entry(kind).or_insert(1);
                *count = count.saturating_sub(1);
                *count == 0
            };
            if last && self.inner.conn.closed_error().is_none() {
                let _ = self.page_call(
                    "Page.remove_listener",
                    "updateSubscription",
                    json!({"event": subscription, "enabled": false}),
                    NO_TIMEOUT,
                );
            }
        }
        Ok(())
    }

    /// `with page.expect_event(event, predicate, timeout) as info: action()`:
    /// runs `action` and returns the first event of this kind, from the
    /// moment this is called, that `predicate` accepts.
    ///
    /// # Errors
    /// The action's error; `TimeoutError` (`… while waiting for event "…"`)
    /// when no such event comes in time; `TargetClosedError` when the page closes.
    pub fn expect_event<E: From<Error>>(
        &self,
        kind: EventKind,
        predicate: impl Fn(&PageEvent) -> bool + 'static,
        timeout: Option<f64>,
        action: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<PageEvent, E> {
        let log = vec![format!("waiting for event \"{}\"", kind.name())];
        self.wait_for_event("Page.expect_event", kind, predicate, timeout, log, action)
    }

    /// `with page.expect_response(predicate, timeout) as info: action()`.
    ///
    /// # Errors
    /// As [`Page::expect_event`].
    pub fn expect_response<E: From<Error>>(
        &self,
        predicate: impl Fn(&Response) -> bool + 'static,
        timeout: Option<f64>,
        action: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<Response, E> {
        let event = self.wait_for_event(
            "Page.expect_response",
            EventKind::Response,
            move |event| matches!(event, PageEvent::Response(response) if predicate(response)),
            timeout,
            Vec::new(),
            action,
        )?;
        match event {
            PageEvent::Response(response) => Ok(response),
            _ => Err(Error::new("Unexpected event").into()),
        }
    }

    /// `with page.expect_download(timeout=…) as info: action()`.
    ///
    /// # Errors
    /// As [`Page::expect_event`].
    pub fn expect_download<E: From<Error>>(
        &self,
        timeout: Option<f64>,
        action: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<Download, E> {
        let log = vec!["waiting for event \"download\"".to_string()];
        let event = self.wait_for_event(
            "Page.expect_download",
            EventKind::Download,
            |_| true,
            timeout,
            log,
            action,
        )?;
        match event {
            PageEvent::Download(download) => Ok(download),
            _ => Err(Error::new("Unexpected event").into()),
        }
    }

    fn wait_for_event<E: From<Error>>(
        &self,
        api: &str,
        kind: EventKind,
        predicate: impl Fn(&PageEvent) -> bool + 'static,
        timeout: Option<f64>,
        log: Vec<String>,
        action: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<PageEvent, E> {
        let timeout = self.timeout(timeout);
        let deadline = Some(deadline_of(timeout, self.inner.conn.unanswered_limit()));
        let found: Rc<RefCell<Option<PageEvent>>> = Rc::new(RefCell::new(None));
        let closed = Rc::new(Cell::new(false));
        let sink = found.clone();
        let listener = self
            .add_raw_listener(kind, move |event| {
                if sink.borrow().is_none() && predicate(event) {
                    *sink.borrow_mut() = Some(event.clone());
                }
            })
            .map_err(|error| error.in_call(api))?;
        let close_listener = if kind == EventKind::Close {
            None
        } else {
            let flag = closed.clone();
            Some(
                self.add_raw_listener(EventKind::Close, move |_| flag.set(true))
                    .map_err(|error| error.in_call(api))?,
            )
        };
        let outcome = action().and_then(|()| {
            let waited = self.inner.conn.wait_until(deadline, || {
                if let Some(event) = found.borrow_mut().take() {
                    return Some(Ok(event));
                }
                closed.get().then(|| Err(Error::target_closed(None)))
            });
            match waited {
                Ok(Some(Ok(event))) => Ok(event),
                Ok(Some(Err(error))) | Err(error) => Err(E::from(error.in_call(api))),
                Ok(None) => Err(E::from(
                    Error::timeout(format!(
                        "{} while waiting for event \"{}\"{}",
                        exceeded(timeout, self.inner.conn.unanswered_limit()),
                        kind.name(),
                        format_log_recording(&log)
                    ))
                    .in_call(api),
                )),
            }
        });
        let _ = self.remove_raw_listener(kind, listener);
        if let Some(id) = close_listener {
            let _ = self.remove_raw_listener(EventKind::Close, id);
        }
        outcome
    }

    /// `wait_for_url(url)`: until the main frame is at a matching URL and loaded.
    ///
    /// # Errors
    /// `TimeoutError: Page.wait_for_url: Timeout …ms exceeded.` with the
    /// navigations seen (their addresses without query or fragment).
    pub fn wait_for_url(&self, url: impl Into<UrlMatch>) -> Result<()> {
        self.wait_for_url_with(url, WaitForUrl::default())
    }

    /// `wait_for_url(url, timeout=…, wait_until=…)`.
    ///
    /// # Errors
    /// As [`Page::wait_for_url`].
    pub fn wait_for_url_with(&self, url: impl Into<UrlMatch>, options: WaitForUrl) -> Result<()> {
        let api = "Page.wait_for_url";
        let url = url.into();
        let state = options.wait_until.unwrap_or(LoadState::Load).as_str();
        let timeout = self.navigation_timeout(options.timeout);
        let mut waiter = Waiter::new(self, timeout)?;
        let result = (|| {
            if url.matches(&self.url())? {
                return waiter.load_state(state);
            }
            let to = match &url {
                UrlMatch::Glob(glob) => format!(" to \"{glob}\""),
                _ => String::new(),
            };
            waiter.log(format!("waiting for navigation{to} until \"{state}\""));
            loop {
                let (navigated, error) = waiter.next_navigation()?;
                if let Some(error) = error {
                    return Err(Error::new(format!(
                        "{error}{}",
                        format_log_recording(&waiter.logs)
                    )));
                }
                waiter.log(format!(
                    "  navigated to \"{}\"",
                    url_without_query(&navigated)
                ));
                if url.matches(&navigated)? {
                    break;
                }
            }
            waiter.load_state(state)
        })();
        waiter.dispose();
        result.map_err(|error| error.in_call(api))
    }
}

/// The page event for a protocol event, or `None` when it is not this page's.
fn page_event(
    conn: &Rc<Connection>,
    kind: EventKind,
    page: &str,
    guid: &str,
    params: &Value,
) -> Option<PageEvent> {
    let of_page = || guid_of(params.get("page")).as_deref() == Some(page);
    match kind {
        EventKind::Request if of_page() => Some(PageEvent::Request(Request::from_guid(
            conn,
            &guid_of(params.get("request"))?,
        )?)),
        EventKind::Response if of_page() => Some(PageEvent::Response(Response::from_guid(
            conn,
            &guid_of(params.get("response"))?,
        )?)),
        EventKind::RequestFailed if of_page() => {
            let mut request = Request::from_guid(conn, &guid_of(params.get("request"))?)?;
            request.failure = params
                .get("failureText")
                .and_then(Value::as_str)
                .map(String::from);
            Some(PageEvent::RequestFailed(request))
        }
        EventKind::RequestFinished if of_page() => Some(PageEvent::RequestFinished(
            Request::from_guid(conn, &guid_of(params.get("request"))?)?,
        )),
        EventKind::FrameNavigated => {
            let is_frame = conn.kind(guid).as_deref() == Some("Frame");
            let failed = params.get("error").is_some_and(|error| !error.is_null());
            (is_frame && !failed && conn.is_under(guid, page)).then(|| {
                PageEvent::FrameNavigated(Frame {
                    conn: conn.clone(),
                    guid: guid.to_string(),
                })
            })
        }
        EventKind::Download => Some(PageEvent::Download(Download {
            conn: conn.clone(),
            url: params
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            suggested_filename: params
                .get("suggestedFilename")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            artifact: guid_of(params.get("artifact")).unwrap_or_default(),
        })),
        EventKind::Close => Some(PageEvent::Close),
        _ => None,
    }
}

/// A main-frame navigation: the URL, and the error of one that failed.
type Navigation = (String, Option<String>);

/// The client-side waiter of navigations and load states (`waiter.py`): the
/// main frame's events, the page's closing, a deadline and a log.
struct Waiter<'a> {
    page: &'a Page,
    timeout: f64,
    deadline: Option<Instant>,
    logs: Vec<String>,
    navigations: Rc<RefCell<Vec<Navigation>>>,
    states: Rc<RefCell<Vec<String>>>,
    closed: Rc<Cell<bool>>,
    listeners: Vec<u64>,
}

impl<'a> Waiter<'a> {
    fn new(page: &'a Page, timeout: f64) -> Result<Self> {
        let conn = &page.inner.conn;
        let navigations = Rc::new(RefCell::new(Vec::new()));
        let states = Rc::new(RefCell::new(Vec::new()));
        let closed = Rc::new(Cell::new(false));
        let frame = page.inner.main_frame.as_str();
        let sink = navigations.clone();
        let navigated: Handler = Rc::new(RefCell::new(move |_: &str, params: &Value| {
            let url = params
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let error = params
                .get("error")
                .and_then(Value::as_str)
                .map(String::from);
            sink.borrow_mut().push((url, error));
        }));
        let sink = states.clone();
        let loadstate: Handler = Rc::new(RefCell::new(move |_: &str, params: &Value| {
            if let Some(added) = params.get("add").and_then(Value::as_str) {
                sink.borrow_mut().push(added.to_string());
            }
        }));
        let flag = closed.clone();
        let close: Handler = Rc::new(RefCell::new(move |_: &str, _: &Value| flag.set(true)));
        let listeners = vec![
            conn.add_listener(Some(frame), "navigated", navigated),
            conn.add_listener(Some(frame), "loadstate", loadstate),
            conn.add_listener(Some(&page.inner.guid), "close", close),
        ];
        Ok(Self {
            page,
            timeout,
            deadline: Some(deadline_of(timeout, conn.unanswered_limit())),
            logs: Vec::new(),
            navigations,
            states,
            closed,
            listeners,
        })
    }

    fn log(&mut self, line: String) {
        self.logs.push(line);
    }

    fn timed_out(&self) -> Error {
        Error::timeout(format!(
            "{}.{}",
            exceeded(self.timeout, self.page.inner.conn.unanswered_limit()),
            format_log_recording(&self.logs)
        ))
    }

    fn next_navigation(&mut self) -> Result<(String, Option<String>)> {
        let navigations = self.navigations.clone();
        let closed = self.closed.clone();
        let found = self.page.inner.conn.wait_until(self.deadline, || {
            if closed.get() {
                return Some(None);
            }
            let mut queue = navigations.borrow_mut();
            (!queue.is_empty()).then(|| Some(queue.remove(0)))
        })?;
        match found {
            Some(Some(navigation)) => Ok(navigation),
            Some(None) => Err(Error::target_closed(None)),
            None => Err(self.timed_out()),
        }
    }

    /// `wait_for_load_state(state)` within the same deadline and log.
    fn load_state(&mut self, state: &str) -> Result<()> {
        let loaded = self
            .page
            .main_frame()
            .load_states()
            .iter()
            .any(|existing| existing == state);
        if loaded {
            self.log(format!("  not waiting, \"{state}\" event already fired"));
            return Ok(());
        }
        self.states.borrow_mut().clear();
        loop {
            let states = self.states.clone();
            let closed = self.closed.clone();
            let found = self.page.inner.conn.wait_until(self.deadline, || {
                if closed.get() {
                    return Some(None);
                }
                let mut queue = states.borrow_mut();
                (!queue.is_empty()).then(|| Some(queue.remove(0)))
            })?;
            match found {
                Some(Some(fired)) => {
                    self.log(format!("  \"{fired}\" event fired"));
                    if fired == state {
                        return Ok(());
                    }
                }
                Some(None) => return Err(Error::target_closed(None)),
                None => return Err(self.timed_out()),
            }
        }
    }

    fn dispose(&self) {
        for id in &self.listeners {
            self.page.inner.conn.remove_listener(*id);
        }
    }
}

/// A frame of a page.
#[derive(Clone)]
pub struct Frame {
    conn: Rc<Connection>,
    guid: String,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<Frame {}>", self.guid)
    }
}

impl PartialEq for Frame {
    fn eq(&self, other: &Self) -> bool {
        self.guid == other.guid
    }
}

impl Frame {
    /// `url`, as of the last navigation the client heard of.
    pub fn url(&self) -> String {
        self.conn
            .initializer(&self.guid)
            .and_then(|initializer| {
                initializer
                    .get("url")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_default()
    }

    /// `name`.
    pub fn name(&self) -> String {
        self.conn
            .initializer(&self.guid)
            .and_then(|initializer| {
                initializer
                    .get("name")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_default()
    }

    fn load_states(&self) -> Vec<String> {
        self.conn
            .initializer(&self.guid)
            .and_then(|initializer| {
                initializer
                    .get("loadStates")
                    .and_then(Value::as_array)
                    .cloned()
            })
            .map(|states| {
                states
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The keyboard of a page.
pub struct Keyboard {
    page: Page,
}

impl Keyboard {
    /// `press(key)`: `Escape`, `PrintScreen`, `Control+A`…
    ///
    /// # Errors
    /// When the page is gone or the key is unknown.
    pub fn press(&self, key: &str) -> Result<()> {
        self.page
            .page_call(
                "Keyboard.press",
                "keyboardPress",
                json!({"key": key}),
                NO_TIMEOUT,
            )
            .map(drop)
    }

    /// `type(text)`: types into whatever has focus.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn type_text(&self, text: &str) -> Result<()> {
        self.page
            .page_call(
                "Keyboard.type",
                "keyboardType",
                json!({"text": text}),
                NO_TIMEOUT,
            )
            .map(drop)
    }
}

/// The mouse of a page.
pub struct Mouse {
    page: Page,
}

impl Mouse {
    /// `move(x, y)`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn move_to(&self, x: f64, y: f64) -> Result<()> {
        self.page
            .page_call(
                "Mouse.move",
                "mouseMove",
                json!({"x": x, "y": y}),
                NO_TIMEOUT,
            )
            .map(drop)
    }

    /// `wheel(delta_x, delta_y)`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn wheel(&self, delta_x: f64, delta_y: f64) -> Result<()> {
        self.page
            .page_call(
                "Mouse.wheel",
                "mouseWheel",
                json!({"deltaX": delta_x, "deltaY": delta_y}),
                NO_TIMEOUT,
            )
            .map(drop)
    }
}

/// Lower-cased header names, with repeated headers joined (`RawHeaders.headers()`).
fn header_map(headers: Option<&Value>) -> IndexMap<String, String> {
    let mut map: IndexMap<String, Vec<String>> = IndexMap::new();
    for header in headers.and_then(Value::as_array).into_iter().flatten() {
        let name = header
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase();
        let value = header
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        map.entry(name).or_default().push(value);
    }
    map.into_iter()
        .map(|(name, values)| {
            let joined = values.join(if name == "set-cookie" { "\n" } else { ", " });
            (name, joined)
        })
        .collect()
}

fn decode_base64(text: Option<&str>) -> Result<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text.unwrap_or_default())
        .map_err(|error| Error::new(format!("Malformed binary: {error}")))
}

/// A network request.
#[derive(Clone)]
pub struct Request {
    guid: String,
    init: Rc<Value>,
    failure: Option<String>,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "<Request {} {}>",
            self.method(),
            url_without_query(&self.url())
        )
    }
}

impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        self.guid == other.guid
    }
}

impl Request {
    fn from_guid(conn: &Connection, guid: &str) -> Option<Self> {
        Some(Self {
            guid: guid.to_string(),
            init: Rc::new(conn.initializer(guid)?),
            failure: None,
        })
    }

    fn text(&self, name: &str) -> String {
        self.init
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// `url`.
    pub fn url(&self) -> String {
        self.text("url")
    }

    /// `method`.
    pub fn method(&self) -> String {
        self.text("method")
    }

    /// `resource_type`: `document`, `fetch`, `xhr`, `script`…
    pub fn resource_type(&self) -> String {
        self.text("resourceType")
    }

    /// `headers`: the provisional request headers, names lower-cased.
    pub fn headers(&self) -> IndexMap<String, String> {
        header_map(self.init.get("headers"))
    }

    /// `post_data_buffer`.
    pub fn post_data_buffer(&self) -> Option<Vec<u8>> {
        let data = self.init.get("postData")?.as_str()?;
        decode_base64(Some(data)).ok()
    }

    /// `post_data`: the body as text (invalid UTF-8 replaced).
    pub fn post_data(&self) -> Option<String> {
        self.post_data_buffer()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// `post_data_json`: a form-encoded body as an object, else the body as
    /// JSON; `None` without a body or when it is not JSON.
    pub fn post_data_json(&self) -> Option<Value> {
        let data = self.post_data().filter(|data| !data.is_empty())?;
        let form = self
            .headers()
            .get("content-type")
            .is_some_and(|kind| kind.contains("application/x-www-form-urlencoded"));
        if form {
            let entries: serde_json::Map<String, Value> =
                url::form_urlencoded::parse(data.as_bytes())
                    .map(|(key, value)| (key.into_owned(), Value::String(value.into_owned())))
                    .collect();
            return Some(Value::Object(entries));
        }
        serde_json::from_str(&data).ok()
    }

    /// `failure`: why the request failed, for a `requestfailed` event.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }
}

/// A network response.
#[derive(Clone)]
pub struct Response {
    conn: Rc<Connection>,
    guid: String,
    init: Rc<Value>,
    request: Request,
}

impl std::fmt::Debug for Response {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "<Response {} {}>",
            self.status(),
            url_without_query(&self.url())
        )
    }
}

impl PartialEq for Response {
    fn eq(&self, other: &Self) -> bool {
        self.guid == other.guid
    }
}

impl Response {
    fn from_guid(conn: &Rc<Connection>, guid: &str) -> Option<Self> {
        let init = conn.initializer(guid)?;
        let request = Request::from_guid(conn, &guid_of(init.get("request"))?)?;
        Some(Self {
            conn: conn.clone(),
            guid: guid.to_string(),
            init: Rc::new(init),
            request,
        })
    }

    /// `url`.
    pub fn url(&self) -> String {
        self.init
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// `status`.
    pub fn status(&self) -> u16 {
        self.init
            .get("status")
            .and_then(Value::as_u64)
            .unwrap_or_default() as u16
    }

    /// `status_text`.
    pub fn status_text(&self) -> String {
        self.init
            .get("statusText")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// `ok`: a 2xx status (or 0, for a non-HTTP response).
    pub fn ok(&self) -> bool {
        let status = self.status();
        status == 0 || (200..=299).contains(&status)
    }

    /// `headers`: the provisional response headers, names lower-cased.
    pub fn headers(&self) -> IndexMap<String, String> {
        header_map(self.init.get("headers"))
    }

    /// `request`.
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// `body()`.
    ///
    /// # Errors
    /// When the body is gone (a redirect, or the page navigated away).
    pub fn body(&self) -> Result<Vec<u8>> {
        let result = self
            .conn
            .call(&self.guid, "body", json!({}), NO_TIMEOUT)
            .map_err(|error| error.in_call("Response.body"))?;
        decode_base64(result.get("binary").and_then(Value::as_str))
    }

    /// `text()`.
    ///
    /// # Errors
    /// As [`Response::body`].
    pub fn text(&self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.body()?).into_owned())
    }

    /// `json()`.
    ///
    /// # Errors
    /// As [`Response::body`], or when the body is not JSON.
    pub fn json(&self) -> Result<Value> {
        serde_json::from_str(&self.text()?).map_err(|error| Error::new(error.to_string()))
    }
}

/// A download.
#[derive(Clone)]
pub struct Download {
    conn: Rc<Connection>,
    url: String,
    suggested_filename: String,
    artifact: String,
}

impl std::fmt::Debug for Download {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<Download {}>", self.suggested_filename)
    }
}

impl Download {
    /// `url`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// `suggested_filename`.
    pub fn suggested_filename(&self) -> &str {
        &self.suggested_filename
    }

    /// `save_as(path)`: streams the file from the server, as the Python
    /// client does over a remote connection.
    ///
    /// # Errors
    /// When the download failed or the file cannot be written.
    pub fn save_as(&self, path: &Path) -> Result<()> {
        let api = "Download.save_as";
        let result = self
            .conn
            .call(&self.artifact, "saveAsStream", json!({}), NO_TIMEOUT)
            .map_err(|error| error.in_call(api))?;
        let stream = guid_of(result.get("stream"))
            .ok_or_else(|| Error::new("No stream in the answer").in_call(api))?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| Error::new(format!("{}: {error}", parent.display())))?;
        }
        let mut bytes = Vec::new();
        loop {
            let chunk = self
                .conn
                .call(&stream, "read", json!({"size": 1024 * 1024}), NO_TIMEOUT)
                .map_err(|error| error.in_call(api))?;
            let chunk = decode_base64(chunk.get("binary").and_then(Value::as_str))?;
            if chunk.is_empty() {
                break;
            }
            bytes.extend(chunk);
        }
        let _ = self.conn.call(&stream, "close", json!({}), NO_TIMEOUT);
        std::fs::write(path, bytes)
            .map_err(|error| Error::new(format!("{}: {error}", path.display())))
    }
}

/// A handle to a page object (`wait_for_function`'s result).
#[derive(Clone)]
pub struct JsHandle {
    conn: Rc<Connection>,
    guid: String,
}

impl JsHandle {
    /// `dispose()`.
    ///
    /// # Errors
    /// When the server fails to release it; a page already gone released it.
    pub fn dispose(&self) -> Result<()> {
        dispose(&self.conn, &self.guid)
    }
}

impl From<&JsHandle> for Arg {
    fn from(handle: &JsHandle) -> Self {
        Arg::Handle(handle.guid.clone())
    }
}

fn dispose(conn: &Connection, guid: &str) -> Result<()> {
    match conn.call(guid, "dispose", json!({}), NO_TIMEOUT) {
        Err(error) if !error.is_target_closed() => Err(error.in_call("JSHandle.dispose")),
        _ => Ok(()),
    }
}

/// A handle to an element (`locator.element_handle()`), to pass as an
/// `evaluate` or `wait_for_function` argument.
#[derive(Clone)]
pub struct ElementHandle {
    conn: Rc<Connection>,
    guid: String,
}

impl std::fmt::Debug for ElementHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<ElementHandle {}>", self.guid)
    }
}

impl ElementHandle {
    pub(crate) fn new(conn: Rc<Connection>, guid: String) -> Self {
        Self { conn, guid }
    }

    pub(crate) fn raw_call(&self, method: &str, params: Value, timeout: f64) -> Result<Value> {
        self.conn.call(&self.guid, method, params, timeout)
    }

    pub(crate) fn evaluate_raw(&self, expression: &str, arg: Option<&Arg>) -> Result<Value> {
        let params = json!({"expression": expression, "arg": serialize_argument(arg)});
        let result = self.raw_call("evaluateExpression", params, NO_TIMEOUT)?;
        parse_serialized_value(result.get("value").unwrap_or(&Value::Null)).map_err(Error::new)
    }

    /// `evaluate(expression)` with the element as the function's argument.
    ///
    /// # Errors
    /// The page function's error.
    pub fn evaluate(&self, expression: &str) -> Result<Value> {
        self.evaluate_raw(expression, None)
            .map_err(|error| error.in_call("ElementHandle.evaluate"))
    }

    /// `dispose()`.
    ///
    /// # Errors
    /// When the server fails to release it.
    pub fn dispose(&self) -> Result<()> {
        dispose(&self.conn, &self.guid)
    }
}

impl From<&ElementHandle> for Arg {
    fn from(handle: &ElementHandle) -> Self {
        Arg::Handle(handle.guid.clone())
    }
}

/// A context's API request context: HTTP requests with the context's cookies.
#[derive(Clone)]
pub struct ApiRequestContext {
    conn: Rc<Connection>,
    guid: String,
}

impl ApiRequestContext {
    /// `get(url)`.
    ///
    /// # Errors
    /// When the request fails (no HTTP answer) or times out.
    pub fn get(&self, url: &str) -> Result<ApiResponse> {
        let params = json!({"url": url, "method": "GET"});
        let result = self
            .conn
            .call(&self.guid, "fetch", params, DEFAULT_TIMEOUT)
            .map_err(|error| error.in_call("APIRequestContext.get"))?;
        let response = result.get("response").cloned().unwrap_or_default();
        Ok(ApiResponse {
            conn: self.conn.clone(),
            context: self.guid.clone(),
            init: response,
        })
    }
}

/// An API request's response.
#[derive(Clone)]
pub struct ApiResponse {
    conn: Rc<Connection>,
    context: String,
    init: Value,
}

impl ApiResponse {
    /// `url`.
    pub fn url(&self) -> String {
        self.init
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// `status`.
    pub fn status(&self) -> u16 {
        self.init
            .get("status")
            .and_then(Value::as_u64)
            .unwrap_or_default() as u16
    }

    /// `ok`.
    pub fn ok(&self) -> bool {
        (200..=299).contains(&self.status())
    }

    /// `headers`.
    pub fn headers(&self) -> IndexMap<String, String> {
        header_map(self.init.get("headers"))
    }

    /// `body()`.
    ///
    /// # Errors
    /// `Response has been disposed` when the context closed.
    pub fn body(&self) -> Result<Vec<u8>> {
        let fetch_uid = self
            .init
            .get("fetchUid")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let result = self
            .conn
            .call(
                &self.context,
                "fetchResponseBody",
                json!({"fetchUid": fetch_uid}),
                NO_TIMEOUT,
            )
            .map_err(|error| {
                if error.is_target_closed() {
                    Error::new("Response has been disposed").in_call("APIResponse.body")
                } else {
                    error.in_call("APIResponse.body")
                }
            })?;
        match result.get("binary").and_then(Value::as_str) {
            Some(binary) => decode_base64(Some(binary)),
            None => Err(Error::new("Response has been disposed").in_call("APIResponse.body")),
        }
    }

    /// `text()`.
    ///
    /// # Errors
    /// As [`ApiResponse::body`].
    pub fn text(&self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.body()?).into_owned())
    }
}

/// A Chrome DevTools Protocol session.
#[derive(Clone)]
pub struct CdpSession {
    conn: Rc<Connection>,
    guid: String,
}

impl CdpSession {
    /// `send(method, params)`: the CDP command's result.
    ///
    /// # Errors
    /// The command's error.
    pub fn send(&self, method: &str, params: Value) -> Result<Value> {
        let result = self
            .conn
            .call(
                &self.guid,
                "send",
                json!({"method": method, "params": params}),
                NO_TIMEOUT,
            )
            .map_err(|error| error.in_call("CDPSession.send"))?;
        Ok(result.get("result").cloned().unwrap_or(Value::Null))
    }

    /// `detach()`.
    ///
    /// # Errors
    /// When the session is already gone.
    pub fn detach(&self) -> Result<()> {
        self.conn
            .call(&self.guid, "detach", json!({}), NO_TIMEOUT)
            .map(drop)
            .map_err(|error| error.in_call("CDPSession.detach"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review 10.1 #9: a timeout-0 wait said "Timeout 0ms exceeded".
    #[test]
    fn a_wait_without_a_timeout_names_the_limit_it_ran_into() {
        let limit = Duration::from_secs(600);
        assert_eq!(exceeded(30_000.0, limit), "Timeout 30000ms exceeded");
        assert!(
            exceeded(0.0, limit).contains("600 s limit"),
            "{}",
            exceeded(0.0, limit)
        );
    }

    /// Review round 4: a timeout-0 wait had no deadline of its own, so each of
    /// its steps started the unanswered-call limit again and a wait of many
    /// navigations was never bounded. Its deadline is now the limit from its start.
    #[test]
    fn a_wait_without_a_timeout_has_one_deadline_the_limit_from_its_start() {
        let limit = Duration::from_secs(600);
        let start = Instant::now();
        let deadline = deadline_of(0.0, limit);
        assert!(deadline >= start + limit && deadline <= Instant::now() + limit);
        let deadline = deadline_of(30_000.0, limit);
        assert!(deadline <= Instant::now() + Duration::from_secs(30));
    }
}
