// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The browser driver against a real Playwright run-server.
//!
//! Ignored by default. Start a run-server whose browser reaches this host's
//! 127.0.0.1 (host network), then:
//!
//! ```text
//! STEP_PWDRIVER_WS=ws://127.0.0.1:39333/ cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --test browser_driver -- --ignored
//! ```
//!
//! The test serves its own pages from a thread on 127.0.0.1.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::rc::Rc;

use serde_json::{json, Value};
use step_robot::browser::session::{self, RequestLog, Shot};
use step_robot::browser::{
    Arg, Browser, Check, Click, ContextOptions, Error, EventKind, Filter, Goto, LoadState, Page,
    PageEvent, Press, Request, RoleOptions, Screenshot, TextMatch, UrlMatch, Viewport, Wait,
    WaitFor, WaitForUrl, WaitState, PLAYWRIGHT_VERSION,
};

const VARIABLE: &str = "STEP_PWDRIVER_WS";

/// The pattern `election-test-explorer/interpret.mjs` classifies timeouts by.
const INTERPRET: &str = r"(?i)TimeoutError: (?:Locator|Page|Frame|ElementHandle)\.\w+: Timeout \d+ms exceeded|could not be clicked within|None of .{1,200} appeared within|did not settle after|did not appear after";

const BALLOT: &str = r#"<!doctype html>
<html lang="en"><head><title>Ballot list</title>
<style>
  body { margin: 0; font: 16px sans-serif; }
  .tall { height: 3000px; }
  .MuiBackdrop-root { position: fixed; inset: 0; background: rgba(0,0,0,.2); }
  #secret { background: #c00; color: #fff; width: 300px; height: 60px; }
</style></head>
<body>
<header class="MuiAppBar-root"><h1 class="MuiTypography-root MuiTypography-h1">Council election</h1>
  <nav><a href="/second?code=abc">Next page</a> <a id="dl" href="/download">Download results</a></nav>
</header>
<main>
  <div id="secret" class="auditable-ballot-data">ballot 90505c8a-23a9-4cdf-a26b-4e19f6a097d5</div>
  <ul class="MuiList-root" role="list">
    <li class="MuiListItem-root election-item"><span class="election-title">Council "A"</span>
      <button class="MuiButton-root css-1x2y3z" type="button">Click to vote</button></li>
    <li class="MuiListItem-root election-item"><span class="election-title">Mayor</span>
      <button class="MuiButton-root" type="button" disabled>Click to vote</button></li>
  </ul>
  <fieldset class="MuiFormControl-root"><legend>Council</legend>
    <label class="MuiFormControlLabel-root"><span class="MuiCheckbox-root"><input class="PrivateSwitchBase-input" type="checkbox" value="alice"></span><span class="MuiTypography-root candidate-title">Alice</span></label>
    <label class="MuiFormControlLabel-root"><span class="MuiCheckbox-root"><input class="PrivateSwitchBase-input" type="checkbox" value="bob"></span><span class="MuiTypography-root candidate-title">Bob</span></label>
  </fieldset>
  <div role="radiogroup" aria-label="Language">
    <label><input type="radio" name="lang" value="en" checked>English</label>
    <label><input type="radio" name="lang" value="es">Español</label>
  </div>
  <label for="name">Voter name</label><input id="name" name="name" value="initial">
  <select id="pick" aria-label="Pick"><option value="en">English</option><option value="es">Español</option></select>
  <button id="load" type="button">Load data</button>
  <button id="later" type="button">Show later</button>
  <button id="hide" type="button">Hide banner</button>
  <div id="banner" role="alert">Data loaded</div>
  <div id="result"></div>
  <div class="MuiDialog-root" role="presentation">
    <div role="dialog" aria-labelledby="dialog-title" class="MuiDialog-paper">
      <h2 id="dialog-title">Cast your ballot?</h2>
      <p>Your selections for 11111111-2222-3333-4444-555555555555 are final.</p>
      <button type="button" class="MuiButton-root">Cast</button>
    </div>
  </div>
  <div class="tall"></div>
  <div id="bottom">The end</div>
