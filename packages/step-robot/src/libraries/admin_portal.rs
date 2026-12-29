// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `AdminPortal`: the battery's administrator in a real browser on the admin
//! portal of the product under test. Ported from
//! `scripts/e2e/robot/battery/admin/AdminPortal.py`.
//!
//! Here: the keywords that author the fixture or read the stack, the email
//! code step's test mode the sign-in uses ([`CodeStep`]), and every selector
//! and pure reading the page keywords need. The keywords that drive the page
//! are in [`page`], and `framing.py` is [`framing`]. Inputs are found by the
//! react-admin `source` they are bound to; `scripts/e2e/robot/battery/admin/README.md` lists
//! every selector with the OVCS file and line it comes from.

pub mod framing;
pub mod page;

#[cfg(test)]
mod fixture_tests;

use std::cell::RefCell;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use regex::Regex;
use serde_json::{json, Map, Value as Json};

use super::battery_election::BatteryElection;
use super::browser::Page;
use super::journeys::client::{tenant_realm, Hasura, Keycloak, StepCli};
use super::journeys::{diagnostics, voting};
use super::product::is_ovcs;
use super::py::{self, assertion, repr, repr_str};
use super::settings::english_name;
use crate::browser::{CdpSession, ElementHandle};
use crate::exec::Ctx;
use crate::library::{Args, Failure, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::value::Value;

pub const OTP_FORM: &str = "#kc-message-code-login-form";
pub const OTP_DIGITS: &str = ".otp-input";
pub const OTP_SUBMIT: &str = "#kc-form-submit";
pub const TOOLBAR: &str = "[role=\"toolbar\"]";
pub const FORM_TOOLBAR: &str = "form [role=\"toolbar\"]";
pub const SAVE: &str = "form [role=\"toolbar\"] button";
/// The permission each form's Save button needs (OVCS).
pub const SAVE_PERMISSION: [(&str, &str); 6] = [
    ("event", "election-event-write"),
    ("election", "election-write"),
    ("contest", "contest-write"),
    ("candidate", "candidate-write"),
    ("area", "area-write"),
    ("settings", "tenant-write"),
];
pub const PORTAL_READY: &str = "#root .layout";
pub const ACCORDION: &str =
    "xpath=ancestor::div[contains(concat(\" \", @class, \" \"), \" MuiAccordion-root \")][1]";
pub const ACCORDION_SUMMARY: &str = ".MuiAccordionSummary-root";
pub const AREA_EDIT: &str = ".edit-area-icon";
pub const AREA_DRAWER: &str = ".MuiDrawer-paper";
pub const SIDEBAR: &str = ".RaSidebar-paper";
pub const TREE_SEARCH: &str = "Search";
pub const SETTINGS_MENU: &str = "a[href=\"/settings\"]";
pub const EVENTS_MENU: &str = "a[href=\"/sequent_backend_election_event\"]";
/// The admin tree, from the event down: form kind and record resource.
pub const TREE: [(&str, &str); 4] = [
    ("event", "sequent_backend_election_event"),
    ("election", "sequent_backend_election"),
    ("contest", "sequent_backend_contest"),
    ("candidate", "sequent_backend_candidate"),
];
/// The tab that holds each form, where it has one.
pub const DATA_TABS: [(&str, &str); 2] = [("event", "Data"), ("election", "Data")];
/// The page that holds a record's tabs (ElectionEventTabs.tsx:707, ElectionTabs.tsx:327).
pub const RECORD_PAGES: [(&str, &str); 2] =
    [("event", ".events-box"), ("election", ".election-box")];
/// The mutation that writes each form's record. The event form sends others
/// first (custom URLs, voter authentication, realm attributes, results
/// website), so the save is this one.
pub const WRITES: [(&str, &str); 6] = [
    (
        "event",
        r"\bupdate_sequent_backend_election_event(_by_pk)?\b",
    ),
    ("election", r"\bupdate_sequent_backend_election(_by_pk)?\b"),
    ("contest", r"\bupdate_sequent_backend_contest(_by_pk)?\b"),
    (
        "candidate",
        r"\bupdate_sequent_backend_candidate(_by_pk)?\b",
    ),
    ("area", r"\bupsert_area\b"),
    ("settings", r"\bupdate_sequent_backend_tenant(_by_pk)?\b"),
];
/// Selectors evaluated inside another element, by scope; none may start with
/// the scope element itself.
pub const SCOPED: [(&str, &[&str]); 3] = [
    ("form", &[TOOLBAR]),
    ("accordion", &[ACCORDION_SUMMARY]),
    ("sidebar", &[SETTINGS_MENU, EVENTS_MENU]),
];
pub const SCREENSHOTS: &str = "admin-screenshots";
pub const APP_BAR: &str = ".MuiAppBar-root";
pub const ACCOUNT: &str = ".MuiAppBar-root .header-actions";
pub const SETTINGS_TABS: [(&str, &str); 3] = [
    ("look and feel", "Look & Feel"),
    ("integrations", "Integrations"),
    ("languages", "LANGUAGES"),
];
pub const ADMIN_LANGUAGES: [&str; 8] = ["en", "es", "cat", "fr", "tl", "gl", "nl", "eu"];
pub const LANGUAGE_SWITCH: &str = "input.MuiSwitch-input";
pub const EVENT_RESOURCE: &str = "/sequent_backend_election_event";
pub const FRAMES: &str =
    "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())))";
pub const POLL_MS: u64 = 100;
pub const QUOTE_LIMIT: usize = 160;
/// What the page shows around the edited form, for a diagnostic.
pub const PAGE_STATE: &str = r#"node => ({
  path: location.pathname,
  edited_form_connected: node.isConnected,
  forms_with_toolbar: [...document.querySelectorAll('form')].filter(f => f.querySelector('[role="toolbar"]')).length,
  tab: (document.querySelector('[role="tab"][aria-selected="true"]') || {}).textContent || '',
  dialogs: [...document.querySelectorAll('[role="dialog"], [role="alertdialog"]')].map(d => d.innerText),
  alerts: [...document.querySelectorAll('[role="alert"], .MuiSnackbar-root')].map(a => a.innerText),
})"#;
const AREA_CONTESTS: &str = "query ($area: uuid!) {
    rows: sequent_backend_area_contest(where: {area_id: {_eq: $area}}) { contest_id }
}";
const CEREMONY_LABELS: &str = "query ($id: uuid!) {
  rows: sequent_backend_keys_ceremony(where: {id: {_eq: $id}}) { permission_label }
}";

