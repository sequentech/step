// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The keywords that drive the administrator's page, ported from
//! `AdminPortal.py` onto the Rust Playwright driver ([`crate::browser`]).
//!
//! Each case signs in at the portal's root with a fresh browser context, then
//! reaches the data form of a record of its own election event the way an
//! administrator does: the sidebar's event search and tree ([`follow_tree`]),
//! the record's tabs, or the Settings menu entry ([`go`]). It changes settings
//! through the form's own controls, saves, leaves the form and opens it again
//! through the same navigation, and reads the controls. After sign-in the page
//! is never loaded by address.
//!
//! What a keyword reads from the stack (record ids, the event's name, the
//! tenant) comes through [`Case`], so the page logic runs against a fixture
//! page with a fake case too.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value as Json};

use super::framing;
use super::{
    admin_origin, area_edit, autocomplete_chips, autocomplete_input, awaits_event_redirect,
    bound_input, bound_radio, case, check_zone, control_kind, describe_page, edited_control,
    is_event_list, is_event_page, labelled_radio, listbox_option, local_minutes, lookup,
    no_attribute, on_admin_portal, on_route, path_of, permission_refusal, quote, reads_record,
    redact, same_json, save_permission, select_box, select_option, switch_label, switch_state,
    tree_levels, tree_link, writes_record, zone_city, AdminPortal, CodeStep, ACCORDION,
    ACCORDION_SUMMARY, ACCOUNT, ADMIN_LANGUAGES, APP_BAR, AREA_DRAWER, AREA_EDIT, DATA_TABS,
    EVENTS_MENU, FORM_TOOLBAR, FRAMES, LANGUAGE_SWITCH, OTP_DIGITS, OTP_FORM, OTP_SUBMIT,
    PAGE_STATE, POLL_MS, PORTAL_READY, QUOTE_LIMIT, RECORD_PAGES, SAVE, SCREENSHOTS, SETTINGS_MENU,
    SETTINGS_TABS, SIDEBAR, TOOLBAR, TREE, TREE_SEARCH,
};
use crate::browser::session::{self, Shot, TRANSITION_MS};
use crate::browser::{
    Click, ElementHandle, Error, EventKind, Filter, Listener, Locator, Page, PageEvent, Request,
    RoleOptions, UrlMatch, Wait, WaitFor, WaitForUrl, WaitState,
};
use crate::exec::Ctx;
use crate::libraries::journeys::client::{self, Hasura};
use crate::libraries::py::{self, assertion, repr_list, repr_str};
use crate::library::{Args, Failure, KeywordDef, KwFn, KwResult};
use crate::value::Value;

/// How long a switch may take to follow a click.
pub const TOGGLE_MS: f64 = 10_000.0;
/// How often a switch is read while it follows a click.
pub const TOGGLE_STEP_MS: f64 = 100.0;

/// What the page keywords read beyond the page: the case's records on the
/// stack (`BatteryElection`) and the log.
pub trait Case {
    /// The imported election event's id (`BatteryElection.event`).
    ///
    /// # Errors
    /// Before the import.
    fn event_id(&mut self) -> Result<String, Failure>;
    /// The id of the one stored record `owner` names (`stored_item(owner, "id")["id"]`).
    ///
    /// # Errors
    /// Not exactly one record, or Hasura's error.
    fn stored_id(&mut self, owner: &str) -> Result<String, Failure>;
    /// The event's English name, which the sidebar's search finds it by.
    ///
    /// # Errors
    /// Hasura's error, or no English name.
    fn event_name(&mut self) -> Result<String, Failure>;
    /// The tenant whose settings the Settings screen edits.
    ///
    /// # Errors
    /// When `SUPER_ADMIN_TENANT_ID` is not set.
    fn tenant_id(&mut self) -> Result<String, Failure>;
    /// Logs a message at INFO.
    fn info(&mut self, text: String);
}

/// The running case: `BatteryElection` and the keyword's log.
pub struct Stack<'c, 'r> {
    pub ctx: &'c mut Ctx<'r>,
}

impl Case for Stack<'_, '_> {
    fn event_id(&mut self) -> Result<String, Failure> {
        case(self.ctx, |election, _| election.event())
    }

    fn stored_id(&mut self, owner: &str) -> Result<String, Failure> {
        let item = case(self.ctx, |election, _| election.stored_item(owner, "id"))?;
        Ok(py::str(py::at(&item, "id")?))
    }

    fn event_name(&mut self) -> Result<String, Failure> {
        let row = case(self.ctx, |election, _| {
            election.stored_item("event", "presentation")
        })?;
        let mut name = py::at(&row, "presentation")?;
        for key in ["i18n", "en", "name"] {
            name = py::at(name, key)?;
        }
        Ok(py::str(name))
    }

    fn tenant_id(&mut self) -> Result<String, Failure> {
        client::tenant_id()
    }

    fn info(&mut self, text: String) {
        self.ctx.info(text);
    }
}

fn none_has(attribute: &str) -> Failure {
    Failure::fail(format!(
        "AttributeError: 'NoneType' object has no attribute '{attribute}'"
    ))
}

fn transition() -> Click {
    Click::default().timeout(TRANSITION_MS)
}

fn visible_within(timeout: f64) -> WaitFor {
    WaitFor::default().timeout(timeout)
}

fn attached_within(timeout: f64) -> WaitFor {
    WaitFor::default()
        .state(WaitState::Attached)
        .timeout(timeout)
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

// ---------------------------------------------------------------------------
// Switches

/// A control `toggle` reads and clicks.
pub trait Switch {
    /// `is_checked()`.
    ///
    /// # Errors
    /// The driver's error.
    fn is_checked(&self) -> Result<bool, Error>;
    /// `is_disabled()`.
    ///
    /// # Errors
    /// The driver's error.
    fn is_disabled(&self) -> Result<bool, Error>;
    /// `click()`.
    ///
    /// # Errors
    /// The driver's error.
    fn click(&self) -> Result<(), Error>;
}

impl Switch for Locator {
    fn is_checked(&self) -> Result<bool, Error> {
        Locator::is_checked(self)
    }

    fn is_disabled(&self) -> Result<bool, Error> {
        Locator::is_disabled(self)
    }

    fn click(&self) -> Result<(), Error> {
        Locator::click(self)
    }
}

/// Clicks `target` as a user would and requires `switch` to reach `want` (on
/// when true), reading it every `step_ms` for `timeout_ms`.
///
/// # Errors
/// The switch is disabled, already in the wanted state, or does not follow the click.
pub fn toggle<T: Switch, S: Switch>(
    target: &T,
    switch: &S,
    want: bool,
    what: &str,
    mut wait: impl FnMut(f64) -> Result<(), Error>,
    timeout_ms: f64,
    step_ms: f64,
) -> Result<(), Failure> {
    let before = switch.is_checked()?;
    let state = on_off(before);
    if switch.is_disabled()? {
        return Err(assertion(format!(
            "The release form does not let this administrator change {what}: \
             the switch is disabled, state stayed {state}"
        )));
    }
    if before == want {
        return Err(assertion(format!("{what} is already {state}")));
    }
    target.click()?;
    let mut waited = 0.0;
    while switch.is_checked()? != want {
        if waited >= timeout_ms {
            return Err(assertion(format!(
                "The release form does not let this administrator change {what}: \
                 state stayed {state} after the click"
            )));
        }
        wait(step_ms)?;
        waited += step_ms;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GraphQL traffic

/// A request handler of [`Traffic::watch`].
pub type RequestHandler<R> = Box<dyn FnMut(&R)>;

/// What [`GraphqlTraffic`] needs from a page: its request events, its address
/// and its animation frames.
pub trait Traffic {
    /// A request, compared by identity.
    type Request: Clone + PartialEq + 'static;
    /// A registered handler.
    type Watch;
    /// `page.on(event, handler)` for the request events.
    ///
    /// # Errors
    /// The driver's error.
    fn watch(
        &self,
        kind: EventKind,
        handler: RequestHandler<Self::Request>,
    ) -> Result<Self::Watch, Error>;
    /// `page.remove_listener(event, handler)`.
    fn unwatch(&self, watch: &Self::Watch);
    /// The request's method, URL and body.
    fn parts(request: &Self::Request) -> (String, String, Option<String>);
    /// `page.url`.
    fn url(&self) -> String;
    /// `page.evaluate(FRAMES)`: two animation frames.
    ///
    /// # Errors
    /// The driver's error.
    fn frames(&self) -> Result<(), Error>;
    /// `page.wait_for_timeout(ms)`.
    ///
    /// # Errors
    /// The driver's error.
    fn pause(&self, timeout: f64) -> Result<(), Error>;
}

impl Traffic for Page {
    type Request = Request;
    type Watch = Listener;

    fn watch(
        &self,
        kind: EventKind,
        mut handler: RequestHandler<Request>,
    ) -> Result<Listener, Error> {
        self.on(kind, move |event| match event {
            PageEvent::Request(request)
            | PageEvent::RequestFinished(request)
            | PageEvent::RequestFailed(request) => handler(request),
            _ => {}
        })
    }

    fn unwatch(&self, watch: &Listener) {
        let _ = self.remove_listener(watch);
    }

    fn parts(request: &Request) -> (String, String, Option<String>) {
        (request.method(), request.url(), request.post_data())
    }

    fn url(&self) -> String {
        Page::url(self)
    }

    fn frames(&self) -> Result<(), Error> {
        self.evaluate(FRAMES).map(drop)
    }

    fn pause(&self, timeout: f64) -> Result<(), Error> {
        self.wait_for_timeout(timeout)
    }
}

/// The GraphQL operation a request body names, for a diagnostic.
pub fn operation(body: Option<&str>) -> String {
    static NAMED: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\b(query|mutation)\s+(\w+)").expect("operation pattern")
    });
    let body = body.unwrap_or_default();
    let named = serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|value| value.get("operationName").cloned())
        .filter(|name| !crate::libraries::settings::is_falsy(name))
        .map(|name| py::str(&name));
    named.unwrap_or_else(|| {
        NAMED
            .captures(body)
            .and_then(|found| found.get(2))
            .map_or_else(|| "unnamed operation".into(), |name| name.as_str().into())
    })
}

/// The request events GraphQL traffic is followed by.
/// The request events [`GraphqlTraffic`] follows, its ends first: a request
/// whose start it sees is then sure to have its end seen too, even when
/// events arrive while it subscribes.
const TRAFFIC_EVENTS: [EventKind; 3] = [
    EventKind::RequestFinished,
    EventKind::RequestFailed,
    EventKind::Request,
];

/// The admin portal's GraphQL requests from the moment a save is clicked.
///
/// A saved form's onSuccess refreshes every query react-admin holds (for the
/// event form: EditElectionEventData.tsx:105-112), and the event editor
/// navigates again whenever its record changes (ElectionEventTabs.tsx:276-281).
/// Leaving while that refresh is still answering lets the editor's own
/// navigation supersede the administrator's, and the edited form stays.
/// [`GraphqlTraffic::settle`] returns once two animation frames pass with no
/// GraphQL request open and no route change. The handlers are removed by
/// `settle`, `close` or when the value is dropped.
pub struct GraphqlTraffic<'p, P: Traffic> {
    page: &'p P,
    /// The GraphQL requests not yet answered.
    pub pending: Rc<RefCell<Vec<P::Request>>>,
    watches: Vec<P::Watch>,
}

