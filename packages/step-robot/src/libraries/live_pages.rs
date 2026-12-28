// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The voter portal's page keywords against a real browser and stand-in pages.
//!
//! Ignored by default. Start a Playwright run-server whose browser reaches
//! this host's 127.0.0.1 (host network), then:
//!
//! ```text
//! STEP_PWDRIVER_WS=ws://127.0.0.1:39333/ cargo test --locked --manifest-path packages/step-robot/Cargo.toml --target-dir packages/rust-local-target --lib live_pages -- --ignored
//! ```
//!
//! Each test runs a `.robot` suite through the runner, with a fixture library
//! that points `PortalVoter`'s page at a page served from a thread on
//! 127.0.0.1, and checks each case's status, failure text and log messages:
//! the texts the Explorer's `interpret.mjs` reads.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Once, OnceLock};

use super::ballot_layout;
use super::portal_voter::PortalVoter;
use crate::browser::session;
use crate::exec::{Ctx, RunOptions, Runner};
use crate::library::{Args, KeywordDef, KwResult, Library, LibraryDef, Scope};
use crate::output::{Item, Status, SuiteResult};
use crate::registry;
use crate::value::Value;

const VARIABLE: &str = "STEP_PWDRIVER_WS";

/// A council contest with three candidates and its review, plus the event's
/// branding in the header. `?old` shows the one-selection instructions,
/// `?marked` marks Bob, `?stuck` leaves Next without effect.
const COUNCIL: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8">
<title>Robot Council Vote 2026</title>
<link rel="icon" data-page-branding href="/favicon-96x96.png">
<link rel="icon" data-page-branding href="/favicon.svg">
<style>
  body { margin: 0; font: 16px sans-serif; }
  header.header-class { position: fixed; top: 0; left: 0; right: 0; height: 64px; background: #eef;
    display: flex; align-items: center; gap: 16px; z-index: 10; }
  .header-logo { height: 40px; width: 120px; }
  .app-version { display: none; }
  main { padding-top: 80px; }
  .candidate-title { letter-spacing: 0.15008px; }
</style></head><body>
<header class="header-class">
  <img class="header-logo" src="/logo.svg" alt="logo">
  <span class="app-version">10.1.0</span>
  <div class="header-actions">Voter One</div>
  <button id="lang-button" type="button">EN</button>
  <ul role="menu" id="lang-menu" hidden>
    <li role="menuitemradio" lang="en">English</li><li role="menuitemradio" lang="es">Español</li>
  </ul>
</header>
<main>
<div class="voting-screen screen">
  <div class="contest">
    <h2 class="contest-title" data-min="0" data-max="2"><span class="contest-title-text">Council seats</span></h2>
    <div class="contest-description">Vote for no more than 2</div>
    <fieldset><legend class="candidates-legend">Council seats: choose up to 2</legend>
      <div class="candidate-item"><label><input type="checkbox" class="candidate-input"> <span class="candidate-title">Alice</span></label>
        <span class="candidate-description">Leads the list</span>
        <a class="candidate-link" href="https://example.org/alice">More</a> <img class="candidate-image" src="/alice.png?v=1" alt=""></div>
      <div class="candidate-item"><label><input type="checkbox" class="candidate-input"> <span class="candidate-title">Bob</span></label></div>
      <div class="candidate-item"><label><input type="checkbox" class="candidate-input"> <span class="candidate-title">Carol</span></label></div>
    </fieldset>
  </div>
  <button class="next-button" type="button">Next</button>
</div>
<div class="review-screen" hidden>
  <div class="contest"><span class="contest-title-text">Council seats</span><div class="review-choices"></div></div>
  <p>Ballot ID <span class="hash-text"></span></p>
  <button class="cast-ballot-button" type="button">Cast</button>
</div>
</main>
<script>
  const q = (selector) => document.querySelector(selector);
  const inputs = document.querySelectorAll(".voting-screen .candidate-input");
  if (location.search.includes("old")) q(".contest-description").textContent = "Vote for no more than 1";
  if (location.search.includes("marked")) inputs[1].checked = true;
  q("#lang-button").addEventListener("click", () => { q("#lang-menu").hidden = false; });
  document.addEventListener("keydown", (event) => { if (event.key === "Escape") q("#lang-menu").hidden = true; });
  q(".voting-screen .next-button").addEventListener("click", () => {
    if (location.search.includes("stuck")) return;
    setTimeout(() => {
      const names = [...document.querySelectorAll(".voting-screen .candidate-item")]
        .filter((item) => item.querySelector("input").checked)
        .map((item) => item.querySelector(".candidate-title").textContent);
      q(".review-choices").innerHTML = names
        .map((name) => `<div class="candidate-item"><span class="candidate-title">${name}</span></div>`).join("");
      q(".hash-text").textContent = "0123456789abcdef0123456789abcdef";
      q(".voting-screen").hidden = true;
      q(".review-screen").hidden = false;
    }, 1500);
  });