fn lookup<'a>(table: &[(&str, &'a str)], key: &str) -> Result<&'a str, Failure> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| *value)
        .ok_or_else(|| py::key_error(key))
}

/// The permission the product's form needs to draw its Save button. Release
/// 10.1 draws the candidate form's Save for contest-write
/// (Candidate/CandidateDataForm.tsx:95, :378).
///
/// # Errors
/// `KeyError` for an unknown form.
pub fn save_permission(form: &str) -> Result<&'static str, Failure> {
    save_permission_of(form, is_ovcs()?)
}

/// [`save_permission`] on OVCS (`ovcs`) or release-10.1.
///
/// # Errors
/// `KeyError` for an unknown form.
pub fn save_permission_of(form: &str, ovcs: bool) -> Result<&'static str, Failure> {
    let permission = lookup(&SAVE_PERMISSION, form)?;
    Ok(if form == "candidate" && !ovcs {
        "contest-write"
    } else {
        permission
    })
}

/// The combobox of the innermost MUI FormControl holding the select's hidden `input[name=<source>]`.
pub fn select_box(source: &str, scope: &str) -> String {
    let holds = format!("input[name=\"{source}\"]");
    format!(
        "{scope} div.MuiFormControl-root:has({holds}):not(:has(div.MuiFormControl-root {holds})) [role=\"combobox\"]"
    )
}

pub fn select_option(source: &str, value: &str) -> String {
    format!("[id=\"menu-{source}\"] li[role=\"option\"][data-value=\"{value}\"]")
}

/// A radio of a group named by its react-admin source.
pub fn bound_radio(source: &str, value: &str) -> String {
    format!("input[type=\"radio\"][name=\"{source}\"][value=\"{value}\"]")
}

/// A radio of an unnamed MUI `RadioGroup`, found by the element that labels the group.
pub fn labelled_radio(label_id: &str, value: &str) -> String {
    format!(
        "[role=\"radiogroup\"][aria-labelledby=\"{label_id}\"] input[type=\"radio\"][value=\"{value}\"]"
    )
}

/// An option of the open menu of a plain MUI Select.
pub fn listbox_option(value: &str) -> String {
    format!("[role=\"listbox\"] li[role=\"option\"][data-value=\"{value}\"]")
}

/// The city part of an IANA zone, as the time zone picker writes it.
pub fn zone_city(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// How a react-admin source is edited: a checkbox is a switch, radios named by
/// the source a radio group, anything else a select.
pub fn control_kind(checkboxes: usize, radios: usize) -> &'static str {
    if checkboxes > 0 {
        "switch"
    } else if radios > 0 {
        "radio"
    } else {
        "select"
    }
}

/// "on" for "true", "off" for "false".
///
/// # Errors
/// `ValueError` for anything else.
pub fn switch_state(value: &str) -> Result<&'static str, Failure> {
    match value {
        "true" => Ok("on"),
        "false" => Ok("off"),
        other => Err(py::value_error(format!(
            "A switch setting is true or false, not {}",
            repr_str(other)
        ))),
    }
}

/// Whether the text a field shows is the expected JSON value, whatever its layout.
pub fn same_json(shown: &str, expected: &str) -> bool {
    match (
        serde_json::from_str::<Json>(shown),
        serde_json::from_str::<Json>(expected),
    ) {
        (Ok(shown), Ok(expected)) => py::eq(&shown, &expected),
        _ => false,
    }
}

/// Hasura rejected the new row's permission check, with no other errors or data.
pub fn permission_refusal(result: &Json) -> bool {
    let errors: Vec<Json> = result
        .get("errors")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    result.get("data").is_none_or(Json::is_null)
        && errors.len() == 1
        && errors[0].pointer("/extensions/code") == Some(&json!("permission-error"))
        && errors[0]
            .get("message")
            .and_then(Json::as_str)
            .is_some_and(|message| {
                message.contains("check constraint of an insert/update permission")
            })
}

fn matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).is_ok_and(|pattern| pattern.is_match(text))
}

/// A GraphQL mutation that writes the record of `form` (see [`WRITES`]).
///
/// # Errors
/// `KeyError` for an unknown form.
pub fn writes_record(
    method: &str,
    url: &str,
    body: Option<&str>,
    form: &str,
) -> Result<bool, Failure> {
    let body = body.unwrap_or_default();
    let write = lookup(&WRITES, form)?;
    Ok(method == "POST"
        && url.contains("/v1/graphql")
        && matches(r"\bmutation\b", body)
        && matches(write, body))
}

fn zone(name: &str) -> Result<Tz, Failure> {
    name.parse::<Tz>()
        .map_err(|_| py::value_error(format!("Unknown time zone {}", repr_str(name))))
}

/// Refuses an unknown zone before the browser is asked to pin it.
///
/// # Errors
/// `ValueError` for an unknown zone.
pub fn check_zone(name: &str) -> Result<(), Failure> {
    zone(name).map(|_| ())
}

fn invalid_isoformat(text: &str) -> Failure {
    py::value_error(format!("Invalid isoformat string: {}", repr_str(text)))
}

/// `datetime.fromisoformat` of a naive date and time.
fn naive(text: &str) -> Result<NaiveDateTime, Failure> {
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(moment) = NaiveDateTime::parse_from_str(text, format) {
            return Ok(moment);
        }
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .ok_or_else(|| invalid_isoformat(text))
}

