// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Individual synthetic stack stories. Keep permission and visibility checks
//! in the same application role as the source scenario.
mod policies;
mod publication;
use crate::{access, array, contracts, fixture, mayoral, one, portal, revote, text, Driver};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
const CASES: &str = include_str!("../service.json");
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    suite: String,
}

fn publish(d: &Driver) -> Result<Value> {
    d.ceremony()?;
    d.step(&["publish", "--election-event-id", &d.event])?;
    revote::published_style(d)
}

enum Outcome {
    Accepted,
    NotStarted,
    Archived,
}

fn cast(d: &Driver, number: usize, outcome: Outcome) -> Result<String> {
    let token = d.login(&fixture::voter(&d.tag, number))?;
    let status = d.status(&token)?;
    let file = one(&status["get_ballot_files_urls"]["files"])?;
    ensure!(file["election_id"] == d.election, "Wrong election");
    let style = d.style(file)?;
    let choices = if number == 1 {
        fixture::choices(&style, &d.contest, &["Alice"])?
    } else {
        let contest = one(&style["contests"])?;
        ensure!(contest["id"] == d.contest, "Wrong contest");
        let decline = number == 3;
        if decline {
            ensure!(
                style["election_presentation"]["decline_to_vote_policy"] == "enabled"
                    && style["election_event_presentation"]["contest_encryption_policy"]
                        == "multiple-contests",
                "Decline not offered"
            );
        }
        let options = array(&contest["candidates"])?
            .iter()
            .map(|r| json!({"id":r["id"],"selected":-1,"write_in_text":null}))
            .collect::<Vec<_>>();
        json!([{"contest_id":d.contest,"is_explicit_invalid":false,"is_decline_to_vote":decline,"is_blank_ballot":false,
        "invalid_errors":[],"invalid_alerts":[],"choices":options}])
    };
    let ballot = d.encrypt(&style, &choices)?;
    ensure!(ballot["electionId"] == d.election, "Wrong target election");
    let mutation = portal::query(include_str!(
        "../../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
    ))?;
    let response=d.execute(Some(&token),mutation,json!({"electionId":d.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?}))?;
    let receipt = &response["data"]["insert_cast_vote"];
    match outcome {
        Outcome::Accepted => {
            ensure!(response["errors"].is_null(), "Cast request failed");
            portal::check_receipt(&d.event, &d.election, &ballot, receipt)?;
        }
        Outcome::Archived => {
            let err = one(&response["errors"])?;
            ensure!(
                receipt.is_null()
                    && err["extensions"]["code"] == "CheckStatusFailed"
                    && err["message"] == "Election event is archived",
                "Wrong archived refusal"
            );
        }
        Outcome::NotStarted => access::rejection(&response, "refused, voting not started")?,
    }
    Ok(token)
}

fn inspect(d: &Driver, expected: usize) -> Result<Value> {
    let data = d.query(
        None,
        r#"query($id:uuid!){
        rows:sequent_backend_election(where:{id:{_eq:$id}}){status}
        valid:sequent_backend_cast_vote(where:{election_id:{_eq:$id},status:{_eq:"valid"}}){id}
        all:sequent_backend_cast_vote(where:{election_id:{_eq:$id}}){annotations}
    }"#,
        json!({"id":d.election}),
    )?;
    ensure!(
        array(&data["valid"])?.len() == expected,
        "Unexpected ballot count"
    );
    Ok(data)
}

