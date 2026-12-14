// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
pub(super) const CSS: &str = ".battery-results { --battery-election-css: 1; }";

pub(super) fn republish(d: &Driver, key: &str, stage: &mut usize) -> Result<()> {
    publish(d)?;
    d.voting("OPEN")?;
    *stage = 2;
    let (updated, reason) = if key == "slate-change" {
        let data = d.query(
            None,
            "query($id:uuid!){rows:sequent_backend_election(where:{id:{_eq:$id}}){annotations}}",
            json!({"id":d.election}),
        )?;
        let mut annotations = one(&data["rows"])?["annotations"].clone();
        let mut slate: Value = serde_json::from_str(text(&annotations["sequent.slates"])?)?;
        ensure!(one(&slate["slates"])?["id"] == "blue", "Wrong slate");
        let bob = d
            .names
            .iter()
            .find(|(_, name)| name.as_str() == "Bob")
            .context("Bob missing")?
            .0;
        slate["slates"][0]["members"] = json!({(d.contest.clone()):[bob]});
        annotations["sequent.slates"] = json!(slate.to_string());
        let data = d.query(
            None,
            "mutation($id:uuid!,$set:sequent_backend_election_set_input!){
         changed:update_sequent_backend_election(where:{id:{_eq:$id}},_set:$set){affected_rows}
        }",
            json!({"id":d.election,"set":{"annotations":annotations}}),
        )?;
        (
            data,
            Some("the slate configuration changed after voting started for this election"),
        )
    } else {
        let (input, why) = if key == "acclaim-change" {
            (
                json!({"is_acclaimed":true}),
                Some("changed is_acclaimed from false to true after voting started"),
            )
        } else {
            (json!({"description":"Elect one councillor"}), None)
        };
        let data = d.query(
            None,
            "mutation($id:uuid!,$set:sequent_backend_contest_set_input!){
            changed:update_sequent_backend_contest(where:{id:{_eq:$id}},_set:$set){affected_rows}
        }",
            json!({"id":d.contest,"set":input}),
        )?;
        (data, why)
    };
    ensure!(
        updated["changed"]["affected_rows"] == 1,
        "Wrong update count"
    );
    *stage = 3;
    let args = ["publish", "--election-event-id", &d.event];
    if let Some(reason) = reason {
        d.rejection(&args, reason, false)?;
    } else {
        d.step(&args)?;
    }
    Ok(())
}

// Post-tally writes a newer execution. Do not publish the earlier result id.
fn settled(d: &Driver) -> Result<(String, Value)> {
    let start = Instant::now();
    let session = loop {
        let data=d.query(None,"query($event:uuid!){
           rows:sequent_backend_tally_session(where:{election_event_id:{_eq:$event}},
           order_by:[{created_at:desc},{id:desc}]){id tally_type execution_status is_execution_completed annotations}
        }",json!({"event":d.event}))?;
        if let Some(row) = array(&data["rows"])?
            .iter()
            .find(|r| r["tally_type"].is_null() || r["tally_type"] == "ELECTORAL_RESULTS")
        {
            if row["execution_status"] == "SUCCESS"
                && row["is_execution_completed"] == true
                && row["annotations"]["is_post_task_completed"] == true
            {
                break text(&row["id"])?.to_owned();
            }
        }
        ensure!(
            start.elapsed() < Duration::from_secs(600),
            "Post-tally did not complete"
        );
        thread::sleep(Duration::from_secs(3));
    };
    let executions = d.query(
        None,
        "query($session:uuid!){
        rows:sequent_backend_tally_session_execution(where:{tally_session_id:{_eq:$session}},
        order_by:[{created_at:desc},{id:desc}],limit:1){id results_event_id}
    }",
        json!({"session":session}),
    )?;
    Ok((session, one(&executions["rows"])?.clone()))
}
fn check_manifest(manifest: &Value, id: &str, expected: bool) -> Result<()> {
    let css = manifest["custom_css"]["elections"]
        .as_object()
        .context("Missing election styles")?;
    if expected {
        ensure!(
            css.get(id) == Some(&json!(CSS)),
            "Missing authored election CSS"
        );
    } else {
        ensure!(
            !css.contains_key(id) && !manifest.to_string().contains("--battery-election-css"),
            "Unexpected election CSS"
        );
    }
    Ok(())
}

pub(super) fn results(d: &Driver, expected: bool, stage: &mut usize) -> Result<()> {
    publish(d)?;
    d.voting("OPEN")?;
    cast(d, 1, Outcome::Accepted)?;
    *stage = 2;
    d.tally()?;
    d.step(&["configure-results-website", "--election-event-id", &d.event])?;
    let (session, execution) = settled(d)?;
    let output = d.step(&[
        "publish-results",
        "--election-event-id",
        &d.event,
        "--tally-session-id",
        &session,
        "--tally-session-execution-id",
        text(&execution["id"])?,
        "--results-event-id",
        text(&execution["results_event_id"])?,
        "--election-id",
        &d.election,
        "--contest-id",
        &d.contest,
    ])?;
    let line = output
        .lines()
        .find(|s| s.contains("Publication ID:"))
        .context("Missing publication ID")?;
    let id = crate::last_id(line)?;
    let start = Instant::now();
    loop {
        let data=d.query(None,"query($id:uuid!){
            rows:sequent_backend_tally_results_publication(where:{id:{_eq:$id}}){publication_status manifest}
        }",json!({"id":id}))?;
        let row = one(&data["rows"])?;
        ensure!(row["publication_status"] != "Failed", "Publication failed");
        if row["publication_status"] == "Published" {
            *stage = 3;
            return check_manifest(&row["manifest"], &d.election, expected);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(600),
            "Results not published"
        );
        thread::sleep(Duration::from_secs(3));
    }
}

#[test]
fn styles_are_election_scoped() {
    let styled = json!({"custom_css":{"elections":{"a":CSS}}});
    let missing = json!({"custom_css":{"elections":{}}});
    assert!(check_manifest(&styled, "a", true).is_ok());
    assert!(check_manifest(&styled, "b", true).is_err());
    assert!(check_manifest(&styled, "b", false).is_err());
    assert!(check_manifest(&missing, "a", false).is_ok());
    assert!(check_manifest(&json!({}), "a", false).is_err());
}