/// What a datetime-local input shows for a stored instant in `zone`.
///
/// # Errors
/// An unknown zone or an instant that is not ISO 8601.
pub fn local_minutes(instant: &str, zone_name: &str) -> Result<String, Failure> {
    let text = instant.replace('Z', "+00:00");
    let moment = DateTime::parse_from_rfc3339(&text)
        .or_else(|_| DateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M%:z"))
        .map_err(|_| invalid_isoformat(&text))?;
    Ok(moment
        .with_timezone(&zone(zone_name)?)
        .format("%Y-%m-%dT%H:%M")
        .to_string())
}

/// The instant `new Date(local).toISOString()` gives for a datetime-local value
/// in `zone`. A repeated local time is its first occurrence and a skipped one
/// keeps the offset before the change, as Python's `zoneinfo` reads them.
///
/// # Errors
/// An unknown zone or a local time that is not ISO 8601.
pub fn stored_instant(local: &str, zone_name: &str) -> Result<String, Failure> {
    let (moment, tz) = (naive(local)?, zone(zone_name)?);
    let instant = match tz.from_local_datetime(&moment) {
        chrono::LocalResult::Single(at) | chrono::LocalResult::Ambiguous(at, _) => {
            at.with_timezone(&Utc)
        }
        chrono::LocalResult::None => {
            let before = tz
                .offset_from_utc_datetime(&(moment - chrono::Duration::hours(3)))
                .fix();
            Utc.from_utc_datetime(
                &(moment - chrono::Duration::seconds(i64::from(before.local_minus_utc()))),
            )
        }
    };
    Ok(instant.format("%Y-%m-%dT%H:%M:%S.000Z").to_string())
}

/// React-admin names an autocomplete's input after its source.
pub fn autocomplete_input(source: &str, scope: &str) -> String {
    format!("{scope} input[role=\"combobox\"][name=\"{source}\"]")
}

pub fn autocomplete_chips(source: &str, scope: &str) -> String {
    format!("{scope} .MuiAutocomplete-root:has(input[role=\"combobox\"][name=\"{source}\"]) .MuiChip-label")
}

/// The edit icon of the Areas list row whose name column reads `name` (Area/ListArea.tsx:236, :311).
pub fn area_edit(name: &str) -> String {
    format!("tr:has(.area-name:text-is(\"{name}\")) {AREA_EDIT}")
}

/// Adds an area to an import document: a copy of its first area, with a new
/// id, no parent, no annotations and no contests. Returns its index.
///
/// # Errors
/// `ValueError` when the name is taken; the document without areas.
pub fn add_area(document: &mut Json, name: &str) -> Result<usize, Failure> {
    let areas = py::list_mut(py::at_mut(document, "areas")?)?;
    if areas
        .iter()
        .any(|area| area.get("name") == Some(&json!(name)))
    {
        return Err(py::value_error(format!(
            "The fixture already has an area named {}",
            repr_str(name)
        )));
    }
    let mut area = areas
        .first()
        .cloned()
        .ok_or_else(|| Failure::fail("IndexError: list index out of range"))?;
    for (key, value) in [
        ("id", json!(py::uuid4())),
        ("name", json!(name)),
        ("parent_id", Json::Null),
        ("annotations", json!({})),
    ] {
        py::set(&mut area, key, value)?;
    }
    areas.push(area);
    Ok(areas.len() - 1)
}

pub fn bound_input(source: &str) -> String {
    format!("input[name=\"{source}\"], textarea[name=\"{source}\"]")
}

/// The innermost MUI FormControl holding the field bound to `source`: its label and control.
pub fn field_root(source: &str, scope: &str) -> String {
    let holds = bound_input(source);
    let nested = holds
        .split(',')
        .map(|part| format!("div.MuiFormControl-root {}", part.trim()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{scope} div.MuiFormControl-root:has({holds}):not(:has({nested}))")
}

/// What a screenshot of an edited control shows: a switch with its label, or the field's root.
pub fn edited_control(source: &str, kind: &str, scope: &str) -> String {
    if kind == "switch" {
        format!("{scope} label:has(input[name=\"{source}\"])")
    } else {
        field_root(source, scope)
    }
}

pub fn tree_link(resource: &str, record_id: &str) -> String {
    format!("a[href=\"/{resource}/{record_id}\"]")
}

/// The tree levels clicked, from the event down, to reach a form.
///
/// # Errors
/// `ValueError` for a form outside the tree.
pub fn tree_levels(form: &str) -> Result<&'static [(&'static str, &'static str)], Failure> {
    TREE.iter()
        .position(|(kind, _)| *kind == form)
        .map(|index| &TREE[..=index])
        .ok_or_else(|| py::value_error(format!("{} is not in list", repr_str(form))))
}

/// The label MUI's `FormControlLabel` wraps around a react-admin `BooleanInput`'s switch.
pub fn switch_label(source: &str) -> String {
    format!("form label:has(input[name=\"{source}\"])")
}

/// The router shows `href`'s page, possibly with a tab segment after it.
pub fn on_route(path: &str, href: &str) -> bool {
    let (path, href) = (path.trim_end_matches('/'), href.trim_end_matches('/'));
    path == href || path.starts_with(&format!("{href}/"))
}

/// A GraphQL query (not a mutation) that names the record's table and id.
pub fn reads_record(
    method: &str,
    url: &str,
    body: Option<&str>,
    table: &str,
    record: &str,
) -> bool {
    let body = body.unwrap_or_default();
    method == "POST"
        && url.contains("/v1/graphql")
        && !body.contains("mutation")
        && body.contains(table)
        && body.contains(record)
}

fn path_of(url: &str) -> String {
    url::Url::parse(url).map_or_else(
        |_| {
            let rest = url.split(['?', '#']).next().unwrap_or_default();
            rest.split_once("://")
                .map_or(rest, |(_, after)| {
                    after.find('/').map_or("", |at| &after[at..])
                })
                .to_string()
        },
        |parsed| parsed.path().to_string(),
    )
}

/// The Election Events list route itself, not an event's own page under it.
pub fn is_event_list(url: &str) -> bool {
    path_of(url).trim_end_matches('/') == EVENT_RESOURCE
}

/// An election event's own page: the list route followed by a record id.
pub fn is_event_page(url: &str) -> bool {
    let path = path_of(url);
    path.strip_prefix(&format!("{EVENT_RESOURCE}/"))
        .is_some_and(|rest| !rest.trim_matches('/').is_empty())
}

/// On the root or the Election Events list the administrator is sent on to an
/// event (App.tsx:150-155, ElectionEventList.tsx:84-95), which must be awaited.
pub fn awaits_event_redirect(url: &str) -> bool {
    path_of(url) == "/" || is_event_list(url)
}

/// `scheme://netloc` of an address.
pub fn admin_origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let netloc = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{scheme}://{netloc}")
}

/// A page on the admin portal's origin, not a Keycloak realm page.
pub fn on_admin_portal(url: &str, origin: &str) -> bool {
    admin_origin(url) == origin && !path_of(url).contains("/realms/")
}

/// Tokens and credentials ([`diagnostics::redact`]), then identifiers, addresses and long numbers.
pub fn redact(text: &str) -> String {
    static PATTERNS: std::sync::LazyLock<[Regex; 3]> = std::sync::LazyLock::new(|| {
        [
            Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
                .expect("uuid"),
            Regex::new(r"[\w.+-]+@[\w-]+(\.[\w-]+)+").expect("email"),
            Regex::new(r"\d{4,}").expect("number"),
        ]
    });
    let text = diagnostics::redact(text);
    let text = PATTERNS[0].replace_all(&text, "<id>");
    let text = PATTERNS[1].replace_all(&text, "<email>");
    PATTERNS[2].replace_all(&text, "<n>").into_owned()
}

/// Page text for a diagnostic: redacted whole, then cut, so a cut never keeps part of a secret.
pub fn quote(text: &str, limit: usize) -> String {
    redact(&text.split_whitespace().collect::<Vec<_>>().join(" "))
        .chars()
        .take(limit)
        .collect()
}

/// A diagnostic of the page around the edited form ([`PAGE_STATE`]).
pub fn describe_page(seen: &Json) -> String {
    let text = |key: &str| seen.get(key).map_or_else(|| "None".into(), py::str);
    let tab = seen
        .get("tab")
        .filter(|tab| !super::settings::is_falsy(tab))
        .map_or_else(|| "none".into(), py::str);
    let mut parts = vec![
        format!("route {}", redact(&text("path"))),
        if seen
            .get("edited_form_connected")
            .is_some_and(|value| !super::settings::is_falsy(value))
        {
            "edited form still on the page".into()
        } else {
            "edited form gone".into()
        },
        format!("{} form(s) with a toolbar", text("forms_with_toolbar")),
        format!("selected tab {}", repr_str(&quote(&tab, QUOTE_LIMIT))),
    ];
    for kind in ["dialogs", "alerts"] {
        let texts: Vec<String> = seen
            .get(kind)
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|item| quote(&py::str(item), QUOTE_LIMIT))
            .collect();
        parts.push(if texts.is_empty() {
            format!("no {kind}")
        } else {
            format!("{kind}: {}", py::repr_list(&texts))
        });
    }
    parts.join("; ")
}

