// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{authoring, import_checks, KEYCLOAK};

pub(super) fn label(d: &Driver, doc: &Value, stage: &mut usize) -> Result<()> {
    let mut filter = json!({"tenant_id":{"_eq":d.tenant}});
    if let Some(last) = import_checks::tasks(d, filter.clone(), 1)?.first() {
        filter["created_at"] = json!({"_gt":text(&last["created_at"])?});
    }
    let file = d.write("event.json", serde_json::to_vec(doc)?)?;
    d.configure()?;
    *stage = 1;
    let out = d.cli_output(
        "step",
        &["import-election", "--file-path", &file, "--is-local"],
    )?;
    let message = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    ensure!(
        !out.status.success()
            || message
                .lines()
                .any(|s| s.trim_start().starts_with("Error!")),
        "Expected refusal"
    );
    *stage = 2;
    const REASON: &str =
        "The election event's permission label is outside the user's permission labels";
    filter["execution_status"] = json!({"_eq":"FAILED"});
    let failures = import_checks::tasks(d, filter, 5)?;
    ensure!(
        message.contains(REASON)
            || failures
                .iter()
                .any(|r| r["logs"].to_string().contains(REASON)),
        "Unexpected import refusal"
    );
    *stage = 3;
    let rows=d.query(None,"query($external:String!){rows:sequent_backend_election(where:{external_id:{_eq:$external}}){id}}",json!({"external":doc["elections"][0]["external_id"]}))?;
    ensure!(
        array(&rows["rows"])?.is_empty(),
        "Rejected election was stored"
    );
    Ok(())
}

pub(super) fn lock(d: &Driver, locked: bool, stage: &mut usize) -> Result<()> {
    let response = d.query(
        None,
        "query($id:uuid!){rows:sequent_backend_election_event(where:{id:{_eq:$id}}){presentation}}",
        json!({"id":d.event}),
    )?;
    let expected = if locked {
        "locked-down"
    } else {
        "not-locked-down"
    };
    ensure!(
        one(&response["rows"])?["presentation"]["locked_down"] == expected,
        "Wrong lockdown"
    );
    *stage = 2;
    let args = ["publish", "--election-event-id", &d.event];
    if locked {
        d.configure()?;
        let out = d.cli_output("step", &args)?;
        ensure!(
            !out.status.success()
                || String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .chain(String::from_utf8_lossy(&out.stderr).lines())
                    .any(|s| s.trim_start().starts_with("Error!")),
            "Unexpected publication"
        );
        *stage = 3;
        let response=d.query(None,"query($id:uuid!){rows:sequent_backend_ballot_publication(where:{election_event_id:{_eq:$id}}){id}}",json!({"id":d.event}))?;
        ensure!(
            array(&response["rows"])?.is_empty(),
            "Unexpected publication row"
        );
    } else {
        d.step(&args)?;
        *stage = 3;
        ensure!(
            revote::published_style(d)?["election_event_presentation"]["locked_down"] == expected,
            "Wrong published lockdown"
        );
    }
    Ok(())
}

pub(super) fn archive(d: &Driver, archived: bool, stage: &mut usize) -> Result<()> {
    publish(d)?;
    d.voting("OPEN")?;
    if archived {
        let token = authoring::admin_token(d)?;
        let data=d.query(Some(&token),"mutation($id:uuid!){row:update_sequent_backend_election_event(where:{id:{_eq:$id}},_set:{is_archived:true}){affected_rows}}",json!({"id":d.event}))?;
        ensure!(data["row"]["affected_rows"] == 1, "Archive action failed");
    }
    let stored = d.query(
        None,
        "query($id:uuid!){rows:sequent_backend_election_event(where:{id:{_eq:$id}}){is_archived}}",
        json!({"id":d.event}),
    )?;
    ensure!(
        one(&stored["rows"])?["is_archived"] == archived,
        "Wrong archive state"
    );
    *stage = 2;
    cast(
        d,
        1,
        if archived {
            Outcome::Archived
        } else {
            Outcome::Accepted
        },
    )?;
    let count = usize::from(!archived);
    inspect(d, count)?;
    *stage = 3;
    d.configure()?;
    d.cli_output(
        "step",
        &[
            "update-event-voting-status",
            "--election-event-id",
            &d.event,
            "--voting-status",
            "CLOSED",
            "--voting-channel",
            "ONLINE",
        ],
    )?;
    let status = inspect(d, count)?;
    ensure!(
        one(&status["rows"])?["status"]["voting_status"]
            == if archived { "OPEN" } else { "CLOSED" },
        "Wrong closing status"
    );
    Ok(())
}

pub(super) fn configured(d: &Driver, key: &str, stage: &mut usize) -> Result<()> {
    d.step(&["publish", "--election-event-id", &d.event])?;
    revote::published_style(d)?;
    *stage = 2;
    match key {
        "forced" | "detected" => {
            let realm: Value = d
                .http
                .get(format!("{KEYCLOAK}/admin/realms/{}", d.realm()))
                .bearer_auth(d.master_token()?)
                .send()?
                .error_for_status()?
                .json()?;
            *stage = 3;
            let attrs = &realm["attributes"];
            if key == "forced" {
                ensure!(
                    realm["defaultLocale"] == "fr"
                        && attrs["language_detection_policy"] == "force-default"
                        && attrs["forced_language_code"] == "fr",
                    "Wrong forced language"
                );
            } else {
                ensure!(
                    realm.is_object()
                        && attrs["language_detection_policy"].is_null()
                        && attrs["forced_language_code"].is_null(),
                    "Language unexpectedly forced"
                );
            }
        }
        "logs-show" | "logs-hide" => {
            let token = d.login(&fixture::voter(&d.tag, 1))?;
            let query = portal::query(include_str!(
                "../../../../../packages/voting-portal/src/queries/listCastVoteMessages.ts"
            ))?;
            let response=d.execute(Some(&token),query,json!({"tenantId":d.tenant,"electionEventId":d.event,"electionId":d.election,"ballotId":""}))?;
            *stage = 3;
            let listed = &response["data"]["list_cast_vote_messages"];
            if key == "logs-show" {
                ensure!(
                    response["errors"].is_null() && listed.is_object(),
                    "Expected visible log"
                );
            } else {
                ensure!(
                    listed.is_null()
                        && text(&one(&response["errors"])?["message"])?
                            .contains("show_cast_vote_logs policy is enabled"),
                    "Wrong log policy refusal"
                );
            }
        }
        _ => bail!("Unknown event policy"),
    }
    Ok(())
}