fn council(d: &Driver, packed: bool, enabled: bool, stage: &mut usize) -> Result<()> {
    let encryption = if packed {
        "multiple-contests"
    } else {
        "single-contest"
    };
    let decline = if enabled { "enabled" } else { "disabled" };
    let data=d.query(None,"query($event:uuid!){
        events:sequent_backend_election_event(where:{id:{_eq:$event}}){presentation}
        elections:sequent_backend_election(where:{election_event_id:{_eq:$event}}){presentation}
        contests:sequent_backend_contest(where:{election_event_id:{_eq:$event}}){presentation min_votes}
    }",json!({"event":d.event}))?;
    ensure!(
        one(&data["events"])?["presentation"]["contest_encryption_policy"] == encryption
            && one(&data["elections"])?["presentation"]["decline_to_vote_policy"] == decline
            && one(&data["contests"])?["presentation"]["blank_vote_policy"] == "allowed"
            && one(&data["contests"])?["min_votes"] == 0,
        "Wrong stored council settings"
    );
    let style = publish(d)?;
    d.voting("OPEN")?;
    ensure!(
        style["election_presentation"]["decline_to_vote_policy"] == decline
            && style["election_event_presentation"]["contest_encryption_policy"] == encryption,
        "Wrong published policies"
    );
    *stage = 2;
    let n = if enabled && packed { 3 } else { 2 };
    for number in 1..=n {
        cast(d, number, Outcome::Accepted)?;
    }
    inspect(d, n)?;
    *stage = 3;
    let (_, result) = d.tally()?;
    let contest = one(&result["contests"])?;
    ensure!(
        contest["total_valid_votes"] == 2
            && contest["total_blank_votes"] == 1
            && contest["total_invalid_votes"] == 0,
        "Expected two valid, one blank, zero invalid"
    );
    for (candidate, row) in crate::named_rows(&result, &d.names)? {
        ensure!(
            row["cast_votes"] == u64::from(candidate.name() == "Alice"),
            "Wrong candidate tally"
        );
    }
    Ok(())
}
fn early(d: &Driver, allowed: bool, stage: &mut usize) -> Result<()> {
    let rows = d.query(
        None,
        "query($event:uuid!){
        elections:sequent_backend_election(where:{election_event_id:{_eq:$event}}){voting_channels}
        areas:sequent_backend_area(where:{election_event_id:{_eq:$event}}){presentation}
    }",
        json!({"event":d.event}),
    )?;
    ensure!(
        one(&rows["elections"])?["voting_channels"]["early_voting"] == true
            && one(&rows["areas"])?["presentation"]["allow_early_voting"]
                == if allowed {
                    "allow_early_voting"
                } else {
                    "no_early_voting"
                },
        "Wrong early policy"
    );
    publish(d)?;
    d.step(&[
        "update-election-voting-status",
        "--election-event-id",
        &d.event,
        "--election-id",
        &d.election,
        "--voting-status",
        "OPEN",
        "--voting-channel",
        "EARLY_VOTING",
    ])?;
    let before = inspect(d, 0)?;
    let status = &one(&before["rows"])?["status"];
    ensure!(
        status["early_voting_status"] == "OPEN" && status["voting_status"] == "NOT_STARTED",
        "Unexpected channels"
    );
    *stage = 2;
    let token = cast(
        d,
        1,
        if allowed {
            Outcome::Accepted
        } else {
            Outcome::NotStarted
        },
    )?;
    *stage = 3;
    let expected = usize::from(allowed);
    let after = inspect(d, expected)?;
    ensure!(
        one(&after["rows"])?["status"]["voting_status"] == "NOT_STARTED",
        "Online channel changed"
    );
    if allowed {
        ensure!(
            one(&after["all"])?["annotations"]["voting_channel"] == "EARLY_VOTING",
            "Wrong channel"
        );
    }
    let voter = d.status(&token)?;
    ensure!(
        array(&voter["sequent_backend_cast_vote"])?
            .iter()
            .filter(|r| r["election_id"] == d.election)
            .count()
            == expected,
        "Voter's stored count differs"
    );
    Ok(())
}

