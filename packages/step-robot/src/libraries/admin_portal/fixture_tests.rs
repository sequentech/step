// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The page keywords against a real browser and a stand-in admin portal
//! (`testdata/admin.html`), with the stack's records faked.
//!
//! Ignored by default. Start a Playwright run-server whose browser reaches this
//! host's 127.0.0.1 (host network), then:
//!
//! ```text
//! STEP_PWDRIVER_WS=ws://127.0.0.1:39333/ cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --lib admin_portal::fixture_tests -- --ignored
//! ```

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

use super::page::{await_event_list_redirect, sign_in_page, Case};
use super::AdminPortal;
use crate::browser::session;
use crate::browser::{Browser, ContextOptions, Page, Viewport};
use crate::library::Failure;

const VARIABLE: &str = "STEP_PWDRIVER_WS";
const ADMIN: &str = include_str!("testdata/admin.html");
/// `interpret.mjs`'s "admin-form-value".
const FORM_VALUE: &str = r"The .{1,80} form shows .{0,400} for \S+";

const LOGIN: &str = r#"<!doctype html><html><head><title>Sign in</title></head><body>
<form id="kc-form-login" onsubmit="event.preventDefault();
  if (this.username.value === 'admin' && this.password.value === 'synthetic-password') location.href = '/realms/tenant-t/login-actions/otp';
  else document.getElementById('input-error').textContent = 'Invalid username or password.';">
<input name="username"><input type="password" name="password"><button id="kc-login" type="submit">Sign in</button>
<span id="input-error"></span></form></body></html>"#;

const CODE: &str = r#"<!doctype html><html><head><title>Code</title></head><body>
<form id="kc-message-code-login-form" onsubmit="event.preventDefault();
  const code = [...document.querySelectorAll('.otp-input')].map((input) => input.value).join('');
  if (code === '123456') { localStorage.setItem('signed', '1'); location.href = '/'; }">
<div>
<input class="otp-input" maxlength="1"><input class="otp-input" maxlength="1"><input class="otp-input" maxlength="1">
<input class="otp-input" maxlength="1"><input class="otp-input" maxlength="1"><input class="otp-input" maxlength="1">
</div><button id="kc-form-submit" type="submit">Submit</button></form>
<script>
document.querySelectorAll('.otp-input').forEach((input, index, all) => input.addEventListener('input', () => {
  if (all[index + 1]) all[index + 1].focus();
}));
</script></body></html>"#;

type Store = Arc<Mutex<HashMap<String, Map<String, Json>>>>;

/// The GraphQL answer the stand-in Hasura gives: reads return the stored
/// record, writes merge into it; an election label is refused as Hasura's
/// permission check does; the post-save refresh answers late.
fn graphql(store: &Store, body: &[u8]) -> Json {
    let request: Json = serde_json::from_slice(body).unwrap_or(Json::Null);
    let operation = request["operationName"].as_str().unwrap_or_default();
    let query = request["query"].as_str().unwrap_or_default();
    let id = request["variables"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if operation == "Refresh" {
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut records = store.lock().unwrap();
    if query.contains("mutation") {
        let values = request["variables"]["values"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let label = values.get("permission_label").and_then(Json::as_str);
        if operation == "Update_election" && label.is_some_and(|label| !label.is_empty()) {
            return json!({"data": null, "errors": [{"message": "check constraint of an insert/update permission has failed",
                "extensions": {"path": "$.selectionSet.update_sequent_backend_election_by_pk.args._set", "code": "permission-error"}}]});
        }
        records.entry(id).or_default().extend(values);
        return json!({"data": {"affected_rows": 1}});
    }
    json!({"data": {"record": records.get(&id).cloned().map(Json::Object)}})
}

fn answer(mut stream: TcpStream, store: &Store) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    let route = path.split('?').next().unwrap_or("/");
    let (kind, content) = if route == "/v1/graphql" {
        ("application/json", graphql(store, &body).to_string())
    } else if route.starts_with("/realms/tenant-t/protocol/") {
        ("text/html; charset=utf-8", LOGIN.to_string())
    } else if route.starts_with("/realms/tenant-t/login-actions/") {
        ("text/html; charset=utf-8", CODE.to_string())
    } else {
        ("text/html; charset=utf-8", ADMIN.to_string())
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",
        content.len()
    );
}

/// Serves the stand-in portal on 127.0.0.1, one thread per connection; returns its address.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let store: Store = Arc::default();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let store = store.clone();
            std::thread::spawn(move || answer(stream, &store));
        }
    });
    base
}

/// The case's records, as `BatteryElection` would read them from the stack.
#[derive(Default)]
struct Records {
    logged: Vec<String>,
}

impl Case for Records {
    fn event_id(&mut self) -> Result<String, Failure> {
        Ok("e-1".into())
    }