</main>
<script>
  document.getElementById("load").addEventListener("click", async () => {
    const answer = await fetch("/v1/graphql", {method: "POST", headers: {"content-type": "application/json"},
      body: JSON.stringify({operationName: "GetVoterStatus", variables: {electionEventId: "x"}})});
    const data = await fetch("/publication/summary.json");
    document.getElementById("result").textContent = `graphql ${answer.status} json ${data.status}`;
  });
  document.getElementById("later").addEventListener("click", () => setTimeout(() => {
    const late = document.createElement("p"); late.id = "late"; late.textContent = "ready";
    document.body.appendChild(late);
  }, 200));
  document.getElementById("hide").addEventListener("click", () => setTimeout(() => {
    document.getElementById("banner").style.display = "none";
  }, 200));
</script>
</body></html>"#;

const SECOND: &str = r#"<!doctype html><html><head><title>Second</title></head><body>
<h1>Second page</h1><form><label>Password <input type="password" name="password"></label></form></body></html>"#;

const DOWNLOAD: &str = r#"{"tally": [1, 2, 3]}"#;

/// Serves the fixture pages on 127.0.0.1, one connection at a time; returns the base URL.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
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
            let (status, kind, extra, content): (&str, &str, &str, String) = match route {
                "/" => ("200 OK", "text/html; charset=utf-8", "", BALLOT.into()),
                "/second" => ("200 OK", "text/html", "", SECOND.into()),
                "/download" => (
                    "200 OK",
                    "application/json",
                    "Content-Disposition: attachment; filename=\"results.json\"\r\n",
                    DOWNLOAD.into(),
                ),
                "/v1/graphql" => (
                    "200 OK",
                    "application/json",
                    "",
                    json!({"errors": [{"message": "Could not verify JWT", "extensions": {"code": "invalid-jwt"}}], "data": null})
                        .to_string(),
                ),
                "/publication/summary.json" => ("200 OK", "application/json", "", r#"{"ok": true}"#.into()),
                "/api/echo" => ("200 OK", "text/plain", "", "echo body".into()),
                _ => ("404 Not Found", "text/plain", "", "missing".into()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{content}",
                content.len()
            );
        }
    });
    base
}

fn endpoint() -> String {
    std::env::var(VARIABLE)
        .unwrap_or_else(|_| panic!("{VARIABLE} names the Playwright run-server, ws://host:port/"))
}