impl Case {
    fn key(&self) -> Result<&str> {
        self.id.strip_prefix("service-").context("Bad case id")
    }
    fn document(&self, tag: &str) -> Result<Value> {
        let key = self.key()?;
        let overlay = match key {
            "packed-on" | "packed-off" | "single-on" | "single-off" => json!({
                "event":{"presentation.contest_encryption_policy":if key.starts_with("packed"){"multiple-contests"}else{"single-contest"}},
                "election":{"presentation.decline_to_vote_policy":if key.ends_with("-on"){"enabled"}else{"disabled"},"presentation.blank_ballots_policy":"disabled"},
                "contest":{"presentation.blank_vote_policy":"allowed","min_votes":0}
            }),
            "early-yes" | "early-no" => {
                json!({"event":{"voting_channels.early_voting":true},"election":{"voting_channels.early_voting":true,"presentation.initialization_report_policy":"not-required"},
            "area":{"presentation.allow_early_voting":if key=="early-yes"{"allow_early_voting"}else{"no_early_voting"}}})
            }
            "css-on" => json!({"election":{"presentation.css":publication::CSS}}),
            "css-off" => json!({}),
            "slate-change" => {
                json!({"slates":r#"{"version":1,"slates":[{"id":"blue","name":{"en":"Blue team"},"members":{"{contest}":["{Alice}"]}}]}"#})
            }
            "acclaim-change" | "description-change" => json!({"contest":{"is_acclaimed":false}}),
            "locked" | "unlocked" => {
                json!({"event":{"presentation.locked_down":if key=="locked"{"locked-down"}else{"not-locked-down"}}})
            }
            "logs-show" | "logs-hide" | "forced" | "detected" => {
                let events: Value = serde_json::from_str(contracts::EVENTS)?;
                events[if matches!(key, "logs-show" | "forced") {
                    "A"
                } else {
                    "B"
                }]
                .clone()
            }
            "archived" | "active" => json!({"event":{"is_archived":false}}),
            "label" => json!({"event":{"permission_label":"robot-label-held-by-nobody"}}),
            _ => bail!("Unknown service scenario"),
        };
        let mut doc = contracts::document(tag, &overlay)?;
        if key == "css-off" {
            doc["elections"][0]["presentation"]
                .as_object_mut()
                .context("No presentation")?
                .remove("css");
        }
        Ok(doc)
    }
    fn execute(&self, d: &mut Driver, stage: &mut usize) -> Result<()> {
        let key = self.key()?;
        let doc = self.document(&d.tag)?;
        if key == "label" {
            return policies::label(d, &doc, stage);
        }
        d.import(&doc)?;
        *stage = 1;
        match key {
            "packed-on" | "packed-off" | "single-on" | "single-off" => {
                council(d, key.starts_with("packed"), key.ends_with("-on"), stage)
            }
            "early-yes" | "early-no" => early(d, key == "early-yes", stage),
            "css-on" | "css-off" => publication::results(d, key == "css-on", stage),
            "slate-change" | "acclaim-change" | "description-change" => {
                publication::republish(d, key, stage)
            }
            "locked" | "unlocked" => policies::lock(d, key == "locked", stage),
            "archived" | "active" => policies::archive(d, key == "archived", stage),
            _ => policies::configured(d, key, stage),
        }
    }
    fn steps(&self) -> Result<[&str; 5]> {
        let middle = match self.key()? {
            "early-yes" | "early-no" => [
                "Verify area policy and open only early voting",
                "Check the response to Alice's ballot",
                "Check voter counts, ballot box and channel",
            ],
            "css-on" | "css-off" => [
                "Publish, open and cast for Alice",
                "Tally and publish the settled execution",
                "Check the election CSS in the publication manifest",
            ],
            "slate-change" | "acclaim-change" | "description-change" => [
                "Publish and open online voting",
                "Save the single authored change",
                "Verify the republication decision and reason",
            ],
            "locked" | "unlocked" => [
                "Read lockdown setting",
                "Try to publish",
                "Check publications and policy",
            ],
            "logs-show" | "logs-hide" => [
                "Publish event",
                "Request cast vote log as voter",
                "Check the log decision and refusal reason",
            ],
            "forced" | "detected" => [
                "Publish event",
                "Read voter realm settings",
                "Verify default and forced locale policy",
            ],
            "archived" | "active" => [
                "Publish and open the configured event",
                "Check the cast decision and ballot count",
                "Request closure and check stored status",
            ],
            "label" => [
                "Reject the labelled import",
                "Check the precise refusal",
                "Verify the election was not stored",
            ],
            _ => [
                "Check stored and published council settings",
                "Verify accepted ballots and ballot box",
                "Tally and check valid, blank and candidate counts",
            ],
        };
        Ok([
            if self.key()? == "label" {
                "Prepare labelled fixture"
            } else {
                "Import event and voter census"
            },
            middle[0],
            middle[1],
            middle[2],
            "Clean up isolated test fixture",
        ])
    }
}

pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let steps = case.steps()?;
        let report = |stage, status| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                &format!("scripts/e2e/robot/battery/{}.robot", case.suite),
                steps.iter().map(|s| s.to_string()),
                stage,
                status,
            )
        };
        let mut stage = 0;
        report(stage, "running")?;
        let mut d = Driver::new(if case.suite == "ballot/ballot-stack" {
            3
        } else {
            1
        })?;
        let result = case.execute(&mut d, &mut stage);
        if result.is_ok() {
            stage = 4;
        }
        let cleanup = if d.event.is_empty() || case.key()? == "archived" {
            Ok(())
        } else {
            mayoral::archive(&d)
        };
        let closed = d.scratch.close();
        if result.is_err() || cleanup.is_err() || closed.is_err() {
            failed += 1;
            eprintln!("{}: {} failed", case.id, steps[stage]);
            report(stage, "failed")?;
        } else {
            report(stage, "passed")?;
        }
        cleanup?;
        closed?;
    }
    ensure!(failed == 0, "{failed} individual service cases failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_stories_and_inputs() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 20);
        for c in &cases {
            let source = std::fs::read_to_string(format!(
                "{}/../../scripts/e2e/robot/battery/{}.robot",
                env!("CARGO_MANIFEST_DIR"),
                c.suite
            ))
            .unwrap();
            assert!(source.lines().any(|s| s == c.title));
            let doc = c.document("test").unwrap();
            assert_eq!(doc["contests"][0]["max_votes"], 1);
            assert_eq!(c.steps().unwrap().len(), 5);
            match c.key().unwrap() {
                "css-off" => assert!(doc["elections"][0]["presentation"].get("css").is_none()),
                "slate-change" => assert!(doc["elections"][0]["annotations"]["sequent.slates"]
                    .as_str()
                    .unwrap()
                    .contains(text(&doc["candidates"][0]["id"]).unwrap())),
                "early-yes" | "early-no" => {
                    assert_eq!(doc["elections"][0]["voting_channels"]["early_voting"], true)
                }
                _ => {}
            }
        }
    }
}