</script></body></html>"##;

/// A paper-grid contest with the capture protections. `?quiet` turns them off.
const PAPER: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Paper</title>
<style>
  .paper-candidate-name { text-transform: uppercase; }
  .capture-cover { position: fixed; inset: 0; background: #000; }
  @media screen { .capture-print-notice { display: none; } }
</style></head><body>
<div class="voting-screen screen">
  <div class="contest">
    <h2 class="contest-title"><span class="contest-title-text">Council seats</span></h2>
    <div class="contest-paper-subtitle">Mark one box</div>
    <div class="candidates-paper-grid">
      <label class="paper-candidate"><input type="checkbox" class="paper-candidate-input"><span class="paper-candidate-name">1. Alice</span></label>
      <label class="paper-candidate"><input type="checkbox" class="paper-candidate-input"><span class="paper-candidate-name">2. Bob</span></label>
      <label class="paper-candidate"><input type="checkbox" class="paper-candidate-input"><span class="paper-candidate-name">3. Carol</span></label>
    </div>
  </div>
  <button class="next-button" type="button">Next</button>
</div>
<div class="review-screen" hidden>
  <div class="contest"></div>
  <p>Ballot ID <span class="hash-text"></span></p>
  <button class="cast-ballot-button" type="button">Cast</button>
</div>
<script>
  const q = (selector) => document.querySelector(selector);
  const guarded = !location.search.includes("quiet");
  if (guarded) {
    document.body.insertAdjacentHTML("beforeend",
      '<div class="capture-watermark">Robot</div><div class="capture-print-notice">Printing is blocked</div>');
    window.addEventListener("blur", () => {
      if (!q(".capture-cover")) document.body.insertAdjacentHTML("beforeend", '<div class="capture-cover"></div>');
    });
    window.addEventListener("focus", () => setTimeout(() => q(".capture-cover")?.remove(), 100));
    document.addEventListener("keydown", (event) => {
      if (event.key !== "PrintScreen") return;
      document.body.insertAdjacentHTML("beforeend",
        '<div class="capture-reminder-alert">Screenshots are not allowed <button type="button">Close</button></div>');
      const alerts = document.querySelectorAll(".capture-reminder-alert");
      const alert = alerts[alerts.length - 1];
      alert.querySelector("button").addEventListener("click", () => alert.remove());
    });
  }
  q(".voting-screen .next-button").addEventListener("click", () => setTimeout(() => {
    const cells = [...document.querySelectorAll(".voting-screen .paper-candidate")]
      .filter((cell) => cell.querySelector("input").checked)
      .map((cell) => `<div class="paper-candidate"><span class="paper-candidate-name">${cell.querySelector(".paper-candidate-name").textContent}</span></div>`);
    q(".review-screen .contest").innerHTML = cells.join("");
    q(".hash-text").textContent = "fedcba9876543210fedcba9876543210";
    q(".voting-screen").hidden = true;
    q(".review-screen").hidden = false;
  }, 800));
</script></body></html>"##;

/// The start screen's notices, audio instructions and accessibility settings.
/// `?bare` has neither audio nor accessibility settings.
const START: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Start</title></head><body>
<div class="start-screen">
  <h1 class="screen-title-text">Council election</h1>
  <div class="capture-notice"><span class="capture-notice-title">Screenshots are blocked</span></div>
  <div class="extras">
    <div class="audio-instructions"><button class="audio-instructions-play" type="button">Play</button>
      <button class="audio-instructions-transcript-toggle" type="button">Transcript</button>
      <div class="audio-instructions-text" hidden>Mark up to   two candidates.</div></div>
    <button class="accessibility-settings-button" type="button">Accessibility</button>
    <div class="accessibility-settings-dialog" hidden><div class="dialog-paper">
      <div class="accessibility-setting-textSize">
        <button class="accessibility-setting-option" data-size="large" type="button">Large</button>
        <button class="accessibility-setting-option" data-size="normal" type="button">Normal</button>
      </div>
      <button class="ok-button" type="button">OK</button></div></div>
  </div>
  <button class="start-voting-button" type="button">Start voting</button>
</div>
<script>
  const q = (selector) => document.querySelector(selector);
  if (location.search.includes("bare")) q(".extras").remove();
  q(".audio-instructions-transcript-toggle")?.addEventListener("click", () => { q(".audio-instructions-text").hidden = false; });
  q(".accessibility-settings-button")?.addEventListener("click", () => { q(".accessibility-settings-dialog").hidden = false; });
  document.querySelectorAll(".accessibility-setting-option").forEach((option) => option.addEventListener("click",
    () => document.documentElement.setAttribute("data-a11y-text-size", option.dataset.size)));
  q(".ok-button")?.addEventListener("click", () => setTimeout(() => { q(".accessibility-settings-dialog").hidden = true; }, 200));
</script></body></html>"##;

/// Candidate lists: Alice in a collapsed list that opens after a transition,
/// Bob in an open list, Carol in none.
const LISTS: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Lists</title></head><body>
<div class="voting-screen screen"><div class="contest">
  <span class="contest-title-text">Council seats</span>
  <div class="candidates-list">
    <button class="candidates-list-toggle" aria-expanded="false" aria-controls="panel-a" type="button">Party A</button>
    <div id="panel-a" style="display: none"><div class="candidate-item"><span class="candidate-title">Alice</span>
      <input type="checkbox" class="candidate-input"></div></div>
  </div>
  <div class="candidates-list">
    <button class="candidates-list-toggle" aria-expanded="true" aria-controls="panel-b" type="button">Party B</button>
    <div id="panel-b"><div class="candidate-item"><span class="candidate-title">Bob</span>
      <input type="checkbox" class="candidate-input"></div></div>
  </div>
  <div class="candidate-item"><span class="candidate-title">Carol</span><input type="checkbox" class="candidate-input"></div>
</div></div>
<script>
  document.querySelectorAll(".candidates-list-toggle").forEach((toggle) => toggle.addEventListener("click", () => {
    const open = toggle.getAttribute("aria-expanded") !== "true";
    toggle.setAttribute("aria-expanded", String(open));
    const panel = document.getElementById(toggle.getAttribute("aria-controls"));
    setTimeout(() => { panel.style.display = open ? "" : "none"; }, 400);
  }));
</script></body></html>"##;

/// Two voting pages, then the review after a slow encryption. `?drop`: marking
/// Bob drops Alice's mark.
const PAGES: &str = r##"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Pages</title></head><body>
<div class="voting-screen screen">
  <div class="contest"></div>
  <button class="next-button" type="button">Next</button>
</div>
<div class="review-screen" hidden>
  <div class="contest"><span class="contest-title-text">Council seats</span></div>
  <div class="contest"><span class="contest-title-text">Board seats</span></div>
  <button class="cast-ballot-button" type="button">Cast</button>
</div>
<script>
  const q = (selector) => document.querySelector(selector);
  const pages = [["Council seats", ["Alice", "Bob"]], ["Board seats", ["Carol", "Dave"]]];
  let shown = 0;
  function draw() {
    const [title, names] = pages[shown];
    q(".voting-screen .contest").innerHTML =
      `<h2 class="contest-title" data-min="0" data-max="2"><span class="contest-title-text">${title}</span></h2>` +
      names.map((name) => `<div class="candidate-item"><label><input type="checkbox" class="candidate-input">` +
        ` <span class="candidate-title">${name}</span></label></div>`).join("");
    if (location.search.includes("drop")) {
      const items = document.querySelectorAll(".voting-screen .candidate-item");
      items[1].querySelector("input").addEventListener("change", () => { items[0].querySelector("input").checked = false; });
    }
  }
  draw();
  q(".next-button").addEventListener("click", () => {
    if (shown === 0) { setTimeout(() => { shown = 1; draw(); }, 300); return; }
    setTimeout(() => { q(".voting-screen").hidden = true; q(".review-screen").hidden = false; }, 1200);
  });
</script></body></html>"##;

/// Serves the fixture pages on 127.0.0.1; returns the base URL.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let logo = std::fs::read(&super::event_branding::logos()[0].1).unwrap_or_default();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            let route = path.split('?').next().unwrap_or("/");
            let (status, kind, body): (&str, &str, Vec<u8>) = match route {
                "/council" => ("200 OK", "text/html; charset=utf-8", COUNCIL.into()),
                "/paper" => ("200 OK", "text/html; charset=utf-8", PAPER.into()),
                "/start" => ("200 OK", "text/html; charset=utf-8", START.into()),
                "/lists" => ("200 OK", "text/html; charset=utf-8", LISTS.into()),
                "/pages" => ("200 OK", "text/html; charset=utf-8", PAGES.into()),
                "/logo.svg" => ("200 OK", "image/svg+xml", logo.clone()),
                _ => ("404 Not Found", "text/plain", b"missing".to_vec()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    base
}

fn base() -> &'static str {
    static BASE: OnceLock<String> = OnceLock::new();
    BASE.get_or_init(serve)
}

/// Points the session at the run-server and picks the OVCS product, once.
fn connect() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let endpoint = std::env::var(VARIABLE).unwrap_or_else(|_| {
            panic!("{VARIABLE} names the Playwright run-server, ws://host:port/")
        });
        std::env::set_var(session::ENDPOINT_VARIABLE, endpoint);
        if std::env::var("STEP_E2E_PRODUCT").is_err() {
            std::env::set_var("STEP_E2E_PRODUCT", "ovcs");
        }
    });
}

