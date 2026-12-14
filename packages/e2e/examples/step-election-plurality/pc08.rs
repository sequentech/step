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

fn document(tag: &str) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    // The fixture otherwise renders a structured PIN field, not the standard
    // synthetic account/password form used by the original PC-08.
    doc["keycloak_event_realm"]["attributes"]["credential-input-policy"] = "standard".into();
    let election = &mut doc["elections"][0]["presentation"];
    election["cast_vote_confirm"] = true.into();
    election["audit_button_cfg"] = "show-in-help".into();
    let contest = &mut doc["contests"][0];
    contest["min_votes"] = 0.into();
    contest["winning_candidates_num"] = 1.into();
    contest["description"] = "Vote for no more than 2".into();
    let presentation = &mut contest["presentation"];
    presentation["under_vote_policy"] = "warn-and-confirm-in-review".into();
    presentation["candidates_order"] = "alphabetical".into();
    presentation["i18n"]["en"]["description"] = "Vote for no more than 2".into();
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

fn published(style: &Value, driver: &Driver) -> Result<()> {
    let contest = one(&style["contests"])?;
    ensure!(style["election_id"] == driver.election && contest["id"] == driver.contest);
    ensure!(
        contest["min_votes"] == 0
            && contest["max_votes"] == 2
            && contest["presentation"]["under_vote_policy"] == "warn-and-confirm-in-review"
            && contest["presentation"]["candidates_order"] == "alphabetical"
            && style["election_presentation"]["cast_vote_confirm"] == true
            && style["election_presentation"]["audit_button_cfg"] == "show-in-help"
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

fn verify_challenge(verdict: &Value, contest_id: &str, alice: &str) -> Result<()> {
    verify_opening(verdict, contest_id, alice, true)
}

pub(super) fn verify_opening(
    verdict: &Value,
    contest_id: &str,
    alice: &str,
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
            && contest["selected_candidate_ids"] == json!([alice])
            && contest["ranks"] == json!({alice: 0})
            && contest["invalid_errors"] == json!([])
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

fn manifest(out: &Path, completed: usize, state: &str) -> Result<()> {
    use std::io::Write;
    let steps = STEPS.iter().enumerate().map(|(i, title)| json!({
        "title":title, "status":if i < completed {"passed"} else if i > completed {"pending"} else {state}
    })).collect::<Vec<_>>();
    let mut data = json!({"schemaVersion":1, "caseId":"pc08-native-browser",
        "buildSha":env::var("STEP_E2E_BUILD_SHA").unwrap_or_default(),
        "title":"PC-08: City council ballot, audit and confirmation (native)", "status":state, "steps":steps});
    if state == "passed" {
        data["artifacts"] = json!([{"label":"Actual unmarked ballot", "path":"pc08-native-ballot.png", "kind":"png"}]);
    }
    let mut file = tempfile::NamedTempFile::new_in(out)?;
    file.write_all(&serde_json::to_vec(&data)?)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

pub fn run(out: &Path) -> Result<()> {
    ensure!(env::var("PORTAL_BROWSER_WS_ENDPOINT").as_deref() == Ok("ws://voting-portal:3333/"));
    fs::create_dir(out)?;
    let mut completed = 0;
    let result = (|| -> Result<()> {
        let mut advance = |step| {
            completed = step;
            manifest(out, step, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        driver.import(&document(&driver.tag)?)?;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        driver.voting("OPEN")?;
        let style = revote::published_style(&driver)?;
        published(&style, &driver)?;
        advance(1)?;
        driver.write(
            "browser-input.json",
            serde_json::to_vec(&json!({
                "tenant":driver.tenant,"event":driver.event,"user":fixture::voter(&driver.tag, 1)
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
        verify_challenge(&verdict, &driver.contest, alice)?;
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
        let image = read(&path.join("ballot-screen.png"), 2 * 1024 * 1024)?;
        ensure!(png::valid_png(&image));
        driver.scratch.close()?;
        fs::write(out.join("pc08-native-ballot.png"), image)?;
        manifest(out, STEPS.len(), "passed")
    })();
    if result.is_err() {
        let _ = manifest(out, completed, "failed");
    }
    result.map_err(|_| anyhow::anyhow!("PC-08 native browser step {} failed", completed + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_preserves_the_standard_synthetic_login_and_review_policy() {
        let doc = document("000000000000").unwrap();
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