fn timed_out(error: &Error) -> bool {
    regex::Regex::new(INTERPRET)
        .unwrap()
        .is_match(&error.to_string())
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn the_driver_against_a_run_server() {
    let base = serve();
    let browser = Browser::connect(
        &endpoint(),
        &[("x-playwright-launch-options", r#"{"headless": true}"#)],
    )
    .unwrap();
    assert!(!browser.version().is_empty());
    assert_eq!(PLAYWRIGHT_VERSION, "1.65.3");
    let context = browser
        .new_context(
            ContextOptions::default()
                .viewport(Viewport {
                    width: 1280,
                    height: 900,
                })
                .locale("en-US")
                .accept_downloads(true),
        )
        .unwrap();
    let page = context.new_page().unwrap();
    page.set_default_timeout(5_000.0);

    navigation(&page, &base);
    locators(&page);
    actions(&page);
    waits(&page);
    events(&page, &base);
    errors(&page, &base);
    input_and_screenshots(&page, &base);
    session_helpers(&page, &base);

    let tz = context.new_cdp_session(&page).unwrap();
    tz.send(
        "Emulation.setTimezoneOverride",
        json!({"timezoneId": "Pacific/Auckland"}),
    )
    .unwrap();
    assert_eq!(
        page.evaluate("Intl.DateTimeFormat().resolvedOptions().timeZone")
            .unwrap(),
        json!("Pacific/Auckland")
    );

    let api = page
        .request()
        .get(&format!("{base}/api/echo?token=x"))
        .unwrap();
    assert_eq!(api.status(), 200);
    assert_eq!(api.body().unwrap(), b"echo body");

    let madrid = browser
        .new_context(ContextOptions::default().timezone_id("Europe/Madrid"))
        .unwrap();
    let there = madrid.new_page().unwrap();
    assert_eq!(
        there
            .evaluate("Intl.DateTimeFormat().resolvedOptions().timeZone")
            .unwrap(),
        json!("Europe/Madrid")
    );
    madrid.close().unwrap();

    page.close().unwrap();
    let closed = page.title().unwrap_err();
    assert!(closed.is_target_closed(), "{closed}");
    assert!(
        closed.to_string().starts_with(
            "TargetClosedError: Page.title: Target page, context or browser has been closed"
        ),
        "{closed}"
    );
    context.close().unwrap();
    browser.close();
    assert!(!browser.is_connected());
}

fn navigation(page: &Page, base: &str) {
    let response = page.goto(&format!("{base}/")).unwrap().unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.ok());
    assert_eq!(
        response.headers().get("content-type").map(String::as_str),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(page.url(), format!("{base}/"));
    assert_eq!(page.title().unwrap(), "Ballot list");
    assert_eq!(page.main_frame().url(), page.url());
    page.reload_with(Goto::default().wait_until(LoadState::DomContentLoaded))
        .unwrap();
    page.wait_for_url(UrlMatch::Glob(format!("{base}/")))
        .unwrap();
    page.wait_for_url(UrlMatch::predicate(|url| url.ends_with('/')))
        .unwrap();
    page.set_viewport_size(Viewport {
        width: 1024,
        height: 768,
    })
    .unwrap();
    assert_eq!(
        page.evaluate("[innerWidth, innerHeight]").unwrap(),
        json!([1024, 768])
    );
    page.set_viewport_size(Viewport {
        width: 1280,
        height: 900,
    })
    .unwrap();
}

fn locators(page: &Page) {
    // The MUI-like role tree.
    let cast = page.get_by_role("dialog", &RoleOptions::name("Cast your ballot?"));
    assert_eq!(cast.count().unwrap(), 1);
    assert_eq!(
        cast.get_by_role("button", &RoleOptions::exact_name("Cast"))
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        page.get_by_role("checkbox", &RoleOptions::default())
            .count()
            .unwrap(),
        2
    );
    assert_eq!(
        page.get_by_role("checkbox", &RoleOptions::exact_name("Alice"))
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        page.get_by_role("radio", &RoleOptions::name("english"))
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        page.get_by_role("radio", &RoleOptions::exact_name("english"))
            .count()
            .unwrap(),
        0
    );
    assert_eq!(
        page.get_by_role("listitem", &RoleOptions::default())
            .count()
            .unwrap(),
        2
    );
    let enabled = RoleOptions {
        name: Some("Click to vote".into()),
        disabled: Some(false),
        ..RoleOptions::default()
    };
    assert_eq!(page.get_by_role("button", &enabled).count().unwrap(), 1);
    assert_eq!(page.get_by_text("Alice", true).count().unwrap(), 1);
    assert_eq!(page.get_by_text("alic", false).count().unwrap(), 1);
    assert_eq!(
        page.get_by_label("Voter name", true).input_value().unwrap(),
        "initial"
    );
    assert_eq!(
        page.locator("fieldset")
            .get_by_label("Bob", true)
            .count()
            .unwrap(),
        1
    );

    let council = page.locator_with(
        ".election-item",
        Filter::default().has(
            page.locator(".election-title")
                .filter(Filter::default().has_text(TextMatch::trimmed_exact("Council \"A\""))),
        ),
    );
    assert_eq!(council.count().unwrap(), 1);
    assert!(council.locator("button").is_enabled().unwrap());
    let mayor = page
        .locator(".election-item")
        .filter(Filter::default().has_text(TextMatch::regex_flags("^\\s*mayor", "i")));
    assert!(mayor.locator("button").is_disabled().unwrap());
    assert_eq!(
        page.locator(".election-item")
            .filter(Filter::default().has_not_text("Mayor"))
            .count()
            .unwrap(),
        1
    );
    assert_eq!(
        page.locator(".election-item")
            .first()
            .locator(".election-title")
            .inner_text()
            .unwrap(),
        "Council \"A\""
    );
    assert_eq!(
        page.locator(".election-item")
            .last()
            .locator(".election-title")
            .inner_text()
            .unwrap(),
        "Mayor"
    );
    assert!(page
        .locator(".election-item")
        .nth(1)
        .chain(&page.locator("button"))
        .is_disabled()
        .unwrap());
    let all = page.locator(".candidate-title").all().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].text_content().unwrap().as_deref(), Some("Bob"));
    assert_eq!(
        page.locator(".candidate-title").all_inner_texts().unwrap(),
        ["Alice", "Bob"]
    );
    assert_eq!(
        page.locator(".election-title").all_text_contents().unwrap(),
        ["Council \"A\"", "Mayor"]
    );
    assert_eq!(
        page.locator("xpath=//h1").inner_text().unwrap(),
        "Council election"
    );
    assert_eq!(
        page.locator("#name")
            .get_attribute("name")
            .unwrap()
            .as_deref(),
        Some("name")
    );
    assert_eq!(
        page.locator("#name").get_attribute("missing").unwrap(),
        None
    );
    assert!(page.locator("#banner").is_visible().unwrap());
    assert!(page.locator("#nothing").is_hidden().unwrap());
    assert!(!page.locator("#nothing").is_visible().unwrap());
    assert_eq!(
        page.locator("#secret").evaluate("e => e.tagName").unwrap(),
        json!("DIV")
    );
    assert_eq!(
        page.locator("#secret")
            .evaluate_with("(e, n) => e.id + n", 2)
            .unwrap(),
        json!("secret2")
    );
    assert_eq!(
        page.locator(".candidate-title")
            .evaluate_all("ee => ee.length")
            .unwrap(),
        json!(2)
    );
    let box_ = page.locator("#secret").bounding_box().unwrap().unwrap();
    assert_eq!((box_.width, box_.height), (300.0, 60.0));
}

fn actions(page: &Page) {
    let alice = page.get_by_role("checkbox", &RoleOptions::exact_name("Alice"));
    alice.check().unwrap();
    assert!(alice.is_checked().unwrap());
    alice
        .uncheck_with(Check::default().timeout(2_000.0))
        .unwrap();
    assert!(!alice.is_checked().unwrap());
    page.get_by_text("Bob", true).click().unwrap();
    assert!(page
        .get_by_role("checkbox", &RoleOptions::exact_name("Bob"))
        .is_checked()
        .unwrap());
    page.get_by_role("radio", &RoleOptions::name("Español"))
        .check()
        .unwrap();
    assert!(page.locator("input[value=es]").is_checked().unwrap());

    let name = page.locator("#name");
    name.fill("Ana").unwrap();
    assert_eq!(name.input_value().unwrap(), "Ana");
    name.clear().unwrap();
    assert_eq!(name.input_value_with(Wait::ms(1_000.0)).unwrap(), "");
    name.press_sequentially("Bo").unwrap();
    name.type_text("b").unwrap();
    name.press_with("Shift+KeyY", Press::default().delay(10.0))
        .unwrap();
    assert_eq!(name.input_value().unwrap(), "BobY");
    name.press("ControlOrMeta+A").unwrap();
    name.press("Backspace").unwrap();
    page.keyboard().type_text("typed").unwrap();
    page.keyboard().press("Enter").unwrap();
    assert_eq!(name.input_value().unwrap(), "typed");
    assert_eq!(
        page.locator("#pick").select_option(&["Español"]).unwrap(),
        ["es"]
    );
    assert_eq!(page.locator("#pick").input_value().unwrap(), "es");

    page.locator("#bottom")
        .scroll_into_view_if_needed()
        .unwrap();
    assert!(page.evaluate("scrollY").unwrap().as_f64().unwrap() > 0.0);
    page.mouse().move_to(10.0, 10.0).unwrap();
    page.mouse().wheel(0.0, -5000.0).unwrap();
    page.wait_for_function("() => scrollY === 0", None, Wait::ms(2_000.0))
        .unwrap()
        .dispose()
        .unwrap();
}

fn waits(page: &Page) {
    page.locator("#later").click().unwrap();
    page.locator("#late")
        .wait_for_with(WaitFor::default().state(WaitState::Attached))
        .unwrap();
    page.locator("#late").wait_for().unwrap();
    let late = page.locator("#late").element_handle().unwrap();
    assert_eq!(
        page.evaluate_with("e => e.textContent", Arg::from(&late))
            .unwrap(),
        json!("ready")
    );
    page.wait_for_function(
        "e => e.isConnected && e.textContent === 'ready'",
        Some(Arg::from(&late)),
        Wait::ms(2_000.0),
    )
    .unwrap();
    assert_eq!(
        page.evaluate_with("s => document.querySelectorAll(s).length", ".election-item")
            .unwrap(),
        json!(2)
    );
    page.evaluate("document.getElementById('late').remove()")
        .unwrap();
    page.locator("#late")
        .wait_for_with(WaitFor::default().state(WaitState::Detached))
        .unwrap();
    late.dispose().unwrap();
    page.locator("#hide").click().unwrap();
    page.locator("#banner")
        .wait_for_with(WaitFor::default().state(WaitState::Hidden).timeout(2_000.0))
        .unwrap();
    page.evaluate("document.getElementById('banner').style.display = ''")
        .unwrap();
    page.wait_for_timeout(50.0).unwrap();
}

fn events(page: &Page, base: &str) {
    // Listeners and the request log.
    let seen: Rc<RefCell<Vec<Request>>> = Rc::default();
    let sink = seen.clone();
    let listener = page
        .on(EventKind::Request, move |event| {
            if let PageEvent::Request(request) = event {
                sink.borrow_mut().push(request.clone());
            }
        })
        .unwrap();
    let finished: Rc<RefCell<usize>> = Rc::default();
    let count = finished.clone();
    let done = page
        .on(EventKind::RequestFinished, move |_| {
            *count.borrow_mut() += 1
        })
        .unwrap();
    let mut log = RequestLog::new(page).unwrap();
    let graphql = page
        .expect_response(
            |response| response.url().ends_with("/v1/graphql"),
            Some(5_000.0),
            || page.locator("#load").click(),
        )
        .unwrap();
    assert_eq!(graphql.status(), 200);
    assert_eq!(graphql.request().method(), "POST");
    assert_eq!(
        graphql.request().post_data_json().unwrap()["operationName"],
        json!("GetVoterStatus")
    );
    assert_eq!(
        graphql.json().unwrap()["errors"][0]["extensions"]["code"],
        json!("invalid-jwt")
    );
    page.locator("#result")
        .filter(Filter::default().has_text("json 200"))
        .wait_for()
        .unwrap();
    log.stop();
    page.remove_listener(&listener).unwrap();
    page.remove_listener(&done).unwrap();
    assert_eq!(
        log.summary(),
        "GetVoterStatus 2xx errors=true (jwt), JSON file 2xx errors=n/a"
    );
    let seen = seen.borrow();
    let described: Vec<String> = seen
        .iter()
        .map(|r| format!("{} {}", r.method(), r.resource_type()))
        .collect();
    assert_eq!(described, ["POST fetch", "GET fetch"]);
    assert_eq!(&seen[0], graphql.request());
    assert_ne!(&seen[1], graphql.request());
    assert!(*finished.borrow() >= 2);

    // A download, saved through the server's stream.
    let download = page
        .expect_download(None, || page.locator("#dl").click())
        .unwrap();
    assert_eq!(download.suggested_filename(), "results.json");
    let folder = tempfile::tempdir().unwrap();
    let saved = folder.path().join("nested/results.json");
    download.save_as(&saved).unwrap();
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), DOWNLOAD);

    // A main-frame navigation.
    let main = page.main_frame();
    let navigated = page
        .expect_event(
            EventKind::FrameNavigated,
            move |event| matches!(event, PageEvent::FrameNavigated(frame) if *frame == main && frame.url().contains("/second")),
            Some(5_000.0),
            || page.get_by_role("link", &RoleOptions::name("Next page")).click(),
        )
        .unwrap();
    assert!(matches!(navigated, PageEvent::FrameNavigated(_)));
    page.wait_for_url_with(
        "**/second?code=abc",
        WaitForUrl::default().wait_until(LoadState::Load),
    )
    .unwrap();
    assert_eq!(page.title().unwrap(), "Second");
    page.goto(&format!("{base}/")).unwrap();
}