impl<'p, P: Traffic> GraphqlTraffic<'p, P> {
    /// Starts following the page's GraphQL requests.
    ///
    /// # Errors
    /// The driver's error.
    pub fn new(page: &'p P) -> Result<Self, Error> {
        let pending: Rc<RefCell<Vec<P::Request>>> = Rc::default();
        // Requests that ended before their start was seen: their start, if it
        // comes, opens nothing.
        let ended: Rc<RefCell<Vec<P::Request>>> = Rc::default();
        let mut traffic = Self {
            page,
            pending: pending.clone(),
            watches: Vec::new(),
        };
        for kind in TRAFFIC_EVENTS {
            let (pending, ended) = (pending.clone(), ended.clone());
            let handler: RequestHandler<P::Request> = if kind == EventKind::Request {
                Box::new(move |request| {
                    let (method, url, _) = P::parts(request);
                    let mut ended = ended.borrow_mut();
                    if let Some(index) = ended.iter().position(|done| done == request) {
                        ended.remove(index);
                    } else if method == "POST" && url.contains("/v1/graphql") {
                        pending.borrow_mut().push(request.clone());
                    }
                })
            } else {
                Box::new(move |request| {
                    let mut pending = pending.borrow_mut();
                    if let Some(index) = pending.iter().position(|open| open == request) {
                        pending.remove(index);
                    } else {
                        ended.borrow_mut().push(request.clone());
                    }
                })
            };
            traffic.watches.push(page.watch(kind, handler)?);
        }
        Ok(traffic)
    }

    fn quiet(&self) -> bool {
        self.pending.borrow().is_empty()
    }

    /// Waits until two animation frames pass with no GraphQL request open and
    /// no route change, then stops following the traffic.
    ///
    /// # Errors
    /// `The admin portal did not settle after <after>: …` naming the open
    /// operations and the route, or the driver's error.
    pub fn settle(mut self, timeout_ms: f64, after: &str) -> Result<(), Failure> {
        let result = self.settled(timeout_ms, after);
        self.close();
        result
    }

    fn settled(&self, timeout_ms: f64, after: &str) -> Result<(), Failure> {
        let deadline = Instant::now() + Duration::from_secs_f64(timeout_ms.max(0.0) / 1000.0);
        loop {
            let (quiet, before) = (self.quiet(), self.page.url());
            self.page.frames()?;
            if quiet && self.quiet() && self.page.url() == before {
                return Ok(());
            }
            if Instant::now() >= deadline {
                let mut names: Vec<String> = self
                    .pending
                    .borrow()
                    .iter()
                    .map(|request| operation(P::parts(request).2.as_deref()))
                    .collect();
                names.sort();
                names.dedup();
                return Err(assertion(format!(
                    "The admin portal did not settle after {after}: open GraphQL requests {}, route {}",
                    repr_list(&names),
                    redact(&path_of(&self.page.url()))
                )));
            }
            if !self.quiet() {
                self.page.pause(POLL_MS as f64)?;
            }
        }
    }

    /// Stops following the traffic.
    pub fn close(&mut self) {
        for watch in self.watches.drain(..) {
            self.page.unwatch(&watch);
        }
    }
}

impl<P: Traffic> Drop for GraphqlTraffic<'_, P> {
    fn drop(&mut self) {
        self.close();
    }
}

// ---------------------------------------------------------------------------
// Navigation

/// What waiting for the event list's redirect needs from a page.
pub trait Router {
    /// `page.url`.
    fn address(&self) -> String;
    /// `page.wait_for_url(predicate, timeout=…)`.
    ///
    /// # Errors
    /// The driver's error.
    fn wait_until(&self, predicate: fn(&str) -> bool, timeout: f64) -> Result<(), Error>;
    /// `page.locator(selector).wait_for(timeout=…)`: the element is on the page.
    ///
    /// # Errors
    /// The driver's error.
    fn wait_for_element(&self, selector: &str, timeout: f64) -> Result<(), Error>;
}

impl Router for Page {
    fn address(&self) -> String {
        self.url()
    }

    fn wait_until(&self, predicate: fn(&str) -> bool, timeout: f64) -> Result<(), Error> {
        self.wait_for_url_with(
            UrlMatch::predicate(predicate),
            WaitForUrl::default().timeout(timeout),
        )
    }

    fn wait_for_element(&self, selector: &str, timeout: f64) -> Result<(), Error> {
        self.locator(selector)
            .wait_for_with(WaitFor::default().timeout(timeout))
    }
}

/// The element an event's page draws once its record has loaded (`RECORD_PAGES["event"]`).
const EVENT_RECORD: &str = RECORD_PAGES[0].1;

/// On the root or the Election Events list, waits until the list has sent the
/// administrator on, and on an event's page, until the page has drawn the event.
///
/// The root redirects to the list (App.tsx:150-155), and the list navigates to
/// its first event as soon as its rows load (ElectionEventList.tsx:84-95). A
/// battery event always exists, so the list always moves on; a click made
/// before it does would be overridden by that navigation.
///
/// The event's page shows a spinner until its record loads, and once it draws
/// the event it navigates to its own path (ElectionEventTabs.tsx, "Clean URL
/// on mount"). A sidebar link clicked in between is undone: the address moves
/// to the link's page and, some 15 ms later, back to the event. So the
/// administrator waits, as a person would, for the event to be on the page.
///
/// # Errors
/// The driver's error.
pub fn await_event_list_redirect<R: Router>(page: &R) -> Result<(), Error> {
    if awaits_event_redirect(&page.address()) {
        page.wait_until(is_event_page, TRANSITION_MS)?;
    }
    if is_event_page(&page.address()) {
        page.wait_for_element(EVENT_RECORD, TRANSITION_MS)?;
    }
    Ok(())
}

/// Follows `link` to the Election Events list and sees the edited content itself go.
///
/// The release list sends the administrator straight on to the newest event
/// (ElectionEventList.tsx:67-73), which can be the event just edited, so a
/// toolbar may be drawn again at once. The destination is known by the
/// navigation to the list route, and the departure by the edited DOM node
/// being disconnected: a form drawn afresh is another node.
///
/// # Errors
/// The list is not reached, the edited node stays, or the driver's error.
pub fn leave_for_event_list(
    page: &Page,
    link: &Locator,
    node: &ElementHandle,
) -> Result<(), Failure> {
    let main = page.main_frame();
    page.expect_event(
        EventKind::FrameNavigated,
        move |event| {
            matches!(event, PageEvent::FrameNavigated(frame)
                if *frame == main && is_event_list(&frame.url()))
        },
        Some(TRANSITION_MS),
        || link.click_with(transition()),
    )?;
    match page.wait_for_function(
        "node => !node.isConnected",
        Some(node.into()),
        Wait::ms(TRANSITION_MS),
    ) {
        Ok(_) => {}
        Err(error) if error.is_timeout() => {
            let seen = page.evaluate_with(PAGE_STATE, node)?;
            return Err(assertion(format!(
                "After the Election Events link the edited form was still on the page: {}",
                describe_page(&seen)
            )));
        }
        Err(error) => return Err(error.into()),
    }
    await_event_list_redirect(page)?;
    Ok(())
}

/// Clicks a sidebar link and waits for the router to show its page (a tab may
/// follow its path).
///
/// # Errors
/// The link is not there, or the route does not change in time.
pub fn go(page: &Page, link: &str) -> Result<(), Failure> {
    let target = page.locator(SIDEBAR).locator(link).first();
    let href = target.get_attribute_with("href", Wait::ms(TRANSITION_MS))?;
    target.click_with(transition())?;
    let href = href.ok_or_else(|| none_has("rstrip"))?;
    page.wait_for_url_with(
        UrlMatch::predicate(move |url| on_route(&path_of(url), &href)),
        WaitForUrl::default().timeout(TRANSITION_MS),
    )?;
    Ok(())
}

/// The id of the record a tree level stands for.
fn record_id(case: &mut dyn Case, kind: &str, owner: &str) -> Result<String, Failure> {
    if kind == "event" {
        case.event_id()
    } else {
        case.stored_id(owner)
    }
}

/// Finds the event in the sidebar's search and follows the tree from it down to `form`.
///
/// # Errors
/// A record cannot be read, or a link is not there.
pub fn follow_tree(
    page: &Page,
    case: &mut dyn Case,
    form: &str,
    owner: &str,
) -> Result<(), Failure> {
    let search = page.locator(SIDEBAR).get_by_label(TREE_SEARCH, true);
    let name = case.event_name()?;
    if search.input_value_with(Wait::ms(TRANSITION_MS))? != name {
        search.fill(&name)?;
    }
    for (kind, resource) in tree_levels(form)? {
        let record_owner = if *kind == form { owner } else { kind };
        let id = record_id(case, kind, record_owner)?;
        go(page, &tree_link(resource, &id))?;
    }
    Ok(())
}

/// The form's toolbar is drawn; its Save button only for an administrator allowed to save.
///
/// # Errors
/// No toolbar in time, or no Save button.
pub fn save_offered(page: &Page, scope: &str, form: &str) -> Result<(), Failure> {
    page.locator(&format!("{scope}{FORM_TOOLBAR}"))
        .first()
        .wait_for_with(visible_within(TRANSITION_MS))?;
    if page.locator(&format!("{scope}{SAVE}")).count()? == 0 {
        return Err(assertion(format!(
            "The {form} form offers no Save button to this administrator; the release shows it \
             only with the {} permission",
            save_permission(form)?
        )));
    }
    Ok(())
}

/// The first control `selector` matches, its collapsed section expanded.
///
/// # Errors
/// The control is not attached in time, or the driver's error.
pub fn reveal(page: &Page, selector: &str) -> Result<Locator, Failure> {
    let control = page.locator(selector).first();
    control.wait_for_with(attached_within(TRANSITION_MS))?;
    let accordion = control.locator(ACCORDION);
    if accordion.count()? > 0 {
        let summary = accordion.locator(ACCORDION_SUMMARY).first();
        if summary.get_attribute("aria-expanded")?.as_deref() != Some("true") {
            summary.click()?;
        }
    }
    Ok(control)
}

/// A unique radio, by its source (react-admin) or by the element labelling its group.
fn radio(
    page: &Page,
    value: &str,
    source: Option<&str>,
    group: Option<&str>,
) -> Result<Locator, Failure> {
    let selector = match source {
        Some(source) => bound_radio(source, value),
        None => labelled_radio(group.unwrap_or("None"), value),
    };
    let radios = page.locator(&selector);
    radios
        .first()
        .wait_for_with(attached_within(TRANSITION_MS))?;
    let count = radios.count()?;
    if count != 1 {
        return Err(assertion(format!(
            "The radio {} matched {count} inputs, not one",
            repr_str(value)
        )));
    }
    reveal(page, &selector)
}

