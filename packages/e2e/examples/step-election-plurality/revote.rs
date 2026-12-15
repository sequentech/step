// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Four independent synthetic events for revote-limit.robot, each with its own report.

use crate::{array, fixture, one, portal, text, Driver};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

struct Case {
    id: &'static str,
    title: &'static str,
    steps: &'static [&'static str],
    run: fn(&mut dyn FnMut(usize) -> Result<()>) -> Result<()>,
}

const CASES: [Case; 4] = [
    Case {
        id: "revote-limit-stored",
        title: "The import keeps the authored revote limit and the fixture's own cast confirmation",
        steps: &[
            "Import one voter with a two-ballot limit",
            "Read the persisted limit, channels, grace period and cast confirmation",
        ],
        run: stored,
    },
    Case {
        id: "revote-limit-publication",
        title: "The published ballot carries the revote limit and the grace period policy",
        steps: &[
            "Import a one-seat election",
            "Complete the automatic ceremony and publish",
            "Verify the limit, grace policy and maximum marks on the published ballot",
        ],
        run: publication,
    },
    Case {
        id: "revote-limit-replacement",
        title: "A voter allowed two ballots replaces the first and is refused a third",
        steps: &[
            "Import two eligible voters",
            "Complete the ceremony, publish and open online voting",
            "Sign in voter 1",
            "Accept Alice and check the receipt",
            "Accept Bob and check the replacement receipt",
            "Reject Carol with InsertFailedExceedsAllowedRevotes",
            "Check that voter 1 sees exactly two stored ballots",
            "Close and tally",
            "Verify 1 valid, 0 blank and 0 invalid; Bob wins 0–1–0",
        ],
        run: replacement,
    },
    Case {
        id: "revote-limit-omitted",
        title: "A voter whose election leaves out the revote limit may cast one ballot",
        steps: &[
            "Import one voter without a revote setting",
            "Verify the stored revote limit is null",
            "Complete the ceremony, publish and open online voting",
            "Sign in voter 1",
            "Accept Alice and check the receipt",
            "Reject Bob with InsertFailedExceedsAllowedRevotes",
            "Check that only the original ballot is stored",
        ],
        run: omitted,
    },
];

fn document(tag: &str) -> Result<Value> {
    let mut doc = fixture::document(tag)?;
    doc["elections"][0]["num_allowed_revotes"] = json!(2);
    doc["contests"][0]["max_votes"] = json!(1);
    doc["contests"][0]["winning_candidates_num"] = json!(1);
    Ok(doc)
}

fn verify_stored(row: &Value) -> Result<()> {
    ensure!(
        row["num_allowed_revotes"] == 2,
        "Stored limit must be two ballots"
    );
    ensure!(
        row["voting_channels"]["online"] == true && row["voting_channels"]["kiosk"] == false,
        "Stored channels differ"
    );
    ensure!(
        row["presentation"]["grace_period_policy"] == "no-grace-period"
            && row["presentation"]["cast_vote_confirm"] == true,
        "Stored grace or confirmation policy differs"
    );
    Ok(())
}

fn verify_published(style: &Value, election: &str) -> Result<()> {
    ensure!(
        style["election_id"] == election,
        "Published a different election"
    );
    ensure!(
        style["num_allowed_revotes"] == 2,
        "Published limit must be two ballots"
    );
    ensure!(
        style["election_presentation"]["grace_period_policy"] == "no-grace-period",
        "Published grace policy differs"
    );
    ensure!(
        one(&style["contests"])?["max_votes"] == 1,
        "Published ballot allows more than one mark"
    );
    Ok(())
}

pub(super) fn published_style(driver: &Driver) -> Result<Value> {
    let start = Instant::now();
    loop {
        let publications = driver.query(
            None,
            "query ($event: uuid!) {
              rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event},
                is_generated: {_eq: true}, published_at: {_is_null: false}, deleted_at: {_is_null: true}}) { id }
            }",
            json!({"event":driver.event}),
        )?;
        let ids = array(&publications["rows"])?
            .iter()
            .map(|row| text(&row["id"]))
            .collect::<Result<Vec<_>>>()?;
        if !ids.is_empty() {
            let styles = driver.query(
                None,
                "query ($event: uuid!, $election: uuid!, $publications: [uuid!]!) {
                  rows: sequent_backend_ballot_style(where: {election_event_id: {_eq: $event},
                    election_id: {_eq: $election}, ballot_publication_id: {_in: $publications},
                    deleted_at: {_is_null: true}}) { ballot_eml }
                }",
                json!({"event":driver.event,"election":driver.election,"publications":ids}),
            )?;
            if !array(&styles["rows"])?.is_empty() {
                let row = one(&styles["rows"])?;
                return serde_json::from_str(text(&row["ballot_eml"])?)
                    .context("Unreadable published style");
            }
        }
        ensure!(
            start.elapsed() < Duration::from_secs(300),
            "No published ballot style appeared"
        );
        thread::sleep(Duration::from_secs(2));
    }
}