thread_local! {
    /// The email code step's mode before the first sign-in of the run.
    static NORMAL_MODE: RefCell<Option<Json>> = const { RefCell::new(None) };
}

/// The settings of Keycloak's authenticator config representation: `config["config"]`,
/// where the email code step keeps `test-mode` and `test-mode-code`.
fn email_code_settings(config: &mut Json) -> Result<&mut Map<String, Json>, Failure> {
    py::object(py::at_mut(config, "config")?, "config[\"config\"]")
}

/// The tenant's email code step put in its test mode for one sign-in, as the
/// stack bootstrap enrolls it; [`CodeStep::restore`] puts the mode back. The
/// driver's sign-in keyword wraps the Keycloak login in it, as the Python
/// `_one_time_codes` context manager does.
pub struct CodeStep {
    keycloak: Keycloak,
    path: String,
    config: Json,
    original: Json,
}

impl CodeStep {
    /// Turns on the test mode and returns the code it accepts.
    ///
    /// # Errors
    /// When Keycloak refuses.
    pub fn test_mode() -> Result<(Self, String), Failure> {
        let mut keycloak = Keycloak::new();
        let mut config = voting::email_otp_config(&mut keycloak)?;
        let path = format!(
            "{}/authentication/config/{}",
            tenant_realm()?,
            py::str(py::at(&config, "id")?)
        );
        let settings = email_code_settings(&mut config)?;
        let original = settings
            .get("test-mode")
            .cloned()
            .unwrap_or_else(|| json!("false"));
        NORMAL_MODE.with(|normal| {
            normal
                .borrow_mut()
                .get_or_insert_with(|| original.clone())
                .clone()
        });
        let code = settings
            .get("test-mode-code")
            .map_or_else(|| "123456".into(), py::str);
        settings.insert("test-mode".into(), json!("true"));
        keycloak.admin("PUT", &path, Some(&config), &[204])?;
        Ok((
            Self {
                keycloak,
                path,
                config,
                original,
            },
            code,
        ))
    }

    /// Puts back the mode seen when the test mode was turned on.
    ///
    /// # Errors
    /// When Keycloak refuses.
    pub fn restore(mut self) -> Result<(), Failure> {
        email_code_settings(&mut self.config)?.insert("test-mode".into(), self.original);
        self.keycloak
            .admin("PUT", &self.path, Some(&self.config), &[204])?;
        Ok(())
    }
}

/// The library's state. `page` is the administrator's page; the page keywords
/// set `form`, `owner`, `edited`, `area_node` and `zone` as the Python
/// attributes of the same names.
#[derive(Default)]
pub struct AdminPortal {
    pub page: Option<Page>,
    /// The open form: event, election, contest, candidate, area or settings.
    pub form: Option<String>,
    /// The stored owner of the open form's record ("contest", "candidate Alice", "area X").
    pub owner: Option<String>,
    /// The edited control: `(source, kind)`.
    pub edited: Option<(String, String)>,
    /// The area drawer's form element, kept to see it leave after the save.
    pub area_node: Option<ElementHandle>,
    /// The zone the page keeps time in, set by "the admin browser keeps time in".
    pub zone: Option<String>,
    /// The driver session that keeps the zone pinned.
    pub zone_session: Option<CdpSession>,
    /// The key ceremony started by name.
    pub ceremony_id: Option<String>,
}