/// The time zone picker labelled `label`; MUI gives the opened listbox and its
/// search input the same label.
fn zone_field(page: &Page, label: &str) -> Result<Locator, Failure> {
    let field = page.get_by_role("combobox", &RoleOptions::exact_name(label));
    let count = field.count()?;
    if count != 1 {
        return Err(assertion(format!(
            "The time zone field {} matched {count} inputs, not one",
            repr_str(label)
        )));
    }
    Ok(field)
}

/// The multiple picker has no auto-highlight: select the matching city in either picker.
fn type_zone(page: &Page, zone: &str, label: &str) -> Result<(), Failure> {
    let field = zone_field(page, label)?;
    field.scroll_into_view_if_needed_with(Wait::ms(TRANSITION_MS))?;
    field.click_with(transition())?;
    let city = zone_city(zone);
    field.fill(&city)?;
    page.get_by_role("option", &RoleOptions::name(city.as_str()))
        .click_with(transition())?;
    Ok(())
}

/// The n-th language switch of the Languages tab, in the portal's language order.
fn language_switch(page: &Page, code: &str) -> Result<Locator, Failure> {
    let switches = page.locator(LANGUAGE_SWITCH);
    let index = ADMIN_LANGUAGES
        .iter()
        .position(|language| *language == code)
        .ok_or_else(|| py::value_error(format!("{} is not in list", repr_str(code))))?;
    Ok(switches.nth(index as i64))
}

/// Signs in on the page at the portal's root: the Keycloak login, the email
/// code step when the realm asks for it, then back on the portal's origin.
///
/// # Errors
/// A login step fails or the portal is not reached in time.
pub fn sign_in_page(
    page: &Page,
    url: &str,
    username: &str,
    password: &str,
    code: &str,
) -> Result<(), Failure> {
    let origin = admin_origin(url);
    page.goto(&format!("{url}/"))?;
    session::keycloak_login(page, &[("username", username)], password)?;
    let step = session::first_visible(
        page,
        &[("code", OTP_FORM), ("portal", PORTAL_READY)],
        TRANSITION_MS,
    )?;
    if step == "code" {
        page.locator(OTP_DIGITS).first().click()?;
        page.keyboard().type_text(code)?;
        page.locator(OTP_SUBMIT).click()?;
    }
    page.wait_for_url_with(
        UrlMatch::predicate(move |address| on_admin_portal(address, &origin)),
        WaitForUrl::default().timeout(TRANSITION_MS),
    )?;
    Ok(())
}

/// Why the edited control cannot be captured, else its selector and source.
///
/// # Errors
/// `No screenshot: …` on a refused page or when no control was changed.
pub fn edited_capture(
    refusal: Option<&str>,
    edited: Option<&(String, String)>,
    form: Option<&str>,
) -> Result<(String, String), Failure> {
    if let Some(reason) = refusal {
        return Err(assertion(format!("No screenshot: {reason}")));
    }
    let (source, kind) =
        edited.ok_or_else(|| assertion("No screenshot: no control was changed in this case"))?;
    let scope = if form == Some("area") {
        format!("{AREA_DRAWER} form")
    } else {
        "form".to_string()
    };
    Ok((edited_control(source, kind, &scope), source.clone()))
}

/// Stages `<SCREENSHOTS>/<name>.png` of one element through the portal's screenshot rules.
///
/// # Errors
/// As [`session::screenshot`].
pub fn capture(page: &Page, name: &str, element: &Locator, mask: &[&str]) -> Result<(), Failure> {
    session::screenshot(
        page,
        &format!("{SCREENSHOTS}/{name}"),
        Shot {
            mask,
            element: Some(element),
            keep_on_failure: false,
        },
    )
}

/// `self.election._runtime()`: the clients read their endpoints.
fn runtime() -> Result<(), Failure> {
    client::tenant_id()?;
    Hasura::admin()?;
    Ok(())
}

/// The portal's address, without a trailing slash.
fn admin_url() -> Result<String, Failure> {
    Ok(client::env("ADMIN_PORTAL_URL")?
        .trim_end_matches('/')
        .to_string())
}

// ---------------------------------------------------------------------------
// The library's page methods

impl AdminPortal {
    /// The open page; `attribute` names what the Python code read from it first.
    fn page_for(&self, attribute: &str) -> Result<Page, Failure> {
        self.page.clone().ok_or_else(|| none_has(attribute))
    }

    /// The open form's kind, as Python formats `self.form`.
    fn form_name(&self) -> String {
        self.form.clone().unwrap_or_else(|| "None".into())
    }

    fn in_area(&self) -> bool {
        self.form.as_deref() == Some("area")
    }

    /// The scope of the open form's controls.
    fn form_scope(&self) -> String {
        if self.in_area() {
            format!("{AREA_DRAWER} form")
        } else {
            "form".into()
        }
    }

    /// "the administrator signs in to the admin portal".
    ///
    /// # Errors
    /// The stack's clients, the code step's mode, or a sign-in step fails.
    pub fn sign_in(&mut self, case: &mut dyn Case) -> Result<(), Failure> {
        runtime()?;
        let page = session::new_page()?;
        self.page = Some(page.clone());
        let url = admin_url()?;
        let (step, code) = CodeStep::test_mode()?;
        let signed = (|| {
            let (username, password) = (
                client::env("ADMIN_USERNAME")?,
                client::env("ADMIN_PASSWORD")?,
            );
            sign_in_page(&page, &url, &username, &password, &code)
        })();
        let restored = step.restore();
        restored?;
        signed?;
        await_event_list_redirect(&page)?;
        case.info(format!(
            "The administrator is on the admin portal at {}.",
            session::path_of(&page)
        ));
        Ok(())
    }

    /// Opens a tree form and lets its reads answer: a form whose record
    /// changes while they answer is reset to it, dropping what was already
    /// written (the release 10.1 candidate form reads its election by the
    /// tenant id until its contest answers, Candidate/CandidateDataForm.tsx:110-113).
    ///
    /// # Errors
    /// The form does not open or does not settle.
    pub fn open(&mut self, case: &mut dyn Case, form: &str, owner: &str) -> Result<(), Failure> {
        let page = self.page_for("on")?;
        let mut traffic = GraphqlTraffic::new(&page)?;
        let opened = (|| {
            follow_tree(&page, case, form, owner)?;
            let (tab, record_page) = (
                lookup(&DATA_TABS, form).ok(),
                lookup(&RECORD_PAGES, form).ok(),
            );
            if let Some(tab) = tab {
                let holder = page.locator(record_page.unwrap_or_default()).first();
                holder.wait_for_with(visible_within(TRANSITION_MS))?;
                holder
                    .get_by_role("tab", &RoleOptions::exact_name(tab))
                    .click_with(transition())?;
            }
            let scope = record_page.map_or_else(String::new, |holder| format!("{holder} "));
            save_offered(&page, &scope, form)
        })();
        if let Err(error) = opened {
            traffic.close();
            return Err(error);
        }
        traffic.settle(TRANSITION_MS, &format!("opening the {form} form"))?;
        self.form = Some(form.into());
        self.owner = Some(owner.into());
        Ok(())
    }

