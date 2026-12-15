// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use std::{io::Read, process::Child};

#[path = "../plurality_evidence/pc08_png.rs"]
mod png;

const BROWSER: &str = "/opt/step-e2e/browser/pc08-browser.mjs";
const AUDIT: &str = "/opt/step-e2e/bin/battery_audit_ballot";
const STEPS: [&str; 6] = [
    "Prepare one synthetic voter; verify the five published ballot settings",
    "Sign in, inspect the real ballot, mark Alice, and challenge from Ballot ID help",
    "Check the challenged ballot opens correctly and was never stored",
    "Cast a fresh ballot after accepting only the unfilled-positions dialog",
    "Check the one valid stored ballot against the receipt",
    "Verify the tally: Alice 1, Bob 0, Carol 0",
];

#[derive(Clone, Copy)]
struct ReviewCase {
    id: &'static str,
    title: &'static str,
    max: u8,
    warn: bool,
    confirm: bool,
    help: bool,
    custom: bool,
}

impl ReviewCase {
    fn unfilled(self) -> bool {
        self.max == 2 && self.warn
    }
    fn policy(self) -> &'static str {
        if self.warn {
            "warn-and-confirm-in-review"
        } else {
            "allowed"
        }
    }
    fn audit(self) -> &'static str {
        if self.help {
            "show-in-help"
        } else {
            "show"
        }
    }
    fn order(self) -> &'static str {
        if self.custom {
            "custom"
        } else {
            "alphabetical"
        }
    }
    fn dialog(self) -> &'static str {
        if self.unfilled() {
            "unfilled"
        } else if self.confirm {
            "confirm"
        } else {
            "none"
        }
    }
}

const REVIEW_CASES: [ReviewCase; 8] = [
    ReviewCase { id: "PC-01", title: "PC-01 At most one, unfilled allowed, no confirmation, audit beside cast, alphabetical: cast with no dialog", max: 1, warn: false, confirm: false, help: false, custom: false },
    ReviewCase { id: "PC-02", title: "PC-02 At most one, unfilled allowed, confirmation on, audit in help, custom order: the cast confirmation", max: 1, warn: false, confirm: true, help: true, custom: true },
    ReviewCase { id: "PC-03", title: "PC-03 At most one, confirm unfilled, no confirmation, audit in help, alphabetical: cast with no dialog", max: 1, warn: true, confirm: false, help: true, custom: false },
    ReviewCase { id: "PC-04", title: "PC-04 At most one, confirm unfilled, confirmation on, audit beside cast, custom order: the cast confirmation", max: 1, warn: true, confirm: true, help: false, custom: true },
    ReviewCase { id: "PC-05", title: "PC-05 At most two, unfilled allowed, no confirmation, audit in help, custom order: cast with no dialog", max: 2, warn: false, confirm: false, help: true, custom: true },
    ReviewCase { id: "PC-06", title: "PC-06 At most two, unfilled allowed, confirmation on, audit beside cast, alphabetical: the cast confirmation", max: 2, warn: false, confirm: true, help: false, custom: false },
    ReviewCase { id: "PC-07", title: "PC-07 At most two, confirm unfilled, no confirmation, audit beside cast, custom order: the unfilled positions dialog", max: 2, warn: true, confirm: false, help: false, custom: true },
    ReviewCase { id: "PC-08", title: "PC-08 At most two, confirm unfilled, confirmation on, audit in help, alphabetical: only the unfilled positions dialog", max: 2, warn: true, confirm: true, help: true, custom: false },
];
const PC08: ReviewCase = REVIEW_CASES[7];