impl Library for AdminPortal {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn no_attribute(name: &str) -> Failure {
    Failure::fail(format!(
        "AttributeError: 'AdminPortal' object has no attribute '{name}'"
    ))
}

fn case<T>(
    ctx: &mut Ctx<'_>,
    f: impl FnOnce(&mut BatteryElection, &mut Ctx<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    ctx.with_library::<BatteryElection, _>("BatteryElection", f)?
}

fn kw_start_ceremony(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    let identifier = case(ctx, |election, ctx| {
        let event = election.event()?;
        let (_, output) = election.step(
            ctx,
            &[
                "start-key-ceremony",
                "--election-event-id",
                &event,
                "--threshold",
                "2",
                "--name",
                &name,
                "--automatic",
            ],
            true,
        )?;
        let identifier = StepCli::last_id(&output)?;
        election.completed(
            ctx,
            "sequent_backend_keys_ceremony",
            &identifier,
            "Automatic key ceremony",
            600,
        )?;
        Ok(identifier)
    })?;
    ctx.on::<AdminPortal>(|me, _| {
        me.ceremony_id = Some(identifier);
        Ok(Value::None)
    })
}

fn kw_ceremony_labels(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
    let id = ctx
        .with_this::<AdminPortal, _>(|me, _| me.ceremony_id.clone())?
        .ok_or_else(|| no_attribute("ceremony_id"))?;
    let ceremony = py::single(Hasura::admin()?.rows(CEREMONY_LABELS, json!({"id": id}))?)?;
    let labels = py::at(&ceremony, "permission_label")?;
    if *labels != json!([]) {
        return Err(assertion(format!(
            "Expected no permission labels, got {}",
            repr(labels)
        )));
    }
    Ok(Value::None)
}

fn kw_fixture_area(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    // A second area of the imported event, with no parent and no contests.
    let name = args.string("name")?;
    case(ctx, |election, _| add_area(&mut election.document, &name))?;
    Ok(Value::None)
}

fn kw_pinned_instant(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (owner, path, local) = (
        args.string("owner")?,
        args.string("path")?,
        args.string("local")?,
    );
    let zone = ctx
        .with_this::<AdminPortal, _>(|me, _| me.zone.clone())?
        .ok_or_else(|| no_attribute("zone"))?;
    let instant = stored_instant(&local, &zone)?;
    case(ctx, |election, ctx| {
        election.check_stored(ctx, &owner, &path, &json!(instant))
    })?;
    Ok(Value::None)
}

fn kw_area_parent(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, parent) = (args.string("name")?, args.string("parent")?);
    let rows = case(ctx, |election, _| {
        election.stored_rows("area", "id name parent_id")
    })?;
    let child = py::single(
        rows.iter()
            .filter(|row| row.get("name") == Some(&json!(name)))
            .collect(),
    )?;
    let parent_id = rows
        .iter()
        .rev()
        .find(|row| row.get("name") == Some(&json!(parent)))
        .map(|row| py::at(row, "id"))
        .transpose()?
        .ok_or_else(|| py::key_error(&parent))?;
    let actual = py::at(child, "parent_id")?;
    if actual != parent_id {
        return Err(assertion(format!(
            "The stored area {name} has the parent id {}, not {parent}'s",
            py::str(actual)
        )));
    }
    ctx.info(format!("The stored area {name} has the parent {parent}."));
    Ok(Value::None)
}

/// Comma-separated names, trimmed and sorted.
fn sorted_names(names: &str) -> Vec<String> {
    let mut names: Vec<String> = names
        .split(',')
        .map(|name| name.trim().to_string())
        .collect();
    names.sort();
    names
}

fn kw_area_contests(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let (name, names) = (args.string("name")?, args.string("names")?);
    let (areas, contests) = case(ctx, |election, _| {
        Ok((
            election.stored_rows("area", "id name")?,
            election.stored_rows("contest", "id presentation")?,
        ))
    })?;
    let area = py::single(
        areas
            .into_iter()
            .filter(|row| row.get("name") == Some(&json!(name)))
            .collect(),
    )?;
    let links = Hasura::admin()?.rows(AREA_CONTESTS, json!({"area": py::at(&area, "id")?}))?;
    let mut linked = Vec::new();
    for link in &links {
        let contest_id = py::at(link, "contest_id")?;
        let contest = contests
            .iter()
            .rev()
            .find(|row| row.get("id") == Some(contest_id))
            .ok_or_else(|| py::key_error(&py::str(contest_id)))?;
        linked.push(english_name(contest).unwrap_or(Json::Null));
    }
    linked.sort_by_key(py::str);
    let expected = sorted_names(&names);
    if linked != expected.iter().map(|name| json!(name)).collect::<Vec<_>>() {
        return Err(assertion(format!(
            "The stored area {name} is linked to {}, not {}",
            repr(&Json::Array(linked)),
            py::repr_list(&expected)
        )));
    }
    ctx.info(format!(
        "The stored area {name} is linked to {}.",
        expected.join(", ")
    ));
    Ok(Value::None)
}

fn kw_restore_code_step(_: &mut Ctx<'_>, _: &Args) -> KwResult {
    // Put back the mode seen before the first sign-in, in case a case stopped inside one.
    let Some(normal) = NORMAL_MODE.with(|normal| normal.borrow().clone()) else {
        return Ok(Value::None);
    };
    let mut keycloak = Keycloak::new();
    let mut config = voting::email_otp_config(&mut keycloak)?;
    let settings = email_code_settings(&mut config)?;
    if settings.get("test-mode") != Some(&normal) {
        settings.insert("test-mode".into(), normal);
        let path = format!(
            "{}/authentication/config/{}",
            tenant_realm()?,
            py::str(py::at(&config, "id")?)
        );
        keycloak.admin("PUT", &path, Some(&config), &[204])?;
    }
    Ok(Value::None)
}

/// The library definition.
pub fn library() -> LibraryDef {
    let mut keywords = vec![
        KeywordDef::native(
            "the administrator starts an automatic key ceremony named \"${name}\"",
            &[],
            kw_start_ceremony,
        ),
        KeywordDef::native(
            "the ceremony should be available without a permission label",
            &[],
            kw_ceremony_labels,
        ),
        KeywordDef::native("the fixture adds the area \"${name}\"", &[], kw_fixture_area),
        KeywordDef::native(
            "the stored ${owner} setting \"${path}\" should be the instant of ${local} in the pinned zone",
            &[],
            kw_pinned_instant,
        ),
        KeywordDef::native(
            "the stored area ${name} should have the parent ${parent}",
            &[],
            kw_area_parent,
        ),
        KeywordDef::native(
            "the stored area ${name} should be linked to the contests ${names}",
            &[],
            kw_area_contests,
        ),
        KeywordDef::native(
            "the sign-in code step is back to its normal mode",
            &[],
            kw_restore_code_step,
        ),
    ];
    keywords.extend(page::page_keywords());
    LibraryDef {
        name: "AdminPortal".into(),
        scope: Scope::Test,
        create: || Box::new(AdminPortal::default()),
        keywords,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "http://127.0.0.1:3002";
    const URL: &str = "http://localhost:3002/v1/graphql";

    #[test]
    fn the_code_step_mode_is_written_in_the_authenticator_settings() {
        // Keycloak refuses a representation with unknown top-level fields.
        let mut config =
            json!({"id": "c1", "alias": "email-otp", "config": {"test-mode": "false"}});
        email_code_settings(&mut config)
            .unwrap()
            .insert("test-mode".into(), json!("true"));
        assert_eq!(
            config,
            json!({"id": "c1", "alias": "email-otp", "config": {"test-mode": "true"}})
        );
        let mut bare = json!({"id": "c1"});
        assert_eq!(
            email_code_settings(&mut bare).unwrap_err().message,
            "KeyError: 'config'"
        );
    }

    #[test]
    fn selectors_are_bound_to_the_react_admin_source() {
        assert_eq!(
            select_box("presentation.elections_order", "form"),
            "form div.MuiFormControl-root:has(input[name=\"presentation.elections_order\"])\
             :not(:has(div.MuiFormControl-root input[name=\"presentation.elections_order\"])) [role=\"combobox\"]"
        );
        assert!(select_box("description", ".MuiDrawer-paper form")
            .starts_with(".MuiDrawer-paper form "));
        assert_eq!(
            select_option("presentation.under_vote_policy", "warn-and-alert"),
            "[id=\"menu-presentation.under_vote_policy\"] li[role=\"option\"][data-value=\"warn-and-alert\"]"
        );
        assert_eq!(
            bound_input("type"),
            "input[name=\"type\"], textarea[name=\"type\"]"
        );
        assert_eq!(
            bound_radio("presentation.network_data_policy", "do-not-store"),
            "input[type=\"radio\"][name=\"presentation.network_data_policy\"][value=\"do-not-store\"]"
        );
        assert_eq!(
            labelled_radio("event-log-time-zone", "primary"),
            "[role=\"radiogroup\"][aria-labelledby=\"event-log-time-zone\"] input[type=\"radio\"][value=\"primary\"]"
        );
        assert_eq!(
            listbox_option("force-default"),
            "[role=\"listbox\"] li[role=\"option\"][data-value=\"force-default\"]"
        );
        assert_eq!(
            autocomplete_input("parent_id", ".MuiDrawer-paper form"),
            ".MuiDrawer-paper form input[role=\"combobox\"][name=\"parent_id\"]"
        );
        assert_eq!(
            autocomplete_chips("area_contest_ids", ".MuiDrawer-paper form"),
            ".MuiDrawer-paper form .MuiAutocomplete-root:has(input[role=\"combobox\"][name=\"area_contest_ids\"]) .MuiChip-label"
        );
        assert_eq!(
            area_edit("Robot second area"),
            "tr:has(.area-name:text-is(\"Robot second area\")) .edit-area-icon"
        );
        assert_eq!(
            field_root("x", "form"),
            "form div.MuiFormControl-root:has(input[name=\"x\"], textarea[name=\"x\"])\
             :not(:has(div.MuiFormControl-root input[name=\"x\"], div.MuiFormControl-root textarea[name=\"x\"]))"
        );
        assert_eq!(SAVE, "form [role=\"toolbar\"] button");
    }

    /// The selector checks of SelectorTests and AddressTests in test_admin_portal.py
    /// the tests above leave out.
    #[test]
    fn selectors_avoid_what_react_admin_derives() {
        let selector = select_box("presentation.under_vote_policy", "form");
        assert!(!selector.contains("mui-component-select"), "{selector}");
        assert!(!selector.contains("ra-input-"), "{selector}");
        assert!(!SAVE.contains("RaToolbar-root"));
        assert_eq!(TOOLBAR, "[role=\"toolbar\"]");
        assert_eq!(FORM_TOOLBAR, "form [role=\"toolbar\"]");
        let forms: std::collections::BTreeSet<&str> =
            SAVE_PERMISSION.iter().map(|(form, _)| *form).collect();
        assert_eq!(
            forms,
            [
                "event",
                "election",
                "contest",
                "candidate",
                "area",
                "settings"
            ]
            .into()
        );
    }

    #[test]
    fn no_scoped_selector_starts_with_its_own_scope_element() {
        let link = tree_link("sequent_backend_election", "e-1");
        for (scope, selectors) in SCOPED {
            let element = match scope {
                "form" => "form",
                "accordion" => ".MuiAccordion-root",
                _ => SIDEBAR,
            };
            let extra = if scope == "sidebar" {
                vec![link.as_str()]
            } else {
                vec![]
            };
            for selector in selectors.iter().copied().chain(extra) {
                let first = selector.split_whitespace().next().unwrap_or_default();
                assert!(!first.starts_with(element), "{scope}: {selector}");
            }
        }
    }

    #[test]
    fn a_form_is_reached_from_the_event_down() {
        assert_eq!(
            tree_link("sequent_backend_contest", "c-1"),
            "a[href=\"/sequent_backend_contest/c-1\"]"
        );
        let kinds = |form| {
            tree_levels(form)
                .expect("in tree")
                .iter()
                .map(|(kind, _)| *kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds("event"), vec!["event"]);
        assert_eq!(
            kinds("candidate"),
            vec!["event", "election", "contest", "candidate"]
        );
        assert!(tree_levels("area").is_err());
        assert_eq!(SAVE_PERMISSION.len(), 6);
        assert_eq!(
            lookup(&SAVE_PERMISSION, "candidate").ok(),
            Some("candidate-write")
        );
    }

    #[test]
    fn portal_addresses() {
        assert_eq!(admin_origin("http://127.0.0.1:3002/x?y=1"), ORIGIN);
        assert!(on_admin_portal(
            &format!("{ORIGIN}/sequent_backend_election_event"),
            ORIGIN
        ));
        assert!(!on_admin_portal("http://keycloak:8090/realms/t/x", ORIGIN));
        assert!(!on_admin_portal(
            &format!("{ORIGIN}/realms/t/login"),
            ORIGIN
        ));
        assert!(is_event_list(&format!(
            "{ORIGIN}/sequent_backend_election_event/"
        )));
        assert!(!is_event_list(&format!(
            "{ORIGIN}/sequent_backend_election_event/e-1"
        )));
        assert!(is_event_page(&format!(
            "{ORIGIN}/sequent_backend_election_event/e-1"
        )));
        assert!(!is_event_page(&format!(
            "{ORIGIN}/sequent_backend_election_event/"
        )));
        assert!(awaits_event_redirect(&format!("{ORIGIN}/")));
        assert!(!awaits_event_redirect(&format!("{ORIGIN}/settings")));
        assert!(on_route(
            "/sequent_backend_election_event/e-1/2",
            "/sequent_backend_election_event/e-1"
        ));
        assert!(on_route(
            "/sequent_backend_election_event/e-1/",
            "/sequent_backend_election_event/e-1"
        ));
        assert!(!on_route(
            "/sequent_backend_election_event/e-12",
            "/sequent_backend_election_event/e-1"
        ));
        assert!(!on_route(
            "/sequent_backend_election/x",
            "/sequent_backend_election_event/e-1"
        ));
    }

    #[test]
    fn reads_and_writes_of_the_record() {
        let read = r#"{"query":"query { sequent_backend_contest(where: {id: {_eq: $id}}) { id } }","variables":{"id":"c-1"}}"#;
        assert!(reads_record(
            "POST",
            URL,
            Some(read),
            "sequent_backend_contest",
            "c-1"
        ));
        let save = r#"{"query":"mutation { update_sequent_backend_contest_by_pk }","variables":{"id":"c-1"}}"#;
        assert!(!reads_record(
            "POST",
            URL,
            Some(save),
            "sequent_backend_contest",
            "c-1"
        ));
        assert!(!reads_record(
            "POST",
            URL,
            None,
            "sequent_backend_contest",
            "c-1"
        ));
        let body = |text: &str| format!("{{\"query\":\"{text}\"}}");
        let writes =
            |text: &str, form| writes_record("POST", URL, Some(&body(text)), form).expect("form");
        let event =
            "mutation { update_sequent_backend_election_event(where: {}) { affected_rows } }";
        assert!(writes(event, "event"));
        assert!(!writes(event, "election"));
        assert!(writes(
            "mutation { update_sequent_backend_contest_by_pk(pk_columns: {}) { id } }",
            "contest"
        ));
        assert!(!writes(
            "mutation SetCustomUrls { set_custom_urls(key: login) { success } }",
            "event"
        ));
        assert!(!writes(
            "query { update_sequent_backend_tenant }",
            "settings"
        ));
        assert!(writes(
            "mutation UpsertArea($id: String) { upsert_area(id: $id) { id } }",
            "area"
        ));
    }

    #[test]
    fn only_the_new_rows_permission_check_counts() {
        let error = json!({"message": "check constraint of an insert/update permission has failed",
                           "extensions": {"code": "permission-error"}});
        assert!(permission_refusal(&json!({"errors": [error]})));
        let mut other = error.clone();
        other["message"] = json!("some other permission");
        let mut code = error.clone();
        code["extensions"] = json!({"code": "validation-failed"});
        for result in [
            json!({}),
            json!({"errors": []}),
            json!({"errors": [error, error]}),
            json!({"errors": [error], "data": {}}),
            json!({"errors": [other]}),
            json!({"errors": [code]}),
        ] {
            assert!(!permission_refusal(&result), "{result}");
        }
    }

    #[test]
    fn controls_and_values() {
        assert_eq!(zone_city("Asia/Tokyo"), "Tokyo");
        assert_eq!(zone_city("America/Argentina/Buenos_Aires"), "Buenos Aires");
        assert_eq!(control_kind(1, 0), "switch");
        assert_eq!(control_kind(0, 2), "radio");
        assert_eq!(control_kind(0, 0), "select");
        assert_eq!(switch_state("true").ok(), Some("on"));
        assert_eq!(switch_state("false").ok(), Some("off"));
        assert!(switch_state("yes").is_err());
        assert!(same_json(
            "[\n  {\n    \"url\": \"u\"\n  }\n]",
            "[{\"url\": \"u\"}]"
        ));
        assert!(!same_json("[{\"url\": \"v\"}]", "[{\"url\": \"u\"}]"));
        assert!(!same_json("not json", "[{\"url\": \"u\"}]"));
    }

    #[test]
    fn pinned_zone_times() {
        assert_eq!(
            local_minutes("2026-12-31T10:00:00.000Z", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2026-12-31T11:00")
        );
        assert_eq!(
            local_minutes("2027-07-15T10:00:00.000Z", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2027-07-15T12:00")
        );
        assert_eq!(
            stored_instant("2027-01-15T10:30", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2027-01-15T09:30:00.000Z")
        );
        assert_eq!(
            stored_instant("2027-07-15T10:30", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2027-07-15T08:30:00.000Z")
        );
        // The spring gap keeps the winter offset; the autumn repeat is its first occurrence.
        assert_eq!(
            stored_instant("2027-03-28T02:30", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2027-03-28T01:30:00.000Z")
        );
        assert_eq!(
            stored_instant("2027-10-31T02:30", "Europe/Madrid")
                .ok()
                .as_deref(),
            Some("2027-10-31T00:30:00.000Z")
        );
        assert!(check_zone("Mars/Olympus").is_err());
        assert!(stored_instant("tomorrow", "Europe/Madrid").is_err());
    }

    #[test]
    fn a_new_area_copies_the_first_without_parent_or_contests() {
        let mut document = json!({
            "areas": [{"id": "a1", "name": "Council district", "parent_id": null,
                       "annotations": {"weight": 2}, "presentation": {}}],
            "area_contests": [{"id": "l1", "area_id": "a1", "contest_id": "c1"}],
        });
        let index = add_area(&mut document, "Robot second area").expect("added");
        let added = &document["areas"][index];
        assert_eq!(added["name"], "Robot second area");
        assert_ne!(added["id"], "a1");
        assert_eq!(added["parent_id"], Json::Null);
        assert_eq!(added["annotations"], json!({}));
        assert_eq!(document["area_contests"].as_array().map(Vec::len), Some(1));
        assert_eq!(document["areas"][0]["annotations"], json!({"weight": 2}));
        assert!(add_area(&mut document, "Council district").is_err());
    }

    #[test]
    fn diagnostics_are_redacted_before_they_are_cut() {
        assert_eq!(
            redact("event 0b5e7c4a-1f2d-4e3b-9a8c-7d6e5f4a3b2c of ab@example.invalid at 123456"),
            "event <id> of <email> at <n>"
        );
        let jwt = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJzeW50aGV0aWMifQ.c3ludGhldGljLXNpZ25hdHVyZQ";
        let quoted = quote(&format!("{} {jwt} tail", "x".repeat(150)), QUOTE_LIMIT);
        assert!(quoted.chars().count() <= QUOTE_LIMIT);
        assert!(!quoted.contains("eyJ"));
        let seen = json!({"path": "/sequent_backend_election_event/0b5e7c4a-1f2d-4e3b-9a8c-7d6e5f4a3b2c",
                          "edited_form_connected": true, "forms_with_toolbar": 1, "tab": "Data",
                          "dialogs": ["Leave? 1234"], "alerts": []});
        let text = describe_page(&seen);
        assert!(
            text.contains("/sequent_backend_election_event/<id>"),
            "{text}"
        );
        assert!(text.contains("edited form still on the page"));
        assert!(text.contains("dialogs: ['Leave? <n>']"), "{text}");
        assert!(text.contains("no alerts"));
        assert!(text.contains("selected tab 'Data'"));
    }
}

/// The cases of test_admin_portal.py the consolidated tests above lack.
#[cfg(test)]
mod more {
    use std::ffi::OsStr;

    use super::*;
    use crate::test_support::in_child;

    const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJzeW50aGV0aWMifQ.c3ludGhldGljLXNpZ25hdHVyZQ";
    const URL: &str = "http://localhost:3002/v1/graphql";

    fn bearer() -> String {
        format!("Bearer {}", "synthetic".repeat(4))
    }

    fn body(text: &str) -> String {
        format!("{{\"query\":\"{text}\"}}")
    }

    /// From `AddressTests.test_the_ovcs_candidate_form_saves_with_candidate_write`.
    #[test]
    fn the_ovcs_candidate_form_saves_with_candidate_write() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("ovcs"))];
        if !in_child(
            module_path!(),
            "the_ovcs_candidate_form_saves_with_candidate_write",
            &env,
        ) {
            return;
        }
        assert_eq!(save_permission("candidate").unwrap(), "candidate-write");
        assert_eq!(save_permission("contest").unwrap(), "contest-write");
    }

    /// From `AddressTests.test_the_release_candidate_form_saves_with_contest_write`
    /// (release-10.1 CandidateDataForm.tsx:95).
    #[test]
    fn the_release_candidate_form_saves_with_contest_write() {
        let env = [("STEP_E2E_PRODUCT", OsStr::new("release-10.1"))];
        if !in_child(
            module_path!(),
            "the_release_candidate_form_saves_with_contest_write",
            &env,
        ) {
            return;
        }
        assert_eq!(save_permission("candidate").unwrap(), "contest-write");
        for (form, permission) in SAVE_PERMISSION {
            if form != "candidate" {
                assert_eq!(save_permission(form).unwrap(), permission, "{form}");
            }
        }
    }

    /// From `ToggleTests.test_a_boolean_input_is_clicked_through_its_label_from_the_page`.
    #[test]
    fn a_boolean_input_is_clicked_through_its_label_from_the_page() {
        assert_eq!(
            switch_label("presentation.is_category_list"),
            "form label:has(input[name=\"presentation.is_category_list\"])"
        );
    }

    /// From `LeaveForTheEventListTests.test_only_the_event_list_route_itself_is_the_list_view`.
    #[test]
    fn only_the_event_list_route_itself_is_the_list_view() {
        let list = "http://localhost:3002/sequent_backend_election_event";
        assert!(is_event_list(list));
        assert!(is_event_list(&format!("{list}/?page=1")));
        assert!(!is_event_list(&format!("{list}/e-1")));
        assert!(!is_event_list("http://localhost:3002/settings"));
    }

    /// From `RedactionTests.test_token_shapes_are_masked_by_the_shared_diagnostics_redaction`.
    #[test]
    fn token_shapes_are_masked_by_the_shared_diagnostics_redaction() {
        let text = redact(&format!("token {JWT} header {}", bearer()));
        assert!(!text.contains("eyJ"), "{text}");
        assert!(!text.contains("synthetic"), "{text}");
        assert!(text.contains("<redacted token>"), "{text}");
    }

    /// From `RedactionTests.test_a_quote_is_redacted_before_it_is_cut`.
    #[test]
    fn a_quote_is_redacted_before_it_is_cut() {
        let quoted = quote(&format!("{} {JWT} tail", "x".repeat(150)), QUOTE_LIMIT);
        assert!(quoted.chars().count() <= QUOTE_LIMIT);
        assert!(!quoted.contains("eyJ"));
        assert!(quoted.ends_with("<redacted"), "{quoted}");
    }

    /// From `RedactionTests.test_the_page_description_masks_a_token_in_a_dialog`.
    #[test]
    fn the_page_description_masks_a_token_in_a_dialog() {
        let seen = json!({"path": "/x", "edited_form_connected": false, "forms_with_toolbar": 0,
                          "tab": "", "dialogs": [format!("Session {JWT}")], "alerts": [bearer()]});
        let text = describe_page(&seen);
        assert!(!text.contains("eyJ"), "{text}");
        assert!(!text.contains("synthetic"), "{text}");
    }

    /// From `ReopenTests.test_a_mutation_or_another_record_is_not_a_fresh_read`.
    #[test]
    fn a_mutation_or_another_record_is_not_a_fresh_read() {
        let save = "{\"query\":\"mutation { update_sequent_backend_contest_by_pk }\",\"variables\":{\"id\":\"c-1\"}}";
        let other =
            "{\"query\":\"query { sequent_backend_contest }\",\"variables\":{\"id\":\"c-2\"}}";
        assert!(!reads_record(
            "POST",
            URL,
            Some(save),
            "sequent_backend_contest",
            "c-1"
        ));
        assert!(!reads_record(
            "POST",
            URL,
            Some(other),
            "sequent_backend_contest",
            "c-1"
        ));
        assert!(!reads_record(
            "POST",
            URL,
            None,
            "sequent_backend_contest",
            "c-1"
        ));
    }

    /// From `SaveMutationTests.test_other_mutations_of_the_event_form_are_not_its_save`.
    #[test]
    fn other_mutations_of_the_event_form_are_not_its_save() {
        for text in [
            "mutation SetCustomUrls { set_custom_urls(key: login) { success } }",
            "mutation { manage_election_event_realm_attributes { id } }",
        ] {
            assert!(
                !writes_record("POST", URL, Some(&body(text)), "event").unwrap(),
                "{text}"
            );
        }
    }

    /// From `SaveMutationTests.test_tenant_screens_save_the_tenant_row`.
    #[test]
    fn tenant_screens_save_the_tenant_row() {
        let text = body("mutation { update_sequent_backend_tenant(where: {}) { affected_rows } }");
        assert!(writes_record("POST", URL, Some(&text), "settings").unwrap());
    }

    /// From `FixtureAreaTests.test_a_new_area_copies_the_first_with_a_new_id_and_no_parent_or_contests`:
    /// the new area is appended and the links are untouched.
    #[test]
    fn a_new_area_is_appended_and_the_links_are_untouched() {
        let mut document = json!({
            "areas": [{"id": "a1", "name": "Council district", "parent_id": null,
                       "annotations": {"weight": 2}, "presentation": {}}],
            "area_contests": [{"id": "l1", "area_id": "a1", "contest_id": "c1"}],
        });
        let index = add_area(&mut document, "Robot second area").unwrap();
        assert_eq!(index, 1);
        let names: Vec<&Json> = document["areas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| &a["name"])
            .collect();
        assert_eq!(
            names,
            [&json!("Council district"), &json!("Robot second area")]
        );
        assert_eq!(
            document["area_contests"],
            json!([{"id": "l1", "area_id": "a1", "contest_id": "c1"}])
        );
    }
}