    /// Opens an area's edit drawer from the event's Areas tab: the first
    /// area's, or the one named.
    ///
    /// # Errors
    /// The drawer does not open.
    pub fn open_area(&mut self, case: &mut dyn Case, name: Option<&str>) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let name = name.filter(|name| !name.is_empty());
        follow_tree(&page, case, "event", "event")?;
        page.get_by_role("tab", &RoleOptions::exact_name("Areas"))
            .click_with(transition())?;
        let edit = page
            .locator(&name.map_or_else(|| AREA_EDIT.to_string(), area_edit))
            .first();
        edit.click_with(transition())?;
        save_offered(&page, &format!("{AREA_DRAWER} "), "area")?;
        self.form = Some("area".into());
        self.owner = Some(name.map_or_else(|| "area".into(), |name| format!("area {name}")));
        // FormContent.tsx closes the drawer after saving. By the time the
        // request settles, the edited form may already have left the DOM.
        self.area_node = Some(
            self.edited_form(&page)?
                .element_handle_with(Wait::ms(TRANSITION_MS))?,
        );
        Ok(())
    }

    /// The release form the case edits: the one holding a toolbar (in the area drawer).
    fn edited_form(&self, page: &Page) -> Result<Locator, Failure> {
        let scope = if self.in_area() {
            format!("{AREA_DRAWER} ")
        } else {
            String::new()
        };
        let forms = page
            .locator(&format!("{scope}form"))
            .filter(Filter::default().has(page.locator(TOOLBAR)));
        let count = forms.count()?;
        if count != 1 {
            return Err(assertion(format!(
                "The edited form matched {count} forms with a toolbar, not one"
            )));
        }
        Ok(forms)
    }

    /// "the tenant settings should offer a tab named ...".
    ///
    /// # Errors
    /// No such tab in time.
    pub fn translated_settings_tab(&mut self, caption: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        go(&page, SETTINGS_MENU)?;
        page.get_by_role("tab", &RoleOptions::exact_name(caption))
            .wait_for_with(visible_within(TRANSITION_MS))?;
        Ok(())
    }

    /// "the Keys tab should list the ceremony named ...".
    ///
    /// # Errors
    /// No such row in time.
    pub fn ceremony_row(&mut self, case: &mut dyn Case, name: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        follow_tree(&page, case, "event", "event")?;
        page.get_by_role("tab", &RoleOptions::exact_name("Keys"))
            .click_with(transition())?;
        page.get_by_role("cell", &RoleOptions::exact_name(name))
            .wait_for_with(visible_within(TRANSITION_MS))?;
        Ok(())
    }

    fn open_settings_tab(&mut self, page: &Page, tab: &str) -> Result<(), Failure> {
        go(page, SETTINGS_MENU)?;
        page.get_by_role(
            "tab",
            &RoleOptions::exact_name(lookup(&SETTINGS_TABS, tab)?),
        )
        .click_with(transition())?;
        self.form = Some("settings".into());
        self.owner = Some(tab.into());
        Ok(())
    }

    /// "the tenant administrator opens the ... settings".
    ///
    /// # Errors
    /// The tab does not open, or offers no Save button.
    pub fn open_settings(&mut self, tab: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        self.open_settings_tab(&page, tab)?;
        if tab == "languages" {
            page.locator(LANGUAGE_SWITCH)
                .first()
                .wait_for_with(visible_within(TRANSITION_MS))?;
            Ok(())
        } else {
            save_offered(&page, "", "settings")
        }
    }

    /// "the tenant administrator turns the language ... on|off".
    ///
    /// # Errors
    /// The switch does not change or the save is not answered cleanly.
    pub fn turn_language(&mut self, code: &str, state: &str) -> Result<(), Failure> {
        if state != "on" && state != "off" {
            return Err(py::value_error(format!(
                "A language is turned on or off, not {}",
                repr_str(state)
            )));
        }
        let page = self.page_for("locator")?;
        let switch = language_switch(&page, code)?;
        self.saved(&page, Some("settings"), false, || {
            toggle(
                &switch,
                &switch,
                state == "on",
                &format!("the language {code}"),
                |ms| page.wait_for_timeout(ms),
                TOGGLE_MS,
                TOGGLE_STEP_MS,
            )
        })
    }

    /// "the language ... should be on|off in the settings".
    ///
    /// # Errors
    /// Another state.
    pub fn check_language(&mut self, code: &str, state: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let actual = on_off(language_switch(&page, code)?.is_checked()?);
        if actual != state {
            return Err(assertion(format!(
                "The settings show the language {code} {actual}, not {state}"
            )));
        }
        Ok(())
    }

    /// "the admin browser keeps time in ...": pins the page's time zone so
    /// datetime fields read the same on every machine (Chromium's own
    /// emulation; it lasts while the session is kept).
    ///
    /// # Errors
    /// An unknown zone, or the driver's error.
    pub fn keep_time_in(&mut self, case: &mut dyn Case, zone: &str) -> Result<(), Failure> {
        check_zone(zone)?;
        let page = self.page_for("context")?;
        let cdp = page.context().new_cdp_session(&page)?;
        cdp.send("Emulation.setTimezoneOverride", json!({"timezoneId": zone}))?;
        self.zone_session = Some(cdp);
        self.zone = Some(zone.into());
        case.info(format!("The admin browser keeps time in {zone}."));
        Ok(())
    }

    /// "the form should show the local time of ... for ...".
    ///
    /// # Errors
    /// No pinned zone, or another value.
    pub fn check_local_time(
        &mut self,
        case: &mut dyn Case,
        instant: &str,
        source: &str,
    ) -> Result<(), Failure> {
        let zone = self.zone.clone().ok_or_else(|| no_attribute("zone"))?;
        let local = local_minutes(instant, &zone)?;
        self.check_value(case, &local, source)
    }

    /// "the administrator picks ... in the autocomplete ...".
    ///
    /// # Errors
    /// No such option in time.
    pub fn pick_autocomplete(&mut self, text: &str, source: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let field = reveal(&page, &autocomplete_input(source, &self.form_scope()))?;
        field.click()?;
        field.fill(text)?;
        let option = page.get_by_role("option", &RoleOptions::exact_name(text));
        option.wait_for_with(visible_within(TRANSITION_MS))?;
        option.click()?;
        self.edited = Some((source.into(), "field".into()));
        Ok(())
    }

    /// "the autocomplete ... should show ...".
    ///
    /// # Errors
    /// Another value.
    pub fn check_autocomplete(
        &mut self,
        case: &mut dyn Case,
        source: &str,
        text: &str,
    ) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let shown =
            reveal(&page, &autocomplete_input(source, &self.form_scope()))?.input_value()?;
        let form = self.form_name();
        if shown != text {
            return Err(assertion(format!(
                "The {form} form shows {} in {source}, not {}",
                repr_str(&shown),
                repr_str(text)
            )));
        }
        case.info(format!(
            "The {form} form shows {} in {source}.",
            repr_str(text)
        ));
        Ok(())
    }

    /// "the autocomplete ... should list ...".
    ///
    /// # Errors
    /// Other chips.
    pub fn check_autocomplete_chips(
        &mut self,
        case: &mut dyn Case,
        source: &str,
        names: &str,
    ) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let scope = self.form_scope();
        reveal(&page, &autocomplete_input(source, &scope))?;
        let chips = page
            .locator(&autocomplete_chips(source, &scope))
            .all_inner_texts()?;
        let expected: Vec<String> = names
            .split(',')
            .map(|name| name.trim().to_string())
            .collect();
        let (mut shown, mut wanted) = (chips.clone(), expected.clone());
        shown.sort();
        wanted.sort();
        let form = self.form_name();
        if shown != wanted {
            return Err(assertion(format!(
                "The {form} form lists {} in {source}, not {}",
                repr_list(&chips),
                repr_list(&expected)
            )));
        }
        case.info(format!(
            "The {form} form lists {} in {source}.",
            expected.join(", ")
        ));
        Ok(())
    }

    /// "the administrator chooses ... for ...": a react-admin `SelectInput`'s option.
    ///
    /// # Errors
    /// Not exactly one select, or no such option.
    pub fn choose(&mut self, value: &str, source: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let selector = select_box(source, &self.form_scope());
        let boxes = page.locator(&selector);
        boxes
            .first()
            .wait_for_with(attached_within(TRANSITION_MS))?;
        let count = boxes.count()?;
        if count != 1 {
            return Err(assertion(format!(
                "The select for {source} matched {count} comboboxes, not one"
            )));
        }
        reveal(&page, &selector)?.click()?;
        page.locator(&select_option(source, value)).click()?;
        page.locator(&format!("[id=\"menu-{source}\"]"))
            .wait_for_with(WaitFor::default().state(WaitState::Hidden))?;
        self.edited = Some((source.into(), "field".into()));
        Ok(())
    }

    /// "the administrator turns ... on|off": a react-admin `BooleanInput`, clicked through its label.
    ///
    /// # Errors
    /// Not exactly one label, or the switch does not change.
    pub fn turn(&mut self, source: &str, state: &str) -> Result<(), Failure> {
        if state != "on" && state != "off" {
            return Err(py::value_error(format!(
                "A switch is turned on or off, not {}",
                repr_str(state)
            )));
        }
        let page = self.page_for("locator")?;
        let switch = reveal(&page, &bound_input(source))?;
        let label = page.locator(&switch_label(source));
        let count = label.count()?;
        if count != 1 {
            return Err(assertion(format!(
                "The switch for {source} matched {count} labels, not one"
            )));
        }
        toggle(
            &label,
            &switch,
            state == "on",
            source,
            |ms| page.wait_for_timeout(ms),
            TOGGLE_MS,
            TOGGLE_STEP_MS,
        )?;
        self.edited = Some((source.into(), "switch".into()));
        Ok(())
    }

    /// "the administrator writes ... in ...".
    ///
    /// # Errors
    /// No such field.
    pub fn write(&mut self, text: &str, source: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        reveal(&page, &bound_input(source))?.fill(text)?;
        self.edited = Some((source.into(), "field".into()));
        Ok(())
    }

    fn kind(page: &Page, source: &str) -> Result<&'static str, Failure> {
        let checkboxes = page
            .locator(&format!("input[type=\"checkbox\"][name=\"{source}\"]"))
            .count()?;
        let radios = page
            .locator(&format!("input[type=\"radio\"][name=\"{source}\"]"))
            .count()?;
        Ok(control_kind(checkboxes, radios))
    }

    fn attached(page: &Page, source: &str) -> Result<(), Failure> {
        page.locator(&format!(
            "input[name=\"{source}\"], textarea[name=\"{source}\"]"
        ))
        .first()
        .wait_for_with(attached_within(TRANSITION_MS))?;
        Ok(())
    }

    /// "the administrator sets in the form": each `source=value` in order,
    /// through the control bound to the source: a select's option, a switch
    /// turned to true or false, or a radio of the group.
    ///
    /// # Errors
    /// As the control's own keyword.
    pub fn set_in_form(&mut self, settings: &[(String, String)]) -> Result<(), Failure> {
        for (source, value) in settings {
            let page = self.page_for("locator")?;
            Self::attached(&page, source)?;
            match Self::kind(&page, source)? {
                "switch" => self.turn(source, switch_state(value)?)?,
                "radio" => self.pick(value, source)?,
                _ => self.choose(value, source)?,
            }
        }
        self.edited = None;
        Ok(())
    }

    /// "the form should show the picture of the stored image document of ${owner}": the
    /// edited form draws an image whose address names the document the stored record
    /// points to (`tenant-<tenant>/document-<id>/<name>`, admin-portal
    /// hooks/useGetDocumentUrl.ts). The import gives the document a new id, so the id
    /// is read from the stored record.
    ///
    /// # Errors
    /// The record has no image document, or no such image appears in the edited form.
    pub fn check_document_picture(
        &mut self,
        case: &mut dyn Case,
        owner: &str,
    ) -> Result<(), Failure> {
        let id = case.stored_id(owner)?;
        let rows = Hasura::admin()?.rows(
            "query ($id: uuid!) {
              rows: sequent_backend_candidate(where: {id: {_eq: $id}}) { image_document_id }
            }",
            json!({"id": id}),
        )?;
        let document = rows
            .first()
            .and_then(|row| row.get("image_document_id"))
            .and_then(Json::as_str)
            .filter(|document| !document.is_empty())
            .ok_or_else(|| assertion(format!("The stored {owner} has no image document")))?
            .to_string();
        let page = self.page_for("locator")?;
        let form = self.edited_form(&page)?;
        form.locator(&format!("img[src*=\"/document-{document}/\"]"))
            .first()
            .wait_for()?;
        Ok(())
    }

    /// "the event form should omit the paper voting switch".
    ///
    /// # Errors
    /// The form offers a paper switch.
    pub fn check_event_channels(&mut self) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        // EditElectionEventDataForm creates controls from the four entries in defaultChannels.
        page.locator("input[name=\"voting_channels[online]\"]")
            .first()
            .wait_for_with(WaitFor::default().state(WaitState::Attached))?;
        if page
            .locator("input[name=\"voting_channels[paper]\"]")
            .count()?
            > 0
        {
            return Err(assertion(
                "The event form now offers a paper switch. Check its saving behaviour.",
            ));
        }
        Ok(())
    }

    /// "the form should show the settings".
    ///
    /// # Errors
    /// Any setting shows another value; all are named.
    pub fn check_form_settings(
        &mut self,
        case: &mut dyn Case,
        settings: &[(String, String)],
    ) -> Result<(), Failure> {
        let mut wrong = Vec::new();
        for (source, value) in settings {
            let page = self.page_for("locator")?;
            Self::attached(&page, source)?;
            let shown = match Self::kind(&page, source)? {
                "switch" => {
                    if reveal(&page, &bound_input(source))?.is_checked()? {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    }
                }
                "radio" => {
                    if radio(&page, value, Some(source), None)?.is_checked()? {
                        value.clone()
                    } else {
                        "another value".to_string()
                    }
                }
                _ => reveal(&page, &bound_input(source))?.input_value()?,
            };
            if shown != *value {
                wrong.push(format!(
                    "{source} shows {}, not {}",
                    repr_str(&shown),
                    repr_str(value)
                ));
            }
        }
        let form = self.form_name();
        if !wrong.is_empty() {
            return Err(assertion(format!(
                "The {form} form after reopening: {}",
                wrong.join("; ")
            )));
        }
        case.info(format!(
            "The {form} form shows {} saved settings.",
            settings.len()
        ));
        Ok(())
    }

    /// "the form should show the JSON ... for ...".
    ///
    /// # Errors
    /// Another JSON value.
    pub fn check_json(&mut self, value: &str, source: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let shown = reveal(&page, &bound_input(source))?.input_value()?;
        if !same_json(&shown, value) {
            return Err(assertion(format!(
                "The {} form shows {} for {source}, not {value}",
                self.form_name(),
                repr_str(&quote(&shown, QUOTE_LIMIT))
            )));
        }
        Ok(())
    }

    /// "the time zone list ... should show ...": the chips of a multiple time
    /// zone picker (EventTimeZoneSettings.tsx renderValue).
    ///
    /// # Errors
    /// A zone without a chip.
    pub fn check_zone_list(&mut self, label: &str, zones: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let root = zone_field(&page, label)?
            .locator("xpath=ancestor::div[contains(@class, \"MuiAutocomplete-root\")][1]");
        let chips = root.locator(".MuiChip-label").all_inner_texts()?;
        let missing: Vec<&str> = zones
            .split(',')
            .filter(|zone| {
                let city = zone_city(zone.trim());
                !chips.iter().any(|chip| chip.contains(&city))
            })
            .collect();
        if !missing.is_empty() {
            return Err(assertion(format!(
                "The time zone list {} shows {}, without {}",
                repr_str(label),
                repr_list(&chips),
                repr_list(&missing)
            )));
        }
        Ok(())
    }

    /// "the tenant setting labelled ... should show ...": a plain MUI Select's
    /// value, read from its native input.
    ///
    /// # Errors
    /// Another value.
    pub fn check_tenant_setting_shown(&mut self, label: &str, value: &str) -> Result<(), Failure> {
        let page = self.page_for("get_by_role")?;
        let native = page
            .get_by_role("combobox", &RoleOptions::name(label))
            .locator("xpath=following-sibling::input[contains(@class, \"MuiSelect-nativeInput\")]");
        let shown = native.input_value_with(Wait::ms(TRANSITION_MS))?;
        if shown != value {
            return Err(assertion(format!(
                "The setting {} shows {}, not {}",
                repr_str(label),
                repr_str(&shown),
                repr_str(value)
            )));
        }
        Ok(())
    }

    /// "the administrator opens the ... section": expands a collapsed section
    /// by its header; some sections mount their controls only while expanded
    /// (EditElectionEventDataForm.tsx:1839-1841, the Privacy section).
    ///
    /// # Errors
    /// Not exactly one header, or it does not expand.
    pub fn open_section(&mut self, title: &str) -> Result<(), Failure> {
        let page = self.page_for("get_by_role")?;
        let summary = page.get_by_role("button", &RoleOptions::exact_name(title));
        let count = summary.count()?;
        if count != 1 {
            return Err(assertion(format!(
                "The section header {} matched {count} buttons, not one",
                repr_str(title)
            )));
        }
        if summary.get_attribute("aria-expanded")?.as_deref() != Some("true") {
            summary.click_with(transition())?;
        }
        summary
            .locator("xpath=self::*[@aria-expanded='true']")
            .wait_for_with(visible_within(TRANSITION_MS))?;
        Ok(())
    }

    fn pick_radio(&mut self, radio: &Locator, value: &str, place: &str) -> Result<(), Failure> {
        if radio.is_disabled()? {
            return Err(assertion(format!(
                "The form does not let this administrator pick {value} {place}"
            )));
        }
        radio.click_with(transition())?;
        if !radio.is_checked()? {
            return Err(assertion(format!(
                "{value} {place} is not picked after the click"
            )));
        }
        self.edited = None;
        Ok(())
    }

    /// "the administrator picks ... for ...": a radio named by its source.
    ///
    /// # Errors
    /// Not exactly one radio, disabled, or not picked after the click.
    pub fn pick(&mut self, value: &str, source: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let choice = radio(&page, value, Some(source), None)?;
        self.pick_radio(&choice, value, &format!("for {source}"))
    }

    /// "the administrator picks ... in the group labelled by ...".
    ///
    /// # Errors
    /// As [`AdminPortal::pick`].
    pub fn pick_in_group(&mut self, value: &str, group: &str) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let choice = radio(&page, value, None, Some(group))?;
        self.pick_radio(&choice, value, &format!("in {group}"))
    }

    /// "the form should have ... picked for ..." / "... in the group labelled by ...".
    ///
    /// # Errors
    /// The radio is not picked.
    pub fn check_picked(
        &mut self,
        value: &str,
        source: Option<&str>,
        group: Option<&str>,
    ) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        if !radio(&page, value, source, group)?.is_checked()? {
            let place = source.map_or_else(
                || format!("in {}", group.unwrap_or("None")),
                |source| format!("for {source}"),
            );
            return Err(assertion(format!(
                "The {} form does not have {value} picked {place}",
                self.form_name()
            )));
        }
        Ok(())
    }

    /// "the administrator picks the time zone ... in ...".
    ///
    /// # Errors
    /// No such picker or option.
    pub fn pick_zone(&mut self, zone: &str, label: &str) -> Result<(), Failure> {
        let page = self.page_for("get_by_role")?;
        type_zone(&page, zone, label)?;
        self.edited = None;
        Ok(())
    }

    /// "the tenant administrator picks the time zone ... in ...": the
    /// Languages tab saves a picked logs time zone at once (SettingsLanguages.tsx:136-144).
    ///
    /// # Errors
    /// As [`AdminPortal::pick_zone`], or the save is not answered cleanly.
    pub fn pick_tenant_zone(&mut self, zone: &str, label: &str) -> Result<(), Failure> {
        let page = self.page_for("expect_response")?;
        self.saved(&page, Some("settings"), false, || {
            type_zone(&page, zone, label)
        })
    }

    /// "the time zone field ... should show ...".
    ///
    /// # Errors
    /// Another zone.
    pub fn check_zone(&mut self, label: &str, zone: &str) -> Result<(), Failure> {
        let page = self.page_for("get_by_role")?;
        let shown = zone_field(&page, label)?.input_value()?;
        if !shown.contains(&zone_city(zone)) {
            return Err(assertion(format!(
                "The time zone field {} shows {}, not {zone}",
                repr_str(label),
                repr_str(&shown)
            )));
        }
        Ok(())
    }

    /// "the tenant administrator chooses ... for the setting labelled ...": a
    /// plain MUI Select of the Languages tab, which saves on change
    /// (SettingsLanguages.tsx:72-110). Its name is the label followed by the
    /// shown value (aria-labelledby names both).
    ///
    /// # Errors
    /// Not exactly one select, or the save is not answered cleanly.
    pub fn choose_tenant_setting(&mut self, value: &str, label: &str) -> Result<(), Failure> {
        let page = self.page_for("get_by_role")?;
        let select = page.get_by_role("combobox", &RoleOptions::name(label));
        let count = select.count()?;
        if count != 1 {
            return Err(assertion(format!(
                "The select {} matched {count} comboboxes, not one",
                repr_str(label)
            )));
        }
        select.click_with(transition())?;
        self.saved(&page, Some("settings"), false, || {
            page.locator(&listbox_option(value))
                .click_with(transition())?;
            Ok(())
        })
    }

    /// Runs `action` and requires the mutation that writes the form's record
    /// to answer: without errors, or, with `refusal`, with Hasura's refusal of
    /// the new row's permission check.
    fn saved(
        &self,
        page: &Page,
        form: Option<&str>,
        refusal: bool,
        action: impl FnOnce() -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let form = form.map_or_else(|| self.form_name(), str::to_string);
        writes_record("", "", None, &form)?;
        let response = page.expect_response(
            move |response| {
                let request = response.request();
                writes_record(
                    &request.method(),
                    &response.url(),
                    request.post_data().as_deref(),
                    &form,
                )
                .unwrap_or(false)
            },
            Some(TRANSITION_MS),
            action,
        )?;
        let status = response.status();
        if refusal {
            if status != 200 || !permission_refusal(&response.json()?) {
                return Err(assertion(
                    "Expected Hasura to refuse the new election label on the permission check",
                ));
            }
        } else if status != 200 || response.json()?.get("errors").is_some() {
            return Err(assertion(format!(
                "The admin portal's save returned HTTP {status} with errors"
            )));
        }
        Ok(())
    }

    /// "saving the election with this label should be refused for lack of permission".
    ///
    /// # Errors
    /// The election form is not open, or the save is not refused that way.
    pub fn refuse_election_label(&mut self) -> Result<(), Failure> {
        if self.form.as_deref() != Some("election") {
            return Err(assertion("The election form must be open"));
        }
        let page = self.page_for("expect_response")?;
        self.saved(&page, None, true, || {
            page.locator(SAVE).first().click()?;
            Ok(())
        })
    }

    /// "the administrator saves the form": the save is answered without
    /// errors and the portal's follow-up requests have all answered.
    ///
    /// # Errors
    /// The save fails or the portal does not settle.
    pub fn save(&mut self, case: &mut dyn Case) -> Result<(), Failure> {
        let scope = if self.in_area() {
            format!("{AREA_DRAWER} ")
        } else {
            String::new()
        };
        let page = self.page_for("on")?;
        let mut traffic = GraphqlTraffic::new(&page)?;
        let saved = self.saved(&page, None, false, || {
            page.locator(&format!("{scope}{SAVE}")).first().click()?;
            Ok(())
        });
        if let Err(error) = saved {
            traffic.close();
            return Err(error);
        }
        traffic.settle(TRANSITION_MS, "the save")?;
        case.info(
            "The save was answered and the portal's follow-up requests have all answered.".into(),
        );
        Ok(())
    }

    /// The table and id of the open form's record, which reopening must read again.
    fn record_of_form(&self, case: &mut dyn Case) -> Result<(String, String), Failure> {
        let form = self.form_name();
        let owner = self.owner.clone().unwrap_or_else(|| "None".into());
        match form.as_str() {
            "settings" => Ok(("sequent_backend_tenant".into(), case.tenant_id()?)),
            "area" => Ok(("sequent_backend_area".into(), case.stored_id(&owner)?)),
            kind => {
                let resource = lookup(&TREE, kind)?;
                Ok((resource.into(), record_id(case, kind, &owner)?))
            }
        }
    }

    /// "the administrator leaves the form and opens it again": leaves for the
    /// event list, sees the edited form gone, and comes back through the same
    /// navigation. The record is read again from the server while the form
    /// opens: a GraphQL query naming its table and id must answer, so the form
    /// shown is not the one left behind.
    ///
    /// # Errors
    /// The form stays, is not read again, or does not open.
    pub fn reopen(&mut self, case: &mut dyn Case) -> Result<(), Failure> {
        let node = if self.in_area() {
            self.area_node
                .clone()
                .ok_or_else(|| none_has("isConnected"))?
        } else {
            let page = self.page_for("locator")?;
            let content = if self.owner.as_deref() == Some("languages") {
                page.locator(LANGUAGE_SWITCH).first()
            } else {
                self.edited_form(&page)?
            };
            content.element_handle_with(Wait::ms(TRANSITION_MS))?
        };
        let page = self.page_for("locator")?;
        let link = page.locator(SIDEBAR).locator(EVENTS_MENU).first();
        leave_for_event_list(&page, &link, &node)?;
        case.info(
            "The portal reached the Election Events list and the edited form was gone.".into(),
        );
        let (table, record) = self.record_of_form(case)?;
        let (form, owner) = (
            self.form_name(),
            self.owner.clone().unwrap_or_else(|| "None".into()),
        );
        let read = table.clone();
        page.expect_response(
            move |response| {
                let request = response.request();
                reads_record(
                    &request.method(),
                    &response.url(),
                    request.post_data().as_deref(),
                    &read,
                    &record,
                )
            },
            Some(TRANSITION_MS),
            || match form.as_str() {
                "settings" => self.open_settings(&owner),
                "area" => {
                    let name = owner.split_once(' ').map(|(_, name)| name);
                    self.open_area(case, name)
                }
                _ => self.open(case, &form, &owner),
            },
        )?;
        case.info(format!(
            "The {} form was opened again after the portal read {table} again.",
            self.form_name()
        ));
        Ok(())
    }

    /// "the form should show ... for ...".
    ///
    /// # Errors
    /// Another value.
    pub fn check_value(
        &mut self,
        case: &mut dyn Case,
        value: &str,
        source: &str,
    ) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let actual = reveal(&page, &bound_input(source))?.input_value()?;
        let form = self.form_name();
        if actual != value {
            return Err(assertion(format!(
                "The {form} form shows {} for {source}, not {}",
                repr_str(&actual),
                repr_str(value)
            )));
        }
        case.info(format!(
            "The {form} form shows {} for {source}.",
            repr_str(value)
        ));
        Ok(())
    }

    /// "the switch ... should be on|off".
    ///
    /// # Errors
    /// Another state.
    pub fn check_switch(
        &mut self,
        case: &mut dyn Case,
        source: &str,
        state: &str,
    ) -> Result<(), Failure> {
        let page = self.page_for("locator")?;
        let actual = on_off(reveal(&page, &bound_input(source))?.is_checked()?);
        let form = self.form_name();
        if actual != state {
            return Err(assertion(format!(
                "The {form} form shows {source} {actual}, not {state}"
            )));
        }
        case.info(format!("The {form} form shows {source} {state}."));
        Ok(())
    }

    /// "a screenshot of the edited field named ... is saved": only the changed
    /// control with its label, clear of the app bar, the account menu masked.
    ///
    /// # Errors
    /// Refused on sign-in pages, with nothing changed, or when the control
    /// cannot be kept clear of the app bar.
    pub fn screenshot(&mut self, name: &str) -> Result<(), Failure> {
        let page = self.page_for("url")?;
        let refusal = session::capture_refusal(
            &page.url(),
            &client::env_or_empty("KEYCLOAK_URL"),
            page.locator("input[type=\"password\"]").count()?,
        );
        let (selector, source) =
            edited_capture(refusal, self.edited.as_ref(), self.form.as_deref())?;
        let target = session::the_one(&page.locator(&selector), &format!("The {source} control"))?;
        framing::clear_of(&page, &target, APP_BAR, "app bar")?;
        capture(&page, name, &target, &[ACCOUNT])
    }
}

