// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Port of the persisted and published configuration assertions in revote-limit.robot.
//! The separate cast/refuse/tally scenario remains in Robot.

use crate::{array, fixture, one, text, Driver};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const STEPS: [&str; 3] = [
    "Import one voter and check the stored revote limit, channels and presentation",
    "Complete the key ceremony and publish the one-seat ballot",
    "Check the published revote limit, grace policy and maximum marks",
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

fn manifest(out: &Path, step: usize, state: &str) -> Result<()> {
    let steps: Vec<_> = STEPS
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
    let mut value = json!({"schemaVersion":1,"caseId":"revote-limit-configuration",
        "title":"A two-ballot limit survives import and publication","steps":steps,"status":state,"artifacts":[]});
    if sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        value["buildSha"] = json!(sha);
    }
    let file = NamedTempFile::new_in(out)?;
    serde_json::to_writer(&file, &value)?;
    file.persist(out.join("run.json"))?;
    Ok(())
}

pub fn run(out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let mut step = 0;
    let result = (|| -> Result<()> {
        let mut advance = |index| {
            step = index;
            manifest(out, index, "running")
        };
        advance(0)?;
        let mut driver = Driver::new(1)?;
        driver.import(&document(&driver.tag)?)?;
        let stored = driver.query(
            None,
            "query ($event: uuid!, $id: uuid!) {
              rows: sequent_backend_election(where: {election_event_id: {_eq: $event}, id: {_eq: $id}}) {
                num_allowed_revotes voting_channels presentation
              }
            }",
            json!({"event":driver.event,"id":driver.election}),
        )?;
        verify_stored(one(&stored["rows"])?)?;
        advance(1)?;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        let style = published_style(&driver)?;
        advance(2)?;
        verify_published(&style, &driver.election)?;
        driver.scratch.close()?;
        manifest(out, step, "passed")
    })();
    if result.is_err() {
        let _ = manifest(out, step, "failed");
    }
    // Do not place raw service responses or any credential-bearing request data in the output.
    result.map_err(|_| {
        anyhow::anyhow!("Native revote configuration step {step} failed; see the report timeline")
    })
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
        manifest(dir.path(), 1, "failed").unwrap();
        let report: Value =
            serde_json::from_reader(fs::File::open(dir.path().join("run.json")).unwrap()).unwrap();
        assert_eq!(report["caseId"], "revote-limit-configuration");
        assert_eq!(report["status"], "failed");
        assert_eq!(report["steps"][0]["status"], "passed");
        assert_eq!(report["steps"][1]["status"], "failed");
        assert_eq!(report["steps"][2]["status"], "pending");
        assert_eq!(report["artifacts"], json!([]));
    }
}
