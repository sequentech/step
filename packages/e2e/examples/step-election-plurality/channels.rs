// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Same synthetic ballot, same services, only the online flag changes.
use crate::{array, contracts, fixture, one, portal, text, Driver};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::path::Path;

const SUITE: &str = "scripts/e2e/robot/battery/event/voting-channels.robot";
const ONLINE: [(&str, &str, bool); 2] = [
    (
        "online-accepted",
        "An election that offers online voting accepts an online ballot",
        true,
    ),
    (
        "online-refused",
        "An election that does not offer online voting refuses an online ballot",
        false,
    ),
];

fn refused(response: &Value) -> Result<()> {
    let error = one(&response["errors"])?;
    ensure!(
        response["data"]["insert_cast_vote"].is_null()
            && error["extensions"]["code"] == "CheckStatusFailed"
            && error["message"] == "CheckStatusFailed",
        "Wrong channel refusal"
    );
    Ok(())
}
fn execute(online: bool, stage: &mut usize) -> Result<()> {
    let mut driver = Driver::new(1)?;
    let doc = contracts::document(
        &driver.tag,
        &json!({"election":{"voting_channels":{
          "online":online,"kiosk":false,"telephone":false,"paper":false,"early_voting":false
        }}}),
    )?;
    driver.import(&doc)?;
    *stage = 1;
    driver.ceremony()?;
    driver.step(&["publish", "--election-event-id", &driver.event])?;
    if online {
        driver.voting("OPEN")?;
    } else {
        // Event-wide opening skips an election without the online channel.
        // Check the stored election status so the refusal distinguishes the two policies.
        crate::period::transition(&driver, "OPEN", true, "OPEN")?;
    }
    *stage = 2;
    let token = driver.login(&fixture::voter(&driver.tag, 1))?;
    let status = driver.status(&token)?;
    let file = one(&status["get_ballot_files_urls"]["files"])?;
    ensure!(file["election_id"] == driver.election, "Wrong election");
    let style = driver.style(file)?;
    let ballot = driver.encrypt(
        &style,
        &fixture::choices(&style, &driver.contest, &["Alice"])?,
    )?;
    ensure!(
        ballot["electionId"] == driver.election,
        "Wrong encrypted election"
    );
    *stage = 3;
    let mutation = portal::query(include_str!(
        "../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
    ))?;
    let args = json!({"electionId":driver.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?});
    if online {
        let data = driver.query(Some(&token), mutation, args)?;
        portal::check_receipt(
            &driver.event,
            &driver.election,
            &ballot,
            &data["insert_cast_vote"],
        )?;
    } else {
        refused(&driver.execute(Some(&token), mutation, args)?)?;
    }
    *stage = 4;
    // OVCS removed sequent_backend_cast_vote. Use the synthetic voter's
    // own list, exactly like BatteryElection.stored_ballots.
    let data = driver.query(
        Some(&token),
        "query ($event:String!) { get_voter_cast_votes(election_event_id:$event) { election_id status } }",
        json!({"event":driver.event}),
    )?;
    let rows = array(&data["get_voter_cast_votes"])?;
    ensure!(
        rows.iter()
            .filter(|row| row["election_id"] == driver.election && row["status"] == "valid")
            .count()
            == usize::from(online),
        "Wrong valid ballot count"
    );
    driver.scratch.close()?;
    Ok(())
}

pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for (id, title, online) in ONLINE {
        let mut stage = 0;
        let steps = [
            "Import one eligible voter",
            "Complete ceremony, publish and open",
            "Sign in and encrypt a selection for Alice",
            if online {
                "Match the ballot receipt"
            } else {
                "Expect CheckStatusFailed as code and message"
            },
            if online {
                "Count one valid ballot"
            } else {
                "Confirm no valid ballot"
            },
        ];
        let report = |step, state| {
            contracts::write_record(root, id, title, SUITE, steps.map(String::from), step, state)
        };
        report(0, "running")?;
        let state = if execute(online, &mut stage).is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{id}: {} failed", steps[stage]);
            "failed"
        };
        report(stage, state)?;
    }
    ensure!(failed == 0, "{failed} online channel checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_online_contracts() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/event/voting-channels.robot");
        assert!(source
            .lines()
            .filter(|s| s.starts_with("An election "))
            .eq(ONLINE.iter().map(|c| c.1)));
        let mut response = json!({"errors":[{"extensions":{"code":"CheckStatusFailed"},"message":"CheckStatusFailed"}]});
        refused(&response).unwrap();
        response["errors"][0]["message"] = json!("unrelated failure");
        assert!(refused(&response).is_err());
    }
}
