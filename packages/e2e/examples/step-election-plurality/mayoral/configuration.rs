// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn configure(doc: &mut Value, key: &str) {
    let p = &mut doc["election_event"]["presentation"];
    match key {
        "report" => return,
        "alternative" => {
            p["contest_encryption_policy"] = json!("multiple-contests");
            p["decoded_ballot_inclusion_policy"] = json!("included");
            p["delegated_voting_policy"] = json!("enabled");
            p["weighted_voting_policy"] = json!("areas-weighted-voting");
            return;
        }
        _ => p["weighted_voting_policy"] = json!("voters-weighted-voting"),
    }
    match key {
        "delegated" => p["delegated_voting_policy"] = json!("enabled"),
        "decoded" => p["decoded_ballot_inclusion_policy"] = json!("included"),
        "weight" => doc["areas"][0]["annotations"] = json!({"weight":3}),
        "runoff" => {
            doc["contests"][0]["counting_algorithm"] = json!("instant-runoff");
            doc["contests"][0]["max_votes"] = json!(3);
        }
        _ => (),
    }
}
fn saved(event: &Event, key: &str) -> Result<()> {
    let d = event.d;
    let (config, expected) = match key {
        "report" => (
            json!({"report_content_template_id":"battery-results-template","consolidated_report_policy":"generate"}),
            json!({"contest_encryption_policy":"single-contest","decoded_ballots_inclusion_policy":"not-included","delegated_voting_policy":"disabled","weighted_voting_policy":"disabled-weighted-voting","vote_weight_batches":null,"report_content_template_id":"battery-results-template","consolidated_report_policy":"generate"}),
        ),
        "alternative" => (
            json!({"consolidated_report_policy":"do-not-generate"}),
            json!({"contest_encryption_policy":"multiple-contests","decoded_ballots_inclusion_policy":"included","delegated_voting_policy":"enabled","weighted_voting_policy":"areas-weighted-voting","vote_weight_batches":null,"report_content_template_id":null,"consolidated_report_policy":"do-not-generate"}),
        ),
        "batches" => (
            json!({}),
            json!({"weighted_voting_policy":"voters-weighted-voting","vote_weight_batches":32}),
        ),
        _ => bail!("Unknown tally configuration"),
    };
    let token = crate::authoring::admin_token(d)?;
    let answer=d.query(Some(&token),r#"mutation($event:uuid!, $elections:[uuid!]!, $configuration:jsonb) {
    create_tally_ceremony(election_event_id:$event,election_ids:$elections,configuration:$configuration,tally_type:"ELECTORAL_RESULTS"){tally_session_id}
 }"#,json!({"event":d.event,"elections":[d.election],"configuration":config}))?;
    let session = text(&answer["create_tally_ceremony"]["tally_session_id"])?;
    let data = d.query(
        None,
        "query($id:uuid!){rows:sequent_backend_tally_session(where:{id:{_eq:$id}}){configuration}}",
        json!({"id":session}),
    )?;
    let stored = &one(&data["rows"])?["configuration"];
    for (field, value) in expected.as_object().context("Missing expectations")? {
        ensure!(
            stored[field] == *value,
            "Incorrect stored tally configuration"
        );
    }
    Ok(())
}

pub(super) fn check(event: &Event, key: &str, stage: &mut usize) -> Result<()> {
    event.publish()?;
    event.d.voting("OPEN")?;
    if key == "paper" {
        sheets::approved(event)?;
    }
    event.d.voting("CLOSED")?;
    *stage = 3;
    let reason = match key {
        "delegated" => "Delegated voting and voter-weighted voting cannot both be enabled",
        "decoded" => "Decoded ballots cannot be included in the results",
        "weight" => "still carry an area weight",
        "runoff" => "only supports the plurality-at-large counting algorithm",
        "paper" => "Approved tally sheets cannot be counted when voter-weighted voting is enabled",
        _ => return saved(event, key),
    };
    event.d.rejection(
        &[
            "start-tally",
            "--election-event-id",
            &event.d.event,
            "--tally-type",
            "ELECTORAL_RESULTS",
        ],
        reason,
        false,
    )
}