    fn stored_id(&mut self, owner: &str) -> Result<String, Failure> {
        Ok(match owner {
            "election" => "el-1",
            "contest" => "c-1",
            "candidate Alice" => "k-1",
            "area" => "a-1",
            "area South" => "a-2",
            other => panic!("no stored {other}"),
        }
        .into())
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

fn signed_in(browser: &Browser, base: &str) -> Page {
    let context = browser
        .new_context(
            ContextOptions::default()
                .viewport(Viewport {
                    width: 1280,
                    height: 900,
                })
                .locale("en-US"),
        )
        .unwrap();
    let page = context.new_page().unwrap();
    page.set_default_timeout(10_000.0);
    sign_in_page(&page, base, "admin", "synthetic-password", "123456").unwrap();
    await_event_list_redirect(&page).unwrap();
    assert!(
        page.url().ends_with("/sequent_backend_election_event/e-1"),
        "{}",
        page.url()
    );
    page
}

fn ok(result: Result<(), Failure>) {
    if let Err(failure) = result {
        panic!("{}", failure.message);
    }
}

fn refreshed(page: &Page) -> Json {
    page.evaluate("document.body.dataset.refreshed || '0'")
        .unwrap()
}

fn matches(pattern: &str, text: &str) -> bool {
    regex::Regex::new(pattern).unwrap().is_match(text)
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn the_page_keywords_against_a_stand_in_portal() {
    let base = serve();
    let endpoint = std::env::var(VARIABLE).unwrap_or_else(|_| panic!("{VARIABLE} is not set"));
    let browser = Browser::connect(
        &endpoint,
        &[("x-playwright-launch-options", r#"{"headless": true}"#)],
    )
    .unwrap();
    let page = signed_in(&browser, &base);
    let mut portal = AdminPortal {
        page: Some(page.clone()),
        ..AdminPortal::default()
    };
    let mut case = Records::default();

    // A contest: written, saved once its refresh answered, reopened and read.
    ok(portal.open(&mut case, "contest", "contest"));
    assert_eq!(portal.form.as_deref(), Some("contest"));
    ok(portal.write("Council B", "name"));
    assert_eq!(portal.edited, Some(("name".into(), "field".into())));
    ok(portal.save(&mut case));
    assert_eq!(
        refreshed(&page),
        json!("1"),
        "the save settled after its refresh"
    );
    ok(portal.reopen(&mut case));
    ok(portal.check_value(&mut case, "Council B", "name"));
    let wrong = portal
        .check_value(&mut case, "Council C", "name")
        .unwrap_err();
    assert_eq!(
        wrong.message,
        "The contest form shows 'Council B' for name, not 'Council C'"
    );
    assert!(matches(FORM_VALUE, &wrong.message));

    // The election page replaces the event page, both with a Data tab.
    ok(portal.open(&mut case, "election", "election"));
    ok(portal.set_in_form(&[
        ("presentation.is_disabled".into(), "true".into()),
        ("presentation.contests_order".into(), "random".into()),
        (
            "presentation.start_screen_title_policy".into(),
            "election-event".into(),
        ),
    ]));
    assert_eq!(portal.edited, None);
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_form_settings(
        &mut case,
        &[
            ("presentation.is_disabled".into(), "true".into()),
            ("presentation.contests_order".into(), "random".into()),
            (
                "presentation.start_screen_title_policy".into(),
                "election-event".into(),
            ),
        ],
    ));
    let wrong = portal
        .check_form_settings(
            &mut case,
            &[
                ("presentation.is_disabled".into(), "false".into()),
                (
                    "presentation.start_screen_title_policy".into(),
                    "election".into(),
                ),
            ],
        )
        .unwrap_err();
    assert_eq!(
        wrong.message,
        "The election form after reopening: presentation.is_disabled shows 'true', not 'false'; \
         presentation.start_screen_title_policy shows 'another value', not 'election'"
    );
    ok(portal.check_switch(&mut case, "presentation.is_disabled", "on"));
    let already = portal.turn("presentation.is_disabled", "on").unwrap_err();
    assert_eq!(already.message, "presentation.is_disabled is already on");
    ok(portal.write("north", "permission_label"));
    ok(portal.refuse_election_label());

    // The event form: sections, radios, a pinned zone, time zone pickers, JSON.
    ok(portal.keep_time_in(&mut case, "Europe/Madrid"));
    ok(portal.open(&mut case, "event", "event"));
    ok(portal.check_event_channels());
    ok(portal.write("body { color: red; }", "presentation.css"));
    ok(portal.open_section("Privacy"));
    ok(portal.pick("do-not-store", "presentation.network_data_policy"));
    ok(portal.pick_in_group("utc", "event-log-time-zone"));
    ok(portal.choose("warn-and-alert", "presentation.under_vote_policy"));
    ok(portal.turn("presentation.is_category_list", "on"));
    ok(portal.write("[{\"url\": \"u\"}]", "presentation.help_links"));
    ok(portal.write("2027-01-15T10:30", "dates.start"));
    ok(portal.pick_zone("Asia/Tokyo", "Primary time zone"));
    ok(portal.pick_zone("Europe/Madrid", "Additional time zones"));
    ok(portal.pick_zone("America/Argentina/Buenos_Aires", "Additional time zones"));
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_value(&mut case, "body { color: red; }", "presentation.css"));
    ok(portal.check_picked(
        "do-not-store",
        Some("presentation.network_data_policy"),
        None,
    ));
    ok(portal.check_picked("utc", None, Some("event-log-time-zone")));
    let other = portal
        .check_picked("primary", None, Some("event-log-time-zone"))
        .unwrap_err();
    assert_eq!(
        other.message,
        "The event form does not have primary picked in event-log-time-zone"
    );
    ok(portal.check_value(
        &mut case,
        "warn-and-alert",
        "presentation.under_vote_policy",
    ));
    ok(portal.check_switch(&mut case, "presentation.is_category_list", "on"));
    ok(portal.check_json("[{\"url\":   \"u\"}]", "presentation.help_links"));
    ok(portal.check_local_time(&mut case, "2027-01-15T09:30:00.000Z", "dates.start"));
    ok(portal.check_zone("Primary time zone", "Asia/Tokyo"));
    ok(portal.check_zone_list(
        "Additional time zones",
        "Europe/Madrid, America/Argentina/Buenos_Aires",
    ));
    let missing = portal
        .check_zone_list("Additional time zones", "Asia/Tokyo")
        .unwrap_err();
    assert_eq!(
        missing.message,
        "The time zone list 'Additional time zones' shows ['(GMT+01:00) Madrid', \
         '(GMT-03:00) Buenos Aires'], without ['Asia/Tokyo']"
    );

    // A screenshot of the edited control, clear of the app bar.
    ok(portal.write("Battery event", "name"));
    page.evaluate(
        "window.scrollBy(0, document.querySelector('form input[name=\"name\"]').getBoundingClientRect().top - 20)",
    )
    .unwrap();
    ok(portal.screenshot("event-name"));
    let output = tempfile::tempdir().unwrap();
    let published = session::publish_to(output.path(), true);
    assert_eq!(published.len(), 1, "{published:?}");
    assert!(output
        .path()
        .join("admin-screenshots/event-name.png")
        .is_file());
    let top: f64 = serde_json::from_value(
        page.evaluate(
            "document.querySelector('form input[name=\"name\"]').getBoundingClientRect().top",
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        top > 64.0,
        "the field was scrolled below the app bar: {top}"
    );
    portal.edited = None;
    let nothing = portal.screenshot("x").unwrap_err();
    assert_eq!(
        nothing.message,
        "No screenshot: no control was changed in this case"
    );

    // A candidate, reached down the whole tree.
    ok(portal.open(&mut case, "candidate", "candidate Alice"));
    assert_eq!(portal.owner.as_deref(), Some("candidate Alice"));
    ok(portal.turn("presentation.is_write_in", "on"));
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_switch(&mut case, "presentation.is_write_in", "on"));

    // Areas: the drawer closes after its save; reopening checks the node left behind.
    ok(portal.open_area(&mut case, None));
    assert_eq!(portal.owner.as_deref(), Some("area"));
    ok(portal.pick_autocomplete("South", "parent_id"));
    ok(portal.pick_autocomplete("Council district", "area_contest_ids"));
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_autocomplete(&mut case, "parent_id", "South"));
    ok(portal.check_autocomplete_chips(&mut case, "area_contest_ids", "Council district"));
    ok(portal.open_area(&mut case, Some("South")));
    assert_eq!(portal.owner.as_deref(), Some("area South"));
    ok(portal.write("The south", "description"));
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_value(&mut case, "The south", "description"));
    page.evaluate(
        "document.querySelectorAll('.MuiDrawer-paper').forEach((drawer) => drawer.remove())",
    )
    .unwrap();

    ok(portal.ceremony_row(&mut case, "Battery ceremony"));

    // Tenant settings: the Languages tab saves each change at once.
    ok(portal.translated_settings_tab("Integrations"));
    ok(portal.open_settings("languages"));
    ok(portal.turn_language("es", "on"));
    ok(portal.choose_tenant_setting("es", "Default Language"));
    ok(portal.pick_tenant_zone("Europe/Madrid", "Logs time zone"));
    ok(portal.reopen(&mut case));
    ok(portal.check_language("es", "on"));
    ok(portal.check_language("fr", "off"));
    ok(portal.check_tenant_setting_shown("Default Language", "es"));
    ok(portal.check_zone("Logs time zone", "Europe/Madrid"));
    ok(portal.open_settings("look and feel"));
    ok(portal.write("[{\"url\": \"help\"}]", "settings.help_links"));
    ok(portal.save(&mut case));
    ok(portal.reopen(&mut case));
    ok(portal.check_json("[{\"url\": \"help\"}]", "settings.help_links"));
    assert!(case
        .logged
        .iter()
        .any(|line| line == "The settings form was opened again after the portal read sequent_backend_tenant again."));

    page.context().close().unwrap();
    browser.close();
}