fn manifest(case: &Case, out: &Path, step: usize, state: &str) -> Result<()> {
    let steps: Vec<_> = case
        .steps
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let status = if index < step {
                "passed"
            } else if index == step {
                state
            } else {
                "pending"
            };
            json!({"title":title,"status":status})
        })
        .collect();
    let sha = env::var("STEP_E2E_BUILD_SHA").unwrap_or_default();
    let mut value = json!({"schemaVersion":1,"caseId":case.id,"source":{"suite":"scripts/e2e/robot/battery/access/revote-limit.robot","case":case.title},
        "title":case.title,"steps":steps,"status":state,"artifacts":[]});
    if case.id == BASELINE.id {
        value
            .as_object_mut()
            .context("Expected a report object")?
            .remove("source");
    }
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        value["buildSha"] = json!(sha);
    }
    let file = NamedTempFile::new_in(out)?;
    serde_json::to_writer(&file, &value)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

fn imported(size: usize) -> Result<Driver> {
    let mut driver = Driver::new(size)?;
    driver.import(&document(&driver.tag)?)?;
    Ok(driver)
}

fn check_stored(driver: &Driver) -> Result<()> {
    let stored = driver.query(
            None,
            "query ($event: uuid!, $id: uuid!) {
              rows: sequent_backend_election(where: {election_event_id: {_eq: $event}, id: {_eq: $id}}) {
                num_allowed_revotes voting_channels presentation
              }
            }",
            json!({"event":driver.event,"id":driver.election}),
        )?;
    verify_stored(one(&stored["rows"])?)
}

fn stored(advance: &mut dyn FnMut(usize) -> Result<()>) -> Result<()> {
    let driver = imported(1)?;
    advance(1)?;
    check_stored(&driver)?;

    driver.scratch.close()?;
    Ok(())
}

fn publication(advance: &mut dyn FnMut(usize) -> Result<()>) -> Result<()> {
    let driver = imported(1)?;
    advance(1)?;
    driver.ceremony()?;
    driver.step(&["publish", "--election-event-id", &driver.event])?;
    advance(2)?;
    verify_published(&published_style(&driver)?, &driver.election)?;
    driver.scratch.close()?;
    Ok(())
}

fn verify_refusal(response: &Value) -> Result<()> {
    ensure!(
        response["data"]["insert_cast_vote"].is_null()
            && one(&response["errors"])?["extensions"]["code"]
                == "InsertFailedExceedsAllowedRevotes",
        "Expected revote limit refusal"
    );
    Ok(())
}

fn verify_results(
    results: &Value,
    names: &std::collections::BTreeMap<String, String>,
) -> Result<()> {
    let totals = one(&results["contests"])?;
    for (key, n) in [
        ("eligible", 2),
        ("total_votes", 1),
        ("total_valid_votes", 1),
        ("total_blank_votes", 0),
        ("total_invalid_votes", 0),
    ] {
        ensure!(totals[key] == n, "Unexpected {key}");
    }
    for (candidate, row) in crate::named_rows(results, names)? {
        let winner = candidate.name() == "Bob";
        ensure!(
            row["cast_votes"] == u64::from(winner),
            "Wrong replacement total"
        );
        ensure!(
            row.get("winning_position") == Some(&if winner { json!(1) } else { Value::Null }),
            "Expected Bob as sole winner"
        );
    }
    Ok(())
}