/// Closes the thread's browser at the end of a test, before the thread's
/// locals are destroyed.
struct Stop;

impl Drop for Stop {
    fn drop(&mut self) {
        session::stop();
    }
}

/// A fresh page on the fixture at `path`.
fn open_page(path: &str) -> crate::browser::Page {
    connect();
    let page = session::new_page().unwrap();
    page.goto(&format!("{}{path}", base())).unwrap();
    page
}

#[derive(Default)]
struct LiveFixture;

impl Library for LiveFixture {
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn kw_shows(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let path = args.string("path")?;
    let page = session::new_page()?;
    page.goto(&format!("{}{path}", base()))?;
    ctx.with_library::<PortalVoter, _>("PortalVoter", |voter, _| {
        voter.page = Some(page);
    })?;
    Ok(Value::None)
}

fn fixture() -> LibraryDef {
    LibraryDef {
        name: "LiveFixture".into(),
        scope: Scope::Test,
        create: || Box::new(LiveFixture),
        keywords: vec![KeywordDef::native(
            "the voter's page shows ${path}",
            &[],
            kw_shows,
        )],
    }
}

/// One case's outcome: status, failure text and every logged message.
struct Case {
    status: Status,
    message: String,
    logged: Vec<String>,
}

fn messages(items: &[Item], into: &mut Vec<String>) {
    for item in items {
        match item {
            Item::Keyword(keyword) => messages(&keyword.body, into),
            Item::Message(message) => into.push(message.text.clone()),
            _ => {}
        }
    }
}

/// Runs the cases (Robot test-case text) with the portal libraries; returns
/// each case by name, and the output directory.
fn run(cases: &str, output: &Path) -> HashMap<String, Case> {
    connect();
    base();
    let suite = output.join("live.robot");
    std::fs::write(
        &suite,
        format!(
            "*** Settings ***\nLibrary    PortalVoter\nLibrary    BallotLayout\nLibrary    BallotBehaviour\n\
             Library    VoterOptions\nLibrary    EventBranding\nLibrary    LiveFixture\n\
             Test Teardown    the browser session is closed\n\n*** Test Cases ***\n{cases}"
        ),
    )
    .unwrap();
    let mut libraries = super::all();
    libraries.push(fixture());
    let registry = Rc::new(registry::standard(libraries));
    let mut errors = crate::suite::BuildErrors::default();
    let mut root = crate::suite::build(std::slice::from_ref(&suite), None, &mut errors).unwrap();
    let mut runner = Runner::new(
        registry,
        RunOptions {
            dry_run: false,
            variables: Vec::new(),
            metadata: Vec::new(),
            output_dir: output.to_path_buf(),
            output_file: None,
            require_ported: false,
            verbose_console: false,
        },
    );
    let result: SuiteResult = runner.run(&mut root);
    let mut cases = HashMap::new();
    for test in result.tests {
        let mut logged = Vec::new();
        messages(&test.body, &mut logged);
        if let Some(teardown) = &test.teardown {
            messages(&teardown.body, &mut logged);
        }
        cases.insert(
            test.name.clone(),
            Case {
                status: test.status,
                message: test.message.clone(),
                logged,
            },
        );
    }
    cases
}

fn passed(cases: &HashMap<String, Case>, name: &str) -> Vec<String> {
    let case = &cases[name];
    assert_eq!(case.status, Status::Pass, "{name}: {}", case.message);
    case.logged.clone()
}

fn failed(cases: &HashMap<String, Case>, name: &str) -> String {
    let case = &cases[name];
    assert_eq!(case.status, Status::Fail, "{name} passed");
    case.message.clone()
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_explorer_captures_only_the_unmarked_two_selection_ballot() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Capture\n    the voter's page shows /council\n    the unmarked council ballot is captured for the Explorer\n\n\
         Old instructions\n    the voter's page shows /council?old\n    the unmarked council ballot is captured for the Explorer\n\n\
         Marked\n    the voter's page shows /council?marked\n    the unmarked council ballot is captured for the Explorer\n",
        output.path(),
    );
    let logged = passed(&cases, "Capture");
    assert!(
        logged.contains(&"The voting screen listed Alice, Bob, Carol.".to_string()),
        "{logged:?}"
    );
    assert!(output
        .path()
        .join("browser/explorer-pc08/ballot-screen.png")
        .is_file());
    assert_eq!(
        failed(&cases, "Old instructions"),
        "The ballot does not display the two-selection instructions"
    );
    assert_eq!(
        failed(&cases, "Marked"),
        "The Explorer only captures the unmarked council ballot"
    );
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_voting_screen_is_read_marked_and_reviewed() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Read\n    the voter's page shows /council\n    the candidates should be listed as    Alice    Bob    Carol\n\
         \x20   the contest instruction should read \"Vote for no more than 2\"\n\
         \x20   the contest legend should read \"Council seats: choose up to 2\"\n\
         \x20   the page should show \"Council seats\"\n    the page should not show \"Mayor\"\n\
         \x20   the candidates should be drawn as a list\n\
         \x20   the candidate descriptions should be    Alice=Leads the list    Bob=    Carol=\n\n\
         Order\n    the voter's page shows /council\n    the candidates should be listed as    Bob    Alice    Carol\n\n\
         Marks\n    the voter's page shows /council\n    the voter marks Alice, Carol\n\
         \x20   the marked options should be Alice, Carol\n    the voter unmarks Carol\n\
         \x20   the marked options should be Bob\n\n\
         Review\n    the voter's page shows /council\n    the voter selects only Alice, Bob and continues to review\n\
         \x20   the review should show only Bob, Alice\n",
        output.path(),
    );
    passed(&cases, "Read");
    assert_eq!(
        failed(&cases, "Order"),
        "Candidates listed as ['Alice', 'Bob', 'Carol'], expected ['Bob', 'Alice', 'Carol']"
    );
    assert_eq!(
        failed(&cases, "Marks"),
        "The marked options are ['Alice'], expected Bob"
    );
    let logged = passed(&cases, "Review");
    assert!(
        logged.contains(&"After Next the voter met: none.".to_string()),
        "{logged:?}"
    );
    assert!(
        logged.contains(&"The review shows Alice, Bob.".to_string()),
        "{logged:?}"
    );
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_event_branding_is_read_from_the_header_and_tab() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Branding\n    the voter's page shows /council\n\
         \x20   the browser tab title should be \"Robot Council Vote 2026\"\n\
         \x20   the browser tab icon should be \"/favicon-96x96.png\"\n\
         \x20   the application version should be hidden by the event's styles\n\
         \x20   the header logo should be the address \"/logo.svg\"\n\
         \x20   the header logo should be the platform logo\n\
         \x20   the language menu should offer    en    es\n\
         \x20   the information link and picture for Alice should be    https://example.org/alice    /alice.png\n\
         \x20   the information link and picture for Bob should be    none    none\n\
         \x20   the letter spacing of candidate Alice should be \"0.15008px\"\n\
         \x20   the letter spacing of candidate Alice should not be \"7px\"\n\
         \x20   a screenshot of the header logo named branding-logo is saved\n\
         \x20   a screenshot of candidate Alice's title named branding-title is saved\n\n\
         Title\n    the voter's page shows /council\n    the browser tab title should be \"Voting portal\"\n\n\
         Version\n    the voter's page shows /council\n    the application version should be shown by the event's styles\n\n\
         Blank logo\n    the voter's page shows /council\n    the header logo should be the blank logo\n\n\
         Spacing\n    the voter's page shows /council\n    the letter spacing of candidate Alice should not be \"0.15008px\"\n",
        output.path(),
    );
    let logged = passed(&cases, "Branding");
    for line in [
        "The tab title is 'Robot Council Vote 2026'.",
        "The tab icon is '/favicon-96x96.png'.",
        "The application version is hidden.",
        "The header logo is /logo.svg.",
        "The header logo is the platform logo.",
        "Alice's title has letter spacing 0.15008px.",
        "Alice's title has letter spacing 0.15008px, not 7px.",
    ] {
        assert!(logged.contains(&line.to_string()), "{line}: {logged:?}");
    }
    assert!(output.path().join("browser/branding-logo.png").is_file());
    assert!(output.path().join("browser/branding-title.png").is_file());
    assert_eq!(
        failed(&cases, "Title"),
        "The tab title is 'Robot Council Vote 2026', not 'Voting portal'"
    );
    assert_eq!(
        failed(&cases, "Version"),
        "The application version is hidden (display none)"
    );
    assert_eq!(
        failed(&cases, "Blank logo"),
        "The header logo is the platform logo, not the blank logo"
    );
    assert_eq!(
        failed(&cases, "Spacing"),
        "Alice's title has letter spacing '0.15008px', which it must not have"
    );
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_paper_grid_and_capture_protections() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Paper\n    the voter's page shows /paper\n\
         \x20   the candidates should be drawn as a paper grid numbered    1. Alice    2. Bob    3. Carol\n\
         \x20   the paper grid heading should read \"Mark one box\"\n\
         \x20   the ballot should carry the capture watermark: yes\n\
         \x20   printing should be blocked: yes\n\
         \x20   leaving the window should hide the ballot: yes\n\
         \x20   a screenshot key should remind the voter \"Screenshots are not allowed\"\n\
         \x20   the voter marks only Bob on the paper grid and continues to review\n\
         \x20   the paper-grid review should show only Bob\n\n\
         Quiet\n    the voter's page shows /paper?quiet\n\
         \x20   the ballot should carry the capture watermark: no\n\
         \x20   leaving the window should hide the ballot: no\n\
         \x20   a screenshot key should bring no reminder\n\n\
         Unguarded\n    the voter's page shows /paper?quiet\n    leaving the window should hide the ballot: yes\n\n\
         Missing\n    the voter's page shows /paper\n    the voter marks only Dave on the paper grid and continues to review\n\n\
         Not a list\n    the voter's page shows /paper\n    the candidates should be drawn as a list\n",
        output.path(),
    );
    let logged = passed(&cases, "Paper");
    assert!(
        logged.contains(&"The voter sees ['1. ALICE', '2. BOB', '3. CAROL'].".to_string()),
        "{logged:?}"
    );
    passed(&cases, "Quiet");
    assert!(
        failed(&cases, "Unguarded").starts_with("TimeoutError: "),
        "{}",
        cases["Unguarded"].message
    );
    assert!(
        failed(&cases, "Missing")
            .starts_with("0 paper cells are named 'Dave': ['Alice', 'Bob', 'Carol']"),
        "{}",
        cases["Missing"].message
    );
    assert_eq!(
        failed(&cases, "Not a list"),
        "The contest is drawn as a paper grid"
    );
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_start_screen_options() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Start\n    the voter's page shows /start\n\
         \x20   the start screen should tell the voter \"Screenshots are blocked\": yes\n\
         \x20   the start screen should tell the voter \"Recording is blocked\": no\n\
         \x20   the header should offer accessibility settings: yes\n\
         \x20   choosing the text size \"Large\" should set the page text size to large\n\
         \x20   the start screen audio instructions should read \"Mark up to two candidates.\"\n\
         \x20   the start screen title should read \"Council election\"\n\n\
         Bare\n    the voter's page shows /start?bare\n\
         \x20   the start screen should offer no audio instructions\n\
         \x20   the header should offer accessibility settings: no\n\n\
         Notice\n    the voter's page shows /start\n\
         \x20   the start screen should tell the voter \"Screenshots are blocked\": no\n\n\
         Size\n    the voter's page shows /start\n\
         \x20   choosing the text size \"Normal\" should set the page text size to large\n\n\
         Flag\n    the voter's page shows /start\n    the header should offer accessibility settings: maybe\n",
        output.path(),
    );
    let logged = passed(&cases, "Start");
    assert!(
        logged.contains(
            &"The start screen offers its audio instructions with a play button.".to_string()
        ),
        "{logged:?}"
    );
    passed(&cases, "Bare");
    assert_eq!(
        failed(&cases, "Notice"),
        "The start screen notice 'Screenshots are blocked' is shown"
    );
    assert_eq!(
        failed(&cases, "Size"),
        "The page text size is 'normal', expected 'large'"
    );
    assert_eq!(
        failed(&cases, "Flag"),
        "ValueError: accessibility settings: write yes or no, not 'maybe'"
    );
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_candidates_in_lists_are_hidden_until_their_list_opens() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Lists\n    the voter's page shows /lists\n\
         \x20   Alice should be hidden on the voting screen\n\
         \x20   Bob should be visible on the voting screen\n\
         \x20   the candidate list toggle should be collapsed\n\
         \x20   the voter expands the candidate lists\n\
         \x20   Alice should be visible on the voting screen\n\n\
         Open list\n    the voter's page shows /lists\n    Bob should be hidden on the voting screen\n\n\
         Absent\n    the voter's page shows /lists\n    Dave should be hidden on the voting screen\n",
        output.path(),
    );
    passed(&cases, "Lists");
    let open = failed(&cases, "Open list");
    assert!(
        open.starts_with(
            "Bob is not hidden in a collapsed list; the list toggles read aria-expanded ['false', 'true']; its box is "
        ),
        "{open}"
    );
    assert_eq!(
        failed(&cases, "Absent"),
        "Dave is not on the voting screen, expected hidden"
    );

    // A candidate that stays hidden fails at the bound with what hides it.
    let page = open_page("/lists");
    let message = ballot_layout::candidate_visible(&page, "Alice", "visible", 1000.0)
        .expect_err("hidden")
        .message;
    assert!(
        message.starts_with(
            "Alice stayed hidden for 1s, expected visible; the list toggles read aria-expanded ['false', 'true']; "
        ),
        "{message}"
    );
    session::close_page(Some(&page));
}