fn errors(page: &Page, base: &str) {
    let missing = page
        .locator("#missing")
        .click_with(Click::default().timeout(300.0))
        .unwrap_err();
    assert!(missing.is_timeout());
    let text = missing.to_string();
    assert!(
        text.starts_with("TimeoutError: Locator.click: Timeout 300ms exceeded.\nCall log:\n"),
        "{text}"
    );
    assert!(text.contains("waiting for locator(\"#missing\")"), "{text}");
    assert!(timed_out(&missing));

    let strict = page.locator(".election-item").click().unwrap_err();
    let text = strict.to_string();
    assert!(
        text.starts_with("Locator.click: Error: strict mode violation: locator(\".election-item\") resolved to 2 elements:"),
        "{text}"
    );

    let url = page
        .wait_for_url_with("**/nowhere", WaitForUrl::default().timeout(500.0))
        .unwrap_err();
    assert_eq!(
        url.to_string(),
        "TimeoutError: Page.wait_for_url: Timeout 500ms exceeded.\n=========================== logs ===========================\nwaiting for navigation to \"**/nowhere\" until \"load\"\n============================================================"
    );
    assert!(timed_out(&url));

    let event = page
        .expect_event(
            EventKind::FrameNavigated,
            |_| true,
            Some(300.0),
            || Ok::<(), Error>(()),
        )
        .unwrap_err();
    assert!(event.to_string().starts_with(
        "TimeoutError: Page.expect_event: Timeout 300ms exceeded while waiting for event \"framenavigated\""
    ));

    // Navigations seen while waiting are logged without their query.
    page.evaluate("setTimeout(() => { location.href = '/second?code=secret' }, 100)")
        .unwrap();
    let error = page
        .wait_for_url_with(
            UrlMatch::predicate(|url| url.contains("/never")),
            WaitForUrl::default().timeout(1_500.0),
        )
        .unwrap_err();
    let text = error.to_string();
    assert!(
        text.starts_with("TimeoutError: Page.wait_for_url: Timeout 1500ms exceeded.\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "waiting for navigation until \"load\"\n  navigated to \"{base}/second\""
        )),
        "{text}"
    );
    assert!(!text.contains("secret"), "{text}");

    let thrown = page
        .evaluate("() => { throw new Error('boom') }")
        .unwrap_err();
    assert!(
        thrown.to_string().starts_with("Page.evaluate: Error: boom"),
        "{thrown}"
    );

    let closed_port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let failed = page
        .goto(&format!("http://127.0.0.1:{closed_port}/"))
        .unwrap_err();
    assert!(
        failed
            .to_string()
            .starts_with("Page.goto: net::ERR_CONNECTION_REFUSED"),
        "{failed}"
    );
    // Chromium then shows its error page; wait for it before navigating again.
    page.wait_for_url(UrlMatch::predicate(|url| url.starts_with("chrome-error:")))
        .unwrap();
    page.goto(&format!("{base}/")).unwrap();
}