#[rustfmt::skip]
const COMPANIONS: [ReviewCase; 4] = [
    ReviewCase { id: "PC-08a", title: "PC-08a Like PC-08 but candidates in the custom order: only the listed order changes", custom: true, ..PC08 },
    ReviewCase { id: "PC-08b", title: "PC-08b Like PC-08 but the audit button beside the cast button: only its place changes", help: false, ..PC08 },
    ReviewCase { id: "PC-04c", title: "PC-04c Like PC-03 but the election asks for confirmation: the cast confirmation appears", max: 1, ..PC08 },
    ReviewCase { id: "PC-07c", title: "PC-07c Like PC-08 but without the cast confirmation: the dialogs stay the same", confirm: false, ..PC08 },
];

fn document(tag: &str, case: ReviewCase) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    // The fixture otherwise renders a structured PIN field, not the standard
    // synthetic account/password form used by the original PC-08.
    doc["keycloak_event_realm"]["attributes"]["credential-input-policy"] = "standard".into();
    let election = &mut doc["elections"][0]["presentation"];
    election["cast_vote_confirm"] = case.confirm.into();
    election["audit_button_cfg"] = case.audit().into();
    let contest = &mut doc["contests"][0];
    contest["min_votes"] = 0.into();
    contest["winning_candidates_num"] = 1.into();
    contest["max_votes"] = case.max.into();
    if case.id == PC08.id {
        contest["description"] = "Vote for no more than 2".into();
    }
    let presentation = &mut contest["presentation"];
    presentation["under_vote_policy"] = case.policy().into();
    presentation["candidates_order"] = case.order().into();
    if case.id == PC08.id {
        presentation["i18n"]["en"]["description"] = "Vote for no more than 2".into();
    }
    for (row, order) in doc["candidates"]
        .as_array_mut()
        .context("Candidate list missing")?
        .iter_mut()
        .zip([1, 2, 0])
    {
        row["presentation"]["sort_order"] = order.into();
    }
    Ok(doc)
}

fn published(style: &Value, driver: &Driver, case: ReviewCase) -> Result<()> {
    let contest = one(&style["contests"])?;
    ensure!(style["election_id"] == driver.election && contest["id"] == driver.contest);
    ensure!(
        contest["min_votes"] == 0
            && contest["max_votes"] == case.max
            && contest["presentation"]["under_vote_policy"] == case.policy()
            && contest["presentation"]["candidates_order"] == case.order()
            && style["election_presentation"]["cast_vote_confirm"] == case.confirm
            && style["election_presentation"]["audit_button_cfg"] == case.audit()
    );
    let candidates = array(&contest["candidates"])?;
    ensure!(candidates.len() == 3);
    for (name, order) in [("Alice", 1), ("Bob", 2), ("Carol", 0)] {
        let rows = candidates
            .iter()
            .filter(|row| {
                row["id"]
                    .as_str()
                    .and_then(|id| driver.names.get(id))
                    .map(String::as_str)
                    == Some(name)
            })
            .collect::<Vec<_>>();
        ensure!(rows.len() == 1 && rows[0]["presentation"]["sort_order"] == order);
    }
    Ok(())
}

struct Browser(Child);
impl Drop for Browser {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let fd = fs::File::open(path)?;
    ensure!(fd.metadata()?.len() <= limit);
    let mut bytes = Vec::new();
    fd.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit);
    Ok(bytes)
}

fn pending(browser: &mut Browser, path: &Path) -> Result<Value> {
    let start = Instant::now();
    loop {
        // Wait for complete JSON, not merely creation of the file.
        if let Ok(bytes) = read(path, 1024) {
            if let Ok(json) = serde_json::from_slice(&bytes) {
                return Ok(json);
            }
        }
        ensure!(browser.0.try_wait()?.is_none() && start.elapsed() < Duration::from_secs(360));
        thread::sleep(Duration::from_millis(200));
    }
}