#[test]
#[ignore = "needs a Playwright run-server: STEP_PWDRIVER_WS=ws://127.0.0.1:39333/"]
fn live_the_voter_walks_the_voting_pages_to_the_review() {
    let _stop = Stop;
    let output = tempfile::tempdir().unwrap();
    let cases = run(
        "Walk\n    the voter's page shows /pages\n\
         \x20   the voter selects Alice, Carol on each page until the review\n\
         \x20   the review should list the contests in the order the voting pages showed them\n\n\
         Dropped\n    the voter's page shows /pages?drop\n\
         \x20   the voter selects Alice, Bob on each page until the review\n\n\
         Never offered\n    the voter's page shows /pages\n\
         \x20   the voter selects Alice, Erin on each page until the review\n",
        output.path(),
    );
    let logged = passed(&cases, "Walk");
    assert!(
        logged.contains(&"Voting pages: [['Council seats'], ['Board seats']]".to_string()),
        "{logged:?}"
    );
    let dropped = failed(&cases, "Dropped");
    assert!(
        dropped.starts_with(
            "After marking Alice, Bob only Bob stayed marked; the page shows 'Council seats' min 0 max 2 with controls ['checkbox']"
        ),
        "{dropped}"
    );
    let never = failed(&cases, "Never offered");
    assert!(
        never.starts_with(
            "Erin never appeared on the voting pages, which offered ['Alice', 'Bob', 'Carol', 'Dave']; "
        ),
        "{never}"
    );

    // A slow review is not the same page; a page that never moves fails at the bound.
    let page = open_page("/council");
    let contests = vec!["Council seats".to_string()];
    page.locator(".voting-screen .next-button").click().unwrap();
    assert_eq!(
        ballot_layout::after_next(&page, &contests, 10_000.0).unwrap(),
        "review"
    );
    session::close_page(Some(&page));
    let page = open_page("/council?stuck");
    page.locator(".voting-screen .next-button").click().unwrap();
    let message = ballot_layout::after_next(&page, &contests, 1000.0)
        .expect_err("stuck")
        .message;
    assert!(
        message.starts_with(
            "Next stayed on the voting page of ['Council seats'] for 1s; the page shows "
        ),
        "{message}"
    );
    session::close_page(Some(&page));
}