// ---------------------------------------------------------------------------
// Keywords

/// Runs a page keyword's body with the library and the running case.
fn on_case(
    ctx: &mut Ctx<'_>,
    body: impl FnOnce(&mut AdminPortal, &mut dyn Case) -> Result<(), Failure>,
) -> KwResult {
    ctx.on::<AdminPortal>(|me, ctx| {
        body(me, &mut Stack { ctx })?;
        Ok(Value::None)
    })
}

fn kw_sign_in(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, case| me.sign_in(case))
}

fn kw_settings_tab(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let caption = args.string("caption")?;
    on_case(ctx, |me, _| me.translated_settings_tab(&caption))
}

fn kw_ceremony_row(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on_case(ctx, |me, case| me.ceremony_row(case, &name))
}

fn kw_open_settings(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let tab = args.string("tab")?;
    on_case(ctx, |me, _| me.open_settings(&tab))
}

fn kw_turn_language(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (code, state) = (args.string("code")?, args.string("state")?);
    on_case(ctx, |me, _| me.turn_language(&code, &state))
}

fn kw_check_language(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (code, state) = (args.string("code")?, args.string("state")?);
    on_case(ctx, |me, _| me.check_language(&code, &state))
}

fn kw_open_form(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let form = args.string("form")?;
    on_case(ctx, |me, case| me.open(case, &form, &form))
}