fn cast_until_refused(
    driver: &Driver,
    choices: &[&str],
    advance: &mut dyn FnMut(usize) -> Result<()>,
    start: usize,
) -> Result<()> {
    let token = driver.login(&fixture::voter(&driver.tag, 1))?;
    let mutation = portal::query(include_str!(
        "../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
    ))?;
    let mut accepted = std::collections::BTreeSet::new();
    for (i, &name) in choices.iter().enumerate() {
        advance(start + i)?;
        let status = driver.status(&token)?;
        let file = one(&status["get_ballot_files_urls"]["files"])?;
        ensure!(file["election_id"] == driver.election, "Wrong election");
        let style = driver.style(file)?;
        let marks = fixture::choices(&style, &driver.contest, &[name])?;
        let ballot = driver.encrypt(&style, &marks)?;
        ensure!(
            ballot["electionId"] == driver.election,
            "Wrong encrypted election"
        );
        let args = json!({"electionId":driver.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?});
        if i + 1 == choices.len() {
            verify_refusal(&driver.execute(Some(&token), mutation, args)?)?;
        } else {
            let data = driver.query(Some(&token), mutation, args)?;
            let receipt = &data["insert_cast_vote"];
            portal::check_receipt(&driver.event, &driver.election, &ballot, receipt)?;
            ensure!(
                accepted.insert(text(&receipt["id"])?.to_owned()),
                "Duplicate receipt"
            );
        }
    }
    advance(start + choices.len())?;
    let status = driver.status(&token)?;
    let votes = array(&status["cast_votes"])?;
    ensure!(
        votes.len() + 1 == choices.len(),
        "Expected only accepted ballots"
    );
    for vote in votes {
        ensure!(
            vote["election_id"] == driver.election
                && vote["election_event_id"] == driver.event
                && accepted.remove(text(&vote["id"])?),
            "Stored ballot differs from accepted receipts"
        );
    }
    ensure!(accepted.is_empty(), "Missing accepted ballots");
    Ok(())
}

fn omitted_document(tag: &str) -> Result<Value> {
    let mut doc = document(tag)?;
    let row = doc["elections"][0]
        .as_object_mut()
        .context("Missing synthetic election")?;
    ensure!(
        row.remove("num_allowed_revotes") == Some(json!(2)),
        "Expected a configured limit"
    );
    Ok(doc)
}

fn omitted(advance: &mut dyn FnMut(usize) -> Result<()>) -> Result<()> {
    let mut driver = Driver::new(1)?;
    driver.import(&omitted_document(&driver.tag)?)?;
    advance(1)?;
    let rows=driver.query(None,"query ($id:uuid!) { rows: sequent_backend_election(where:{id:{_eq:$id}}){num_allowed_revotes} }",json!({"id":driver.election}))?;
    ensure!(
        one(&rows["rows"])?.get("num_allowed_revotes") == Some(&Value::Null),
        "Non-null or missing stored field"
    );
    advance(2)?;
    driver.ceremony()?;
    driver.step(&["publish", "--election-event-id", &driver.event])?;
    driver.voting("OPEN")?;
    advance(3)?;
    cast_until_refused(&driver, &["Alice", "Bob"], advance, 4)?;
    driver.scratch.close()?;
    Ok(())
}

fn replacement(advance: &mut dyn FnMut(usize) -> Result<()>) -> Result<()> {
    let driver = imported(2)?;
    advance(1)?;
    driver.ceremony()?;
    driver.step(&["publish", "--election-event-id", &driver.event])?;
    driver.voting("OPEN")?;
    advance(2)?;
    cast_until_refused(&driver, &["Alice", "Bob", "Carol"], advance, 3)?;
    advance(7)?;
    let (_, results) = driver.tally()?;
    advance(8)?;
    verify_results(&results, &driver.names)?;
    driver.scratch.close()?;
    Ok(())
}

// The baseline is one import and publication on the SAME event. Two
// independently successful optional fixtures cannot stand in for it.
const BASELINE: Case = Case {
    id: "revote-limit-configuration",
    title: "A two-ballot limit survives import and publication",
    steps: &[
        "Import one voter and check the stored revote limit, channels and presentation",
        "Complete the key ceremony and publish the one-seat ballot",
        "Check the published revote limit, grace policy and maximum marks",
    ],
    run: |advance| {
        let driver = imported(1)?;
        check_stored(&driver)?;
        advance(1)?;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        let style = published_style(&driver)?;
        advance(2)?;
        verify_published(&style, &driver.election)?;
        driver.scratch.close()?;
        Ok(())
    },
};

pub fn baseline(out: &Path) -> Result<()> {
    execute(out, &[BASELINE])
}

pub fn run(out: &Path) -> Result<()> {
    execute(out, &CASES)
}