fn input_and_screenshots(page: &Page, base: &str) {
    let plain = page.screenshot(Screenshot::default()).unwrap();
    assert!(plain.starts_with(b"\x89PNG"));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("masked.png");
    let masked = page
        .screenshot(
            Screenshot::default()
                .path(path.clone())
                .mask(vec![page.locator("#secret")])
                .mask_color("#9e9e9e"),
        )
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), masked);
    assert_ne!(plain, masked);
    let element = page
        .locator("#secret")
        .screenshot(Screenshot::default().kind("jpeg"))
        .unwrap();
    assert!(element.starts_with(&[0xff, 0xd8]));
    let bad = page
        .screenshot(Screenshot::default().path(folder.path().join("x.gif")))
        .unwrap_err();
    assert!(bad.to_string().contains("unsupported mime type"), "{bad}");
    page.set_content("<p>content set</p>").unwrap();
    assert_eq!(page.locator("p").inner_text().unwrap(), "content set");
    page.goto(&format!("{base}/")).unwrap();
}

fn session_helpers(page: &Page, base: &str) {
    assert_eq!(session::path_of(page), "/");
    assert_eq!(
        session::first_visible(
            page,
            &[("nothing", "#nothing"), ("banner", "#banner")],
            2_000.0
        )
        .unwrap(),
        "banner"
    );
    let none = session::first_visible(page, &[("code", "#otp")], 300.0).unwrap_err();
    assert!(
        regex::Regex::new(INTERPRET)
            .unwrap()
            .is_match(&none.message),
        "{}",
        none.message
    );

    let ambiguous = session::the_one(
        &page.locator("[role=dialog], .election-item"),
        "The open dialog",
    )
    .unwrap_err();
    assert_eq!(
        ambiguous.message,
        "The open dialog matched 3 elements: li \"\", li \"\", dialog \"Cast your ballot?\""
    );
    assert_eq!(
        session::texts_by_role(page, "button", Some("Click to vote")).unwrap(),
        ["Click to vote", "Click to vote"]
    );
    assert!(session::shows_text(page, "Mayor", true).unwrap());
    assert!(!session::shows_text(page, "Governor", true).unwrap());

    let shown = session::shown(page, ".election-item button");
    assert!(
        shown.starts_with(
            "{\"path\": \"/\", \"viewport\": [1280, 900], \"matches\": [{\"disabled\": false"
        ),
        "{shown}"
    );
    assert!(
        shown.contains("div.MuiDialog-root: Cast your ballot? Your selections for <id> are final."),
        "{shown}"
    );

    page.evaluate("document.querySelector('.MuiDialog-root').style.cssText = 'position:fixed;inset:0;z-index:9'").unwrap();
    let blocked = session::click(
        page,
        ".election-item:first-child button",
        "The ballot card",
        600.0,
    )
    .unwrap_err();
    assert!(
        blocked
            .message
            .starts_with("The ballot card could not be clicked within 0s; the page shows {"),
        "{}",
        blocked.message
    );
    assert!(
        !blocked.message.contains("\"on_top\": \"itself\""),
        "{}",
        blocked.message
    );
    assert!(regex::Regex::new(INTERPRET)
        .unwrap()
        .is_match(&blocked.message));
    page.evaluate("document.querySelector('.MuiDialog-root').remove()")
        .unwrap();
    session::click(
        page,
        ".election-item:first-child button",
        "The ballot card",
        2_000.0,
    )
    .unwrap();

    session::screenshot(
        page,
        "browser/evidence",
        Shot {
            mask: &["#secret"],
            ..Shot::default()
        },
    )
    .unwrap();
    let element = page.locator("#secret");
    session::screenshot(
        page,
        "browser/diagnostic",
        Shot {
            element: Some(&element),
            keep_on_failure: true,
            ..Shot::default()
        },
    )
    .unwrap();
    let ambiguous = session::screenshot(
        page,
        "browser/x",
        Shot {
            mask: &[".election-item"],
            ..Shot::default()
        },
    )
    .unwrap_err();
    assert_eq!(
        ambiguous.message,
        "Screenshot browser/x refused: cannot mask .election-item"
    );
    let output = tempfile::tempdir().unwrap();
    let logged = session::publish_to(output.path(), true);
    assert_eq!(logged, ["browser/evidence<br><a href=\"browser/evidence.png\"><img src=\"browser/evidence.png\" width=\"640\"></a>"]);
    assert!(std::fs::read(output.path().join("browser/evidence.png"))
        .unwrap()
        .starts_with(b"\x89PNG"));
    assert!(!output.path().join("browser/diagnostic.png").exists());

    page.goto(&format!("{base}/second")).unwrap();
    let refused = session::screenshot(page, "browser/login", Shot::default()).unwrap_err();
    assert_eq!(
        refused.message,
        "Screenshot browser/login refused: a password field is on the page"
    );
    assert_eq!(session::login_error(page).unwrap(), "none");
    page.goto(&format!("{base}/")).unwrap();
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn the_session_shares_one_browser_and_gives_fresh_contexts() {
    std::env::set_var("PORTAL_BROWSER_WS_ENDPOINT", endpoint());
    let base = serve();
    let first = session::new_page().unwrap();
    first.goto(&format!("{base}/")).unwrap();
    first
        .evaluate("localStorage.setItem('voter', 'x')")
        .unwrap();
    let second = session::new_page().unwrap();
    second.goto(&format!("{base}/")).unwrap();
    assert_eq!(
        second.evaluate("localStorage.getItem('voter')").unwrap(),
        Value::Null
    );
    assert_eq!(
        second
            .evaluate("[innerWidth, innerHeight, navigator.language]")
            .unwrap(),
        json!([1280, 900, "en-US"])
    );
    assert_eq!(session::close_page(Some(&first)), None);
    assert_eq!(session::close_page(Some(&second)), None);
    assert_eq!(session::close_page(Some(&second)), None);
    session::stop();
}