pub(super) fn audit(driver: &Driver, command: &str, request: Value) -> Result<Value> {
    let input = driver.write("audit-request.json", serde_json::to_vec(&request)?)?;
    let output = driver.scratch.path().join("audit-response.json");
    if output.exists() {
        fs::remove_file(&output)?;
    }
    let status = Command::new(AUDIT)
        .args([command, "--in", &input, "--out"])
        .arg(&output)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(status.success());
    let value: Value = serde_json::from_slice(&read(&output, 8 * 1024 * 1024)?)?;
    ensure!(value["ok"] == true);
    Ok(value["result"].clone())
}

#[cfg(test)]
fn verify_challenge(verdict: &Value, contest_id: &str, alice: &str) -> Result<()> {
    verify_opening(verdict, contest_id, alice, true)
}

pub(super) fn verify_opening(
    verdict: &Value,
    contest_id: &str,
    alice: &str,
    under_vote: bool,
) -> Result<()> {
    verify_marks(
        verdict,
        contest_id,
        json!([alice]),
        json!({alice:0}),
        json!([]),
        under_vote,
    )
}

pub(super) fn verify_marks(
    verdict: &Value,
    contest_id: &str,
    selected: Value,
    ranks: Value,
    errors: Value,
    under_vote: bool,
) -> Result<()> {
    for check in [
        "ciphertext_verified",
        "ballot_id_matches_file",
        "ballot_id_matches_expected",
        "ballot_style_matches",
    ] {
        ensure!(verdict[check] == true);
    }
    ensure!(verdict.get("decode_error") == Some(&Value::Null));
    let contest = one(&verdict["contests"])?;
    ensure!(
        contest["contest_id"] == contest_id
            && contest["selected_candidate_ids"] == selected
            && contest["ranks"] == ranks
            && contest["invalid_errors"] == errors
            && array(&contest["invalid_alerts"])?.contains(&json!("errors.implicit.underVote"))
                == under_vote
            && [
                "is_blank_ballot",
                "is_explicit_invalid",
                "is_decline_to_vote"
            ]
            .iter()
            .all(|flag| contest[flag] == false)
    );
    Ok(())
}

pub(super) fn rows(driver: &Driver) -> Result<Value> {
    Ok(driver.query(
        None,
        "query ($event: uuid!) {
      rows: sequent_backend_cast_vote(where:{election_event_id:{_eq:$event}}) {
        ballot_id status election_id
      }
    }",
        json!({"event":driver.event}),
    )?["rows"]
        .clone())
}