fn kw_open_candidate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on_case(ctx, |me, case| {
        me.open(case, "candidate", &format!("candidate {name}"))
    })
}

fn kw_open_area(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, case| me.open_area(case, None))
}

fn kw_open_named_area(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on_case(ctx, |me, case| me.open_area(case, Some(&name)))
}

fn kw_keep_time_in(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let zone = args.string("zone")?;
    on_case(ctx, |me, case| me.keep_time_in(case, &zone))
}

fn kw_check_local_time(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (instant, source) = (args.string("instant")?, args.string("source")?);
    on_case(ctx, |me, case| me.check_local_time(case, &instant, &source))
}

fn kw_pick_autocomplete(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (text, source) = (args.string("text")?, args.string("source")?);
    on_case(ctx, |me, _| me.pick_autocomplete(&text, &source))
}

fn kw_check_autocomplete(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (source, text) = (args.string("source")?, args.string("text")?);
    on_case(ctx, |me, case| me.check_autocomplete(case, &source, &text))
}

fn kw_check_autocomplete_chips(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (source, names) = (args.string("source")?, args.string("names")?);
    on_case(ctx, |me, case| {
        me.check_autocomplete_chips(case, &source, &names)
    })
}

fn kw_choose(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, source) = (args.string("value")?, args.string("source")?);
    on_case(ctx, |me, _| me.choose(&value, &source))
}

fn kw_turn(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (source, state) = (args.string("source")?, args.string("state")?);
    on_case(ctx, |me, _| me.turn(&source, &state))
}

fn kw_write(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (text, source) = (args.string("text")?, args.string("source")?);
    on_case(ctx, |me, _| me.write(&text, &source))
}

fn kw_set_in_form(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let settings = py::kwargs_text(args);
    on_case(ctx, |me, _| me.set_in_form(&settings))
}

fn kw_document_picture(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let owner = args.string("owner")?;
    on_case(ctx, |me, case| me.check_document_picture(case, &owner))
}

fn kw_event_channels(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, _| me.check_event_channels())
}

fn kw_form_settings(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let settings = py::kwargs_text(args);
    on_case(ctx, |me, case| me.check_form_settings(case, &settings))
}

fn kw_check_json(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, source) = (args.string("value")?, args.string("source")?);
    on_case(ctx, |me, _| me.check_json(&value, &source))
}

fn kw_zone_list(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (label, zones) = (args.string("label")?, args.string("zones")?);
    on_case(ctx, |me, _| me.check_zone_list(&label, &zones))
}

fn kw_tenant_setting_shown(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (label, value) = (args.string("label")?, args.string("value")?);
    on_case(ctx, |me, _| me.check_tenant_setting_shown(&label, &value))
}

fn kw_open_section(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let title = args.string("title")?;
    on_case(ctx, |me, _| me.open_section(&title))
}

fn kw_pick(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, source) = (args.string("value")?, args.string("source")?);
    on_case(ctx, |me, _| me.pick(&value, &source))
}

fn kw_pick_in_group(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, group) = (args.string("value")?, args.string("group")?);
    on_case(ctx, |me, _| me.pick_in_group(&value, &group))
}

fn kw_check_picked(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, source) = (args.string("value")?, args.string("source")?);
    on_case(ctx, |me, _| me.check_picked(&value, Some(&source), None))
}

fn kw_check_picked_in_group(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, group) = (args.string("value")?, args.string("group")?);
    on_case(ctx, |me, _| me.check_picked(&value, None, Some(&group)))
}

fn kw_pick_zone(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (zone, label) = (args.string("zone")?, args.string("label")?);
    on_case(ctx, |me, _| me.pick_zone(&zone, &label))
}

fn kw_pick_tenant_zone(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (zone, label) = (args.string("zone")?, args.string("label")?);
    on_case(ctx, |me, _| me.pick_tenant_zone(&zone, &label))
}

fn kw_check_zone(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (label, zone) = (args.string("label")?, args.string("zone")?);
    on_case(ctx, |me, _| me.check_zone(&label, &zone))
}

fn kw_choose_tenant_setting(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, label) = (args.string("value")?, args.string("label")?);
    on_case(ctx, |me, _| me.choose_tenant_setting(&value, &label))
}

fn kw_refuse_election_label(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, _| me.refuse_election_label())
}

fn kw_save(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, case| me.save(case))
}

fn kw_reopen(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    on_case(ctx, |me, case| me.reopen(case))
}

fn kw_check_value(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (value, source) = (args.string("value")?, args.string("source")?);
    on_case(ctx, |me, case| me.check_value(case, &value, &source))
}

fn kw_check_switch(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (source, state) = (args.string("source")?, args.string("state")?);
    on_case(ctx, |me, case| me.check_switch(case, &source, &state))
}

fn kw_screenshot(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    on_case(ctx, |me, _| me.screenshot(&name))
}

fn kw_close(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let passed = ctx.test_status().as_deref() == Some("PASS");
    ctx.on::<AdminPortal>(|me, ctx| {
        session::publish_screenshots(ctx, passed);
        session::close_page_logged(ctx, me.page.as_ref());
        me.page = None;
        Ok(Value::None)
    })
}