fn execute(out: &Path, cases: &[Case]) -> Result<()> {
    fs::create_dir_all(out)?;
    let mut failed = 0;
    for case in cases {
        let path = if case.id == BASELINE.id {
            out.to_path_buf()
        } else {
            let dir = out.join(case.id);
            fs::create_dir(&dir)?;
            dir
        };
        let mut step = 0;
        manifest(case, &path, step, "running")?;
        let result = (case.run)(&mut |index| {
            step = index;
            manifest(case, &path, index, "running")
        });
        // Never include a service response, credential or ballot in the report.
        let state = if result.is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: failed at {}", case.id, case.steps[step]);
            "failed"
        };
        manifest(case, &path, step, state)?;
    }
    ensure!(failed == 0, "{failed} native revote cases failed");
    Ok(())
}

#[test]
fn baseline_is_the_combined_three_step_contract() {
    let dir = tempfile::tempdir().unwrap();
    manifest(&BASELINE, dir.path(), 1, "failed").unwrap();
    let report: Value =
        serde_json::from_reader(fs::File::open(dir.path().join("run.json")).unwrap()).unwrap();
    assert_eq!(report["caseId"], "revote-limit-configuration");
    assert_eq!(report["steps"][0]["status"], "passed");
    assert_eq!(report["steps"][1]["status"], "failed");
    assert_eq!(report["steps"][2]["status"], "pending");
    assert!(report.get("source").is_none());
    assert!(CASES.iter().all(|c| c.id != BASELINE.id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_source_and_rejects_a_lost_limit_or_extra_mark() {
        let doc = document("test").unwrap();
        let mut stored = doc["elections"][0].clone();
        verify_stored(&stored).unwrap();
        stored["num_allowed_revotes"] = json!(1);
        assert!(verify_stored(&stored).is_err());
        let mut style = json!({"election_id":"demo","num_allowed_revotes":2,
            "election_presentation":doc["elections"][0]["presentation"],
            "contests":[doc["contests"][0]]});
        verify_published(&style, "demo").unwrap();
        style["contests"][0]["max_votes"] = json!(2);
        assert!(verify_published(&style, "demo").is_err());
    }

    #[test]
    fn failed_manifest_is_scoped_and_never_announces_a_tally() {
        let dir = tempfile::tempdir().unwrap();
        manifest(&CASES[1], dir.path(), 1, "failed").unwrap();
        let report: Value =
            serde_json::from_reader(fs::File::open(dir.path().join("run.json")).unwrap()).unwrap();
        assert_eq!(report["caseId"], "revote-limit-publication");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["steps"][0]["status"], "passed");
        assert_eq!(report["steps"][1]["status"], "failed");
        assert_eq!(report["steps"][2]["status"], "pending");
        assert_eq!(report["artifacts"], json!([]));
    }

    #[test]
    fn exact_refusal_not_generic_failure() {
        let mut row =
            json!({"errors":[{"extensions":{"code":"InsertFailedExceedsAllowedRevotes"}}]});
        verify_refusal(&row).unwrap();
        row["data"] = json!({"insert_cast_vote":{"id":"unexpected"}});
        assert!(verify_refusal(&row).is_err());
        assert!(verify_refusal(&json!({"errors":[{"extensions":{"code":"other"}}]})).is_err());
    }

    #[test]
    fn only_latest_accepted_ballot_counts() {
        let names = std::collections::BTreeMap::from([
            ("a".into(), "Alice".into()),
            ("b".into(), "Bob".into()),
            ("c".into(), "Carol".into()),
        ]);
        let mut data = json!({"contests":[{"eligible":2,"total_votes":1,"total_valid_votes":1,"total_blank_votes":0,"total_invalid_votes":0}],"candidates":[{"candidate_id":"a","cast_votes":0,"winning_position":null},{"candidate_id":"b","cast_votes":1,"winning_position":1},{"candidate_id":"c","cast_votes":0,"winning_position":null}]});
        verify_results(&data, &names).unwrap();
        data["candidates"][0]["cast_votes"] = json!(1);
        assert!(verify_results(&data, &names).is_err());
        data["candidates"][0]["cast_votes"] = json!(0);
        data["candidates"][2]["winning_position"] = json!(2);
        assert!(verify_results(&data, &names).is_err());
    }

    #[test]
    fn omits_limit_rather_than_sending_null_or_zero() {
        let doc = omitted_document("test").unwrap();
        assert!(doc["elections"][0].get("num_allowed_revotes").is_none());
        assert_eq!(doc["contests"][0]["max_votes"], 1);
    }

    #[test]
    fn titles_match_revote_suite() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/access/revote-limit.robot");
        let titles = source
            .split_once("*** Test Cases ***")
            .unwrap()
            .1
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with(char::is_whitespace));
        assert!(titles.eq(CASES.iter().map(|case| case.title)));
    }
}