fn manifest(out: &Path, case: ReviewCase, completed: usize, state: &str) -> Result<()> {
    use std::io::Write;
    let steps = STEPS.iter().enumerate().map(|(i, title)| json!({
        "title":if i == 1 && !case.help { "Sign in, inspect the real ballot, mark Alice, and challenge beside Cast" }
                else if i == 3 { match case.dialog() {
                    "unfilled" => "Cast a fresh ballot after accepting only the unfilled-positions dialog",
                    "confirm" => "Cast a fresh ballot after accepting exactly one cast confirmation",
                    _ => "Cast a fresh ballot without a dialog",
                } } else {title}, "status":if i < completed {"passed"} else if i > completed {"pending"} else {state}
    })).collect::<Vec<_>>();
    let mut data = json!({"schemaVersion":1, "caseId":if case.id == PC08.id { "pc08-native-browser" } else { case.id },
        "buildSha":env::var("STEP_E2E_BUILD_SHA").unwrap_or_default(),
        "title":if case.id == PC08.id { "PC-08: City council ballot, audit and confirmation (native)" } else { case.title }, "status":state, "steps":steps});
    if state == "passed" && case.id == PC08.id {
        data["artifacts"] = json!([{"label":"Actual unmarked ballot", "path":"pc08-native-ballot.png", "kind":"png"}]);
    }
    let mut file = tempfile::NamedTempFile::new_in(out)?;
    file.write_all(&serde_json::to_vec(&data)?)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

pub fn run(out: &Path) -> Result<()> {
    run_case(out, PC08)
}

pub fn run_dialogs(out: &Path, selected: Option<&str>) -> Result<()> {
    ensure!(
        env::var("STEP_E2E_NATIVE_CAST_DIALOGS").as_deref() == Ok("true")
            && env::var_os("CI").is_none()
            && env::var_os("GITHUB_ACTIONS").is_none()
    );
    let cases = REVIEW_CASES[..7].iter().chain(&COMPANIONS);
    ensure!(selected.is_none() || cases.clone().any(|case| Some(case.id) == selected));
    let mut all_passed = true;
    for case in cases
        .copied()
        .filter(|case| selected.is_none() || Some(case.id) == selected)
    {
        if let Err(error) = run_case(&out.join(case.id), case) {
            eprintln!("{error}");
            all_passed = false;
        }
    }
    ensure!(all_passed, "Native cast-dialog pack did not pass");
    Ok(())
}

fn run_case(out: &Path, case: ReviewCase) -> Result<()> {
    ensure!(env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok("ws://voting-portal:3333/"));
    fs::create_dir(out)?;
    let mut completed = 0;
    let result = (|| -> Result<()> {
        let mut advance = |step| {
            completed = step;
            manifest(out, case, step, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        driver.import(&document(&driver.tag, case)?)?;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        driver.voting("OPEN")?;
        let style = revote::published_style(&driver)?;
        published(&style, &driver, case)?;
        advance(1)?;
        driver.write(
            "browser-input.json",
            serde_json::to_vec(&json!({
                "tenant":driver.tenant,"event":driver.event,"user":fixture::voter(&driver.tag, 1),
                "case":case.id,"dialog":case.dialog(),"custom":case.custom,"help":case.help
            }))?,
        )?;
        let path = driver.scratch.path();
        let mut browser = Browser(
            Command::new("/usr/local/bin/node")
                .arg(BROWSER)
                .arg(path)
                .env_clear()
                .env("STEP_E2E_NATIVE_PLURALITY", "true")
                .env("VOTING_PORTAL_URL", PORTAL)
                .env("PORTAL_BROWSER_WS_ENDPOINT", "ws://voting-portal:3333/")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .spawn()?,
        );
        let ready = pending(&mut browser, &path.join("challenge-ready.json"))?;
        let challenged = text(&ready["challenged"])?;
        let ballot: Value = serde_json::from_slice(&read(
            &path.join("challenged-ballot.json"),
            8 * 1024 * 1024,
        )?)?;
        advance(2)?;
        ensure!(ballot["config"]["public_key"] == style["public_key"]);
        let verdict = audit(
            &driver,
            "verify",
            json!({"auditable_ballot":ballot, "ballot_style":style,"expected_ballot_id":challenged}),
        )?;
        let alice = driver
            .names
            .iter()
            .find(|(_, name)| *name == "Alice")
            .context("Missing Alice")?
            .0;
        verify_opening(&verdict, &driver.contest, alice, case.unfilled())?;
        ensure!(array(&rows(&driver)?)?.is_empty());
        advance(3)?;
        driver.write("continue", "verified")?;
        let received = pending(&mut browser, &path.join("receipt.json"))?;
        ensure!(browser.0.wait()?.success());
        advance(4)?;
        let receipt = text(&received["received"])?;
        ensure!(challenged != receipt);
        ensure!(
            one(&rows(&driver)?)?
                == &json!({"ballot_id":receipt,"election_id":driver.election,"status":"valid"})
        );
        advance(5)?;
        let (_, result) = driver.tally()?;
        let contest = one(&result["contests"])?;
        for (field, count) in [
            ("eligible", 1),
            ("total_votes", 1),
            ("total_valid_votes", 1),
            ("total_blank_votes", 0),
            ("total_invalid_votes", 0),
        ] {
            ensure!(contest[field] == count);
        }
        for (candidate, row) in named_rows(&result, &driver.names)? {
            let count = if candidate.name() == "Alice" { 1 } else { 0 };
            ensure!(row["cast_votes"] == count);
        }
        let image = if case.id == PC08.id {
            let image = read(&path.join("ballot-screen.png"), 2 * 1024 * 1024)?;
            ensure!(png::valid_png(&image));
            Some(image)
        } else {
            None
        };
        driver.scratch.close()?;
        if let Some(image) = image {
            fs::write(out.join("pc08-native-ballot.png"), image)?;
        }
        manifest(out, case, STEPS.len(), "passed")
    })();
    if result.is_err() {
        let _ = manifest(out, case, completed, "failed");
    }
    result.map_err(|_| anyhow::anyhow!("{} native browser step {} failed", case.id, completed + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_cases_match_original_and_companion_published_settings_and_dialogs() {
        let suite = concat!(
            include_str!("../../../../scripts/e2e/robot/battery/portal/cast-dialogs.robot"),
            "\n",
            include_str!("../../../../scripts/e2e/robot/battery/portal/matched-companions.robot")
        );
        let expected = [
            "none", "confirm", "none", "confirm", "none", "confirm", "unfilled", "unfilled",
            "unfilled", "unfilled", "confirm", "unfilled",
        ];
        assert_eq!(expected.len(), REVIEW_CASES.len() + COMPANIONS.len());
        for (case, expected) in REVIEW_CASES.into_iter().chain(COMPANIONS).zip(expected) {
            let narrative = suite.split_once(case.title).unwrap().1;
            let settings = format!(
                "Then the published ballot should carry    {}    {}    {}    {}    {}",
                case.max,
                case.policy(),
                case.confirm,
                case.audit(),
                case.order()
            );
            assert!(narrative
                .lines()
                .skip(1)
                .take_while(|line| !line.starts_with("PC-"))
                .any(|line| line.trim() == settings));
            let doc = document("000000000000", case).unwrap();
            assert_eq!(doc["contests"][0]["max_votes"], case.max);
            assert_eq!(
                doc["elections"][0]["presentation"]["audit_button_cfg"],
                case.audit()
            );
            assert_eq!(case.dialog(), expected);
            assert_eq!(case.unfilled(), expected == "unfilled");
        }
    }

    #[test]
    fn fixture_preserves_the_standard_synthetic_login_and_review_policy() {
        let doc = document("000000000000", PC08).unwrap();
        assert_eq!(
            doc["keycloak_event_realm"]["attributes"]["credential-input-policy"],
            "standard"
        );
        assert_eq!(
            doc["contests"][0]["presentation"]["under_vote_policy"],
            "warn-and-confirm-in-review"
        );
        assert_eq!(doc["contests"][0]["min_votes"], 0);
        assert_eq!(doc["contests"][0]["max_votes"], 2);
        assert_eq!(doc["contests"][0]["winning_candidates_num"], 1);
    }

    #[test]
    fn challenge_checks_selection_identity_rank_alert_and_receipt_reference() {
        let good = json!({
            "ciphertext_verified": true, "ballot_id_matches_file":true, "ballot_id_matches_expected":true,
            "ballot_style_matches":true, "decode_error":null,
            "contests":[{"contest_id":"c","selected_candidate_ids":["alice"],"ranks":{"alice":0},
                "invalid_errors":[],"invalid_alerts":["errors.implicit.underVote"],
                "is_blank_ballot":false,"is_explicit_invalid":false,"is_decline_to_vote":false}]
        });
        assert!(verify_challenge(&good, "c", "alice").is_ok());
        assert!(verify_challenge(&good, "c", "bob").is_err());
        for pointer in [
            "/ballot_id_matches_expected",
            "/contests/0/ranks",
            "/contests/0/invalid_alerts",
            "/contests/0/is_blank_ballot",
        ] {
            let mut bad = good.clone();
            *bad.pointer_mut(pointer).unwrap() = Value::Null;
            assert!(verify_challenge(&bad, "c", "alice").is_err());
        }
    }
}