/// The keywords that drive the administrator's page.
pub fn page_keywords() -> Vec<KeywordDef> {
    let keyword = |name: &str, run: KwFn| KeywordDef::native(name, &[], run);
    vec![
        keyword("the administrator signs in to the admin portal", kw_sign_in),
        keyword(
            "the tenant settings should offer a tab named \"${caption}\"",
            kw_settings_tab,
        ),
        keyword(
            "the Keys tab should list the ceremony named \"${name}\"",
            kw_ceremony_row,
        ),
        keyword(
            "the tenant administrator opens the ${tab:look and feel|integrations|languages} settings",
            kw_open_settings,
        ),
        keyword(
            "the tenant administrator turns the language \"${code}\" ${state}",
            kw_turn_language,
        ),
        keyword(
            "the language \"${code}\" should be ${state} in the settings",
            kw_check_language,
        ),
        keyword(
            "the administrator opens the ${form:event|election|contest} data form",
            kw_open_form,
        ),
        keyword(
            "the administrator opens the data form of candidate ${name}",
            kw_open_candidate,
        ),
        keyword(
            "the administrator opens the area form from the event's areas",
            kw_open_area,
        ),
        keyword(
            "the administrator opens the form of area \"${name}\" from the event's areas",
            kw_open_named_area,
        ),
        keyword("the admin browser keeps time in ${zone}", kw_keep_time_in)
            .doc("Pin the page's time zone so datetime fields read the same on every machine."),
        keyword(
            "the form should show the local time of ${instant} for \"${source}\"",
            kw_check_local_time,
        ),
        keyword(
            "the administrator picks \"${text}\" in the autocomplete \"${source}\"",
            kw_pick_autocomplete,
        ),
        keyword(
            "the autocomplete \"${source}\" should show \"${text}\"",
            kw_check_autocomplete,
        ),
        keyword(
            "the autocomplete \"${source}\" should list ${names}",
            kw_check_autocomplete_chips,
        ),
        keyword(
            "the administrator chooses \"${value}\" for \"${source}\"",
            kw_choose,
        ),
        keyword("the administrator turns \"${source}\" ${state}", kw_turn),
        keyword(
            "the administrator writes \"${text}\" in \"${source}\"",
            kw_write,
        ),
        KeywordDef::native("the administrator sets in the form", &["**settings"], kw_set_in_form)
            .doc(
                "Each `source=value` in order, through the control bound to the source: a \
                 select's option, a switch turned to true or false, or a radio of the group.",
            ),
        keyword(
            "the event form should omit the paper voting switch",
            kw_event_channels,
        ),
        keyword(
            "the form should show the picture of the stored image document of ${owner}",
            kw_document_picture,
        ),
        KeywordDef::native(
            "the form should show the settings",
            &["**settings"],
            kw_form_settings,
        ),
        keyword(
            "the form should show the JSON ${value} for \"${source}\"",
            kw_check_json,
        ),
        keyword(
            "the time zone list \"${label}\" should show ${zones}",
            kw_zone_list,
        )
        .doc("The chips of a multiple time zone picker (EventTimeZoneSettings.tsx renderValue)."),
        keyword(
            "the tenant setting labelled \"${label}\" should show \"${value}\"",
            kw_tenant_setting_shown,
        ),
        keyword(
            "the administrator opens the \"${title}\" section",
            kw_open_section,
        )
        .doc(
            "Expand a collapsed section by its header; some sections mount their controls only \
             while expanded (EditElectionEventDataForm.tsx:1839-1841, the Privacy section).",
        ),
        keyword(
            "the administrator picks \"${value}\" for \"${source}\"",
            kw_pick,
        ),
        keyword(
            "the administrator picks \"${value}\" in the group labelled by \"${group}\"",
            kw_pick_in_group,
        ),
        keyword(
            "the form should have \"${value}\" picked for \"${source}\"",
            kw_check_picked,
        ),
        keyword(
            "the form should have \"${value}\" picked in the group labelled by \"${group}\"",
            kw_check_picked_in_group,
        ),
        keyword(
            "the administrator picks the time zone ${zone} in \"${label}\"",
            kw_pick_zone,
        ),
        keyword(
            "the tenant administrator picks the time zone ${zone} in \"${label}\"",
            kw_pick_tenant_zone,
        )
        .doc(
            "The Languages tab saves a picked logs time zone at once (SettingsLanguages.tsx:136-144).",
        ),
        keyword(
            "the time zone field \"${label}\" should show ${zone}",
            kw_check_zone,
        ),
        keyword(
            "the tenant administrator chooses \"${value}\" for the setting labelled \"${label}\"",
            kw_choose_tenant_setting,
        )
        .doc(
            "A plain MUI Select of the Languages tab, which saves on change \
             (SettingsLanguages.tsx:72-110).",
        ),
        keyword(
            "saving the election with this label should be refused for lack of permission",
            kw_refuse_election_label,
        ),
        keyword("the administrator saves the form", kw_save),
        keyword("the administrator leaves the form and opens it again", kw_reopen).doc(
            "Leave for the event list, see the edited form gone, and come back through the same \
             navigation.",
        ),
        keyword(
            "the form should show \"${value}\" for \"${source}\"",
            kw_check_value,
        ),
        keyword(
            "the switch \"${source}\" should be ${state}",
            kw_check_switch,
        ),
        keyword(
            "a screenshot of the edited field named ${name} is saved",
            kw_screenshot,
        )
        .doc(
            "Only the changed control with its label, clear of the app bar, the account menu masked.",
        ),
        keyword("the admin browser session is closed", kw_close),
    ]
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::libraries::admin_portal::{field_root, save_permission_of, SAVE_PERMISSION};

    // -- toggle (ToggleTests) ------------------------------------------------

    struct FakeSwitch {
        checked: Cell<bool>,
        responds: bool,
        disabled: bool,
        clicks: Cell<usize>,
    }

    impl FakeSwitch {
        fn new(checked: bool, responds: bool, disabled: bool) -> Self {
            Self {
                checked: Cell::new(checked),
                responds,
                disabled,
                clicks: Cell::new(0),
            }
        }
    }

    impl Switch for FakeSwitch {
        fn is_checked(&self) -> Result<bool, Error> {
            Ok(self.checked.get())
        }

        fn is_disabled(&self) -> Result<bool, Error> {
            Ok(self.disabled)
        }

        fn click(&self) -> Result<(), Error> {
            self.clicks.set(self.clicks.get() + 1);
            if self.responds {
                self.checked.set(!self.checked.get());
            }
            Ok(())
        }
    }

    fn flip(switch: &FakeSwitch, want: bool, what: &str, timeout_ms: f64) -> Result<(), Failure> {
        toggle(
            switch,
            switch,
            want,
            what,
            |_| Ok(()),
            timeout_ms,
            TOGGLE_STEP_MS,
        )
    }

    fn message(result: Result<(), Failure>) -> String {
        result
            .err()
            .map(|failure| failure.message)
            .unwrap_or_default()
    }

    #[test]
    fn a_switch_that_follows_the_click_passes() {
        let switch = FakeSwitch::new(false, true, false);
        assert!(flip(&switch, true, "presentation.is_category_list", TOGGLE_MS).is_ok());
        assert!(switch.checked.get());
        assert_eq!(switch.clicks.get(), 1);
    }

    #[test]
    fn a_switch_that_ignores_the_click_fails_naming_the_state() {
        let switch = FakeSwitch::new(false, false, false);
        assert_eq!(
            message(flip(&switch, true, "presentation.is_category_list", 300.0)),
            "The release form does not let this administrator change \
             presentation.is_category_list: state stayed off after the click"
        );
    }

    #[test]
    fn a_disabled_switch_is_not_clicked() {
        let switch = FakeSwitch::new(true, true, true);
        assert!(message(flip(&switch, false, "x", TOGGLE_MS))
            .ends_with("the switch is disabled, state stayed on"));
        assert_eq!(switch.clicks.get(), 0);
    }

    #[test]
    fn a_switch_already_in_the_wanted_state_is_refused() {
        let switch = FakeSwitch::new(true, true, false);
        assert_eq!(
            message(flip(&switch, true, "x", TOGGLE_MS)),
            "x is already on"
        );
    }

    // -- GraphqlTraffic (GraphqlTrafficTests) --------------------------------

    #[derive(Clone, Debug, PartialEq)]
    struct FakeRequest {
        id: usize,
        method: &'static str,
        url: &'static str,
        body: Option<&'static str>,
    }

    type Script = Vec<Vec<(EventKind, FakeRequest)>>;

    /// Emits the requests a test scripts for each frame the settle step waits for.
    struct TrafficPage {
        handlers: RefCell<Vec<(usize, EventKind, RequestHandler<FakeRequest>)>>,
        /// Events that arrive while the page subscribes, by subscription.
        during_watch: RefCell<Script>,
        next: Cell<usize>,
        script: RefCell<Script>,
        urls: RefCell<Vec<&'static str>>,
        url: RefCell<&'static str>,
        frames: Cell<usize>,
    }

    impl TrafficPage {
        fn new(script: Script, urls: Vec<&'static str>) -> Self {
            Self {
                handlers: RefCell::default(),
                during_watch: RefCell::default(),
                next: Cell::new(0),
                script: RefCell::new(script),
                urls: RefCell::new(urls),
                url: RefCell::new("http://localhost:3002/sequent_backend_election_event/e-1"),
                frames: Cell::new(0),
            }
        }

        fn listening(&self) -> usize {
            self.handlers.borrow().len()
        }

        fn deliver(&self, events: Vec<(EventKind, FakeRequest)>) {
            for (kind, request) in events {
                for (_, listened, handler) in self.handlers.borrow_mut().iter_mut() {
                    if *listened == kind {
                        handler(&request);
                    }
                }
            }
        }
    }

    impl Traffic for TrafficPage {
        type Request = FakeRequest;
        type Watch = usize;

        fn watch(
            &self,
            kind: EventKind,
            handler: RequestHandler<FakeRequest>,
        ) -> Result<usize, Error> {
            let id = self.next.get();
            self.next.set(id + 1);
            let events = self
                .during_watch
                .borrow()
                .get(id)
                .cloned()
                .unwrap_or_default();
            self.deliver(events);
            self.handlers.borrow_mut().push((id, kind, handler));
            Ok(id)
        }

        fn unwatch(&self, watch: &usize) {
            self.handlers.borrow_mut().retain(|(id, _, _)| id != watch);
        }

        fn parts(request: &FakeRequest) -> (String, String, Option<String>) {
            (
                request.method.into(),
                request.url.into(),
                request.body.map(String::from),
            )
        }

        fn url(&self) -> String {
            (*self.url.borrow()).to_string()
        }

        fn frames(&self) -> Result<(), Error> {
            self.frames.set(self.frames.get() + 1);
            if !self.urls.borrow().is_empty() {
                let next = self.urls.borrow_mut().remove(0);
                *self.url.borrow_mut() = next;
            }
            let events = if self.script.borrow().is_empty() {
                Vec::new()
            } else {
                self.script.borrow_mut().remove(0)
            };
            self.deliver(events);
            Ok(())
        }

        fn pause(&self, _: f64) -> Result<(), Error> {
            self.frames()
        }
    }

    fn refresh() -> FakeRequest {
        FakeRequest {
            id: 1,
            method: "POST",
            url: "http://localhost:3002/v1/graphql",
            body: Some(r#"{"operationName":"getOne","query":"query getOne { x }"}"#),
        }
    }

    #[test]
    fn settling_waits_for_the_requests_the_save_set_off_to_answer() {
        let page = TrafficPage::new(
            vec![
                vec![(EventKind::Request, refresh())],
                vec![],
                vec![(EventKind::RequestFinished, refresh())],
                vec![],
                vec![],
            ],
            vec![],
        );
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        let pending = traffic.pending.clone();
        assert_eq!(page.listening(), 3);
        traffic.settle(10_000.0, "the save").expect("settled");
        assert!(pending.borrow().is_empty());
        assert!(page.frames.get() >= 4);
        assert_eq!(page.listening(), 0);
    }

    /// Review 10.1 #8: subscribing to the start first, a request that
    /// started and ended while the end was being subscribed stayed open.
    #[test]
    fn a_request_that_ends_while_the_page_subscribes_is_not_left_open() {
        let page = TrafficPage::new(vec![vec![], vec![]], vec![]);
        *page.during_watch.borrow_mut() = vec![
            vec![],
            vec![
                (EventKind::Request, refresh()),
                (EventKind::RequestFinished, refresh()),
            ],
            vec![
                (EventKind::Request, refresh()),
                (EventKind::RequestFinished, refresh()),
            ],
        ];
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        assert!(traffic.settle(0.0, "the save").is_ok());
    }

    /// An end seen before its start leaves nothing open.
    #[test]
    fn an_end_seen_before_its_start_opens_nothing() {
        let page = TrafficPage::new(
            vec![
                vec![
                    (EventKind::RequestFinished, refresh()),
                    (EventKind::Request, refresh()),
                ],
                vec![],
                vec![],
            ],
            vec![],
        );
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        let pending = traffic.pending.clone();
        assert!(traffic.settle(10_000.0, "the save").is_ok());
        assert!(pending.borrow().is_empty());
    }

    #[test]
    fn a_failed_request_also_ends_its_wait() {
        let page = TrafficPage::new(
            vec![
                vec![(EventKind::Request, refresh())],
                vec![(EventKind::RequestFailed, refresh())],
                vec![],
                vec![],
            ],
            vec![],
        );
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        assert!(traffic.settle(10_000.0, "the save").is_ok());
    }

    #[test]
    fn requests_other_than_graphql_posts_are_not_waited_for() {
        let image = FakeRequest {
            id: 2,
            method: "GET",
            url: "http://localhost:3002/logo.png",
            body: None,
        };
        let page = TrafficPage::new(vec![vec![(EventKind::Request, image)], vec![]], vec![]);
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        assert!(traffic.settle(10_000.0, "the save").is_ok());
    }

    #[test]
    fn a_route_change_during_the_frames_is_not_settled() {
        let moved = "http://localhost:3002/sequent_backend_election_event/e-1/x";
        let page = TrafficPage::new(vec![vec![], vec![]], vec![moved, moved]);
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        assert!(traffic.settle(10_000.0, "the save").is_ok());
        assert_eq!(page.frames.get(), 2);
    }

    #[test]
    fn a_request_that_never_answers_names_its_operation() {
        let page = TrafficPage::new(vec![vec![(EventKind::Request, refresh())]], vec![]);
        let traffic = GraphqlTraffic::new(&page).expect("watching");
        assert_eq!(
            message(traffic.settle(0.0, "opening the contest form")),
            "The admin portal did not settle after opening the contest form: open GraphQL \
             requests ['getOne'], route /sequent_backend_election_event/e-1"
        );
        assert_eq!(page.listening(), 0);
    }

    #[test]
    fn traffic_dropped_without_settling_stops_watching() {
        let page = TrafficPage::new(vec![], vec![]);
        {
            let _traffic = GraphqlTraffic::new(&page).expect("watching");
            assert_eq!(page.listening(), 3);
        }
        assert_eq!(page.listening(), 0);
    }

    #[test]
    fn an_operation_is_named_by_its_body() {
        assert_eq!(
            operation(Some(
                r#"{"operationName":"getOne","query":"query getOne { x }"}"#
            )),
            "getOne"
        );
        assert_eq!(
            operation(Some(
                r#"{"operationName":null,"query":"mutation UpsertArea { x }"}"#
            )),
            "UpsertArea"
        );
        assert_eq!(operation(Some("[1]")), "unnamed operation");
        assert_eq!(operation(None), "unnamed operation");
    }

    // -- the event list's redirect (EventListRedirectTests) ------------------

    const ORIGIN: &str = "http://localhost:3002";

    type Predicate = fn(&str) -> bool;

    /// A page that goes to `lands_on` when a URL is awaited, and records what it waits for.
    struct UrlWaiter {
        url: RefCell<String>,
        lands_on: Option<String>,
        waited: RefCell<Vec<Predicate>>,
        elements: RefCell<Vec<String>>,
    }

    impl Router for UrlWaiter {
        fn address(&self) -> String {
            self.url.borrow().clone()
        }

        fn wait_until(&self, predicate: fn(&str) -> bool, _: f64) -> Result<(), Error> {
            self.waited.borrow_mut().push(predicate);
            if let Some(landed) = &self.lands_on {
                *self.url.borrow_mut() = landed.clone();
            }
            Ok(())
        }

        fn wait_for_element(&self, selector: &str, _: f64) -> Result<(), Error> {
            self.elements.borrow_mut().push(selector.into());
            Ok(())
        }
    }

    fn waiter(path: &str) -> UrlWaiter {
        UrlWaiter {
            url: RefCell::new(format!("{ORIGIN}{path}")),
            lands_on: None,
            waited: RefCell::default(),
            elements: RefCell::default(),
        }
    }

    #[test]
    fn an_event_page_is_an_event_record_route() {
        let list = format!("{ORIGIN}/sequent_backend_election_event");
        assert!(is_event_page(&format!("{list}/e-1")));
        assert!(is_event_page(&format!("{list}/e-1?tabIndex=1")));
        assert!(!is_event_page(&list));
        assert!(!is_event_page(&format!("{list}/")));
        assert!(!is_event_page(&format!("{ORIGIN}/settings")));
        assert!(!is_event_page(&format!("{ORIGIN}/")));
        assert!(is_event_list(&format!("{list}/?page=1")));
    }

    #[test]
    fn on_the_root_or_the_list_the_redirect_to_an_event_is_awaited() {
        for path in [
            "/",
            "/sequent_backend_election_event",
            "/sequent_backend_election_event/",
        ] {
            let page = waiter(path);
            await_event_list_redirect(&page).expect("awaited");
            let waited = page.waited.borrow();
            assert_eq!(waited.len(), 1, "{path}");
            assert!(waited[0](&format!(
                "{ORIGIN}/sequent_backend_election_event/e-1"
            )));
            assert!(!waited[0](&format!(
                "{ORIGIN}/sequent_backend_election_event"
            )));
        }
    }

    #[test]
    fn elsewhere_no_redirect_is_awaited() {
        for path in [
            "/settings",
            "/sequent_backend_election_event/e-1",
            "/sequent_backend_election/x",
        ] {
            let page = waiter(path);
            await_event_list_redirect(&page).expect("nothing to wait for");
            assert!(page.waited.borrow().is_empty(), "{path}");
        }
    }

    /// ElectionEventTabs shows a spinner until its record loads, then
    /// navigates to its own path ("Clean URL on mount"); a sidebar click made
    /// before that is undone by it.
    #[test]
    fn once_on_an_event_page_its_record_is_awaited_before_anything_is_clicked() {
        let mut page = waiter("/");
        page.lands_on = Some(format!("{ORIGIN}/sequent_backend_election_event/e-1"));
        // Landed through the redirect: the URL is awaited, then the event's record.
        await_event_list_redirect(&page).expect("awaited");
        assert_eq!(page.waited.borrow().len(), 1);
        assert_eq!(*page.elements.borrow(), [".events-box"]);
        let page = waiter("/sequent_backend_election_event/e-1?tabIndex=1");
        await_event_list_redirect(&page).expect("awaited");
        assert_eq!(*page.elements.borrow(), [".events-box"]);
        for path in ["/settings", "/sequent_backend_election/x"] {
            let page = waiter(path);
            await_event_list_redirect(&page).expect("nothing to wait for");
            assert!(page.elements.borrow().is_empty(), "{path}");
        }
        let page = waiter("/sequent_backend_election_event/e-1");
        await_event_list_redirect(&page).expect("awaited");
        assert_eq!(*page.elements.borrow(), [".events-box"]);
    }

    // -- screenshots (ScreenshotTests) ---------------------------------------

    const PORTAL: &str = "http://localhost:3002/sequent_backend_candidate/c-1";

    fn edited(source: &str, kind: &str) -> Option<(String, String)> {
        Some((source.into(), kind.into()))
    }

    #[test]
    fn the_capture_is_the_edited_control_not_the_form() {
        let (selector, source) =
            edited_capture(None, edited("type", "field").as_ref(), Some("candidate"))
                .expect("capturable");
        assert_eq!(selector, field_root("type", "form"));
        assert_eq!(source, "type");
    }

    #[test]
    fn a_switch_is_captured_with_its_label() {
        let (selector, _) = edited_capture(
            None,
            edited("presentation.is_category_list", "switch").as_ref(),
            Some("candidate"),
        )
        .expect("capturable");
        assert_eq!(
            selector,
            "form label:has(input[name=\"presentation.is_category_list\"])"
        );
    }

    #[test]
    fn an_area_control_is_captured_in_the_drawer() {
        let (selector, _) =
            edited_capture(None, edited("description", "field").as_ref(), Some("area"))
                .expect("capturable");
        assert!(selector.starts_with(".MuiDrawer-paper form div.MuiFormControl-root"));
    }

    #[test]
    fn a_case_that_changed_nothing_has_no_screenshot() {
        let error = edited_capture(None, None, Some("candidate")).expect_err("nothing changed");
        assert_eq!(
            error.message,
            "No screenshot: no control was changed in this case"
        );
    }

    #[test]
    fn a_keycloak_page_or_a_password_field_is_still_refused() {
        let keycloak = session::capture_refusal(
            "http://keycloak:8090/realms/tenant-t/protocol/openid-connect/auth",
            "http://keycloak:8090/",
            0,
        );
        let password = session::capture_refusal(PORTAL, "", 1);
        for refusal in [keycloak, password] {
            let error = edited_capture(refusal, edited("type", "field").as_ref(), None)
                .expect_err("refused");
            assert!(
                error.message.starts_with("No screenshot: "),
                "{}",
                error.message
            );
        }
        assert_eq!(
            password,
            Some("a password field is on the page"),
            "the reason names the password field"
        );
        assert_eq!(session::capture_refusal(PORTAL, "", 0), None);
    }

    // -- product differences and argument checks -----------------------------

    #[test]
    fn the_candidate_form_saves_with_its_products_permission() {
        // OVCS CandidateDataForm.tsx:95-99; release-10.1 CandidateDataForm.tsx:95.
        assert_eq!(
            save_permission_of("candidate", true).ok(),
            Some("candidate-write")
        );
        assert_eq!(
            save_permission_of("candidate", false).ok(),
            Some("contest-write")
        );
        for (form, permission) in SAVE_PERMISSION {
            assert_eq!(save_permission_of(form, true).ok(), Some(permission));
            if form != "candidate" {
                assert_eq!(save_permission_of(form, false).ok(), Some(permission));
            }
        }
        assert!(save_permission_of("ballot", true).is_err());
    }

    #[derive(Default)]
    struct Quiet {
        logged: Vec<String>,
    }

    impl Case for Quiet {
        fn event_id(&mut self) -> Result<String, Failure> {
            Ok("e-1".into())
        }

        fn stored_id(&mut self, owner: &str) -> Result<String, Failure> {
            Ok(format!("{owner}-id"))
        }

        fn event_name(&mut self) -> Result<String, Failure> {
            Ok("Battery event".into())
        }

        fn tenant_id(&mut self) -> Result<String, Failure> {
            Ok("t-1".into())
        }

        fn info(&mut self, text: String) {
            self.logged.push(text);
        }
    }

    #[test]
    fn arguments_are_checked_before_the_page_is_needed() {
        let mut portal = AdminPortal::default();
        let mut case = Quiet::default();
        assert_eq!(
            portal
                .keep_time_in(&mut case, "Mars/Olympus")
                .expect_err("unknown zone")
                .message,
            "ValueError: Unknown time zone 'Mars/Olympus'"
        );
        assert_eq!(
            portal.turn("x", "up").expect_err("state").message,
            "ValueError: A switch is turned on or off, not 'up'"
        );
        assert_eq!(
            portal.turn_language("es", "up").expect_err("state").message,
            "ValueError: A language is turned on or off, not 'up'"
        );
        assert_eq!(
            portal
                .check_local_time(&mut case, "2026-12-31T10:00:00.000Z", "x")
                .expect_err("no zone")
                .message,
            "AttributeError: 'AdminPortal' object has no attribute 'zone'"
        );
        assert_eq!(
            portal.refuse_election_label().expect_err("no form").message,
            "The election form must be open"
        );
        assert_eq!(
            portal.write("x", "y").expect_err("no page").message,
            "AttributeError: 'NoneType' object has no attribute 'locator'"
        );
        assert!(case.logged.is_empty());
    }

    #[test]
    fn every_page_keyword_is_listed_once() {
        let names: Vec<String> = page_keywords().iter().map(KeywordDef::normalized).collect();
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(names.len(), 41);
        assert_eq!(unique.len(), 41);
    }
}
