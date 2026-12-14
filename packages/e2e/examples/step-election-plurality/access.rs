// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! One synthetic voter follows the authored Alice → Bob → Carol script.
//! Every expected decision is a fixture value, not inferred from the settings.
use crate::{array, contracts, fixture, one, period, portal, revote, text, Driver};
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const CASES: &str = include_str!("access.json");
const SUITE: &str = "scripts/e2e/robot/battery/access/access-family.robot";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    limit: u8,
    online: bool,
    grace: String,
    end: String,
    report: String,
    opening: bool,
    closing: bool,
    attempts: [String; 3],
    stored: usize,
}

pub(super) fn rejection(response: &Value, expected: &str) -> Result<()> {
    let error = one(&response["errors"])?;
    ensure!(
        response["data"]["insert_cast_vote"].is_null(),
        "Unexpected receipt"
    );
    let code = text(&error["extensions"]["code"])?;
    let message = text(&error["message"])?;
    let matches = match expected {
        "refused for the revote limit" => code == "InsertFailedExceedsAllowedRevotes",
        "refused, online channel disabled" => {
            code == "CheckStatusFailed"
                && message.contains("CheckStatusFailed")
                && !message.contains("Voting Status")
        }
        "refused, voting not started" => {
            code == "CheckStatusFailed" && message.contains("is NOT_STARTED")
        }
        "refused, voting closed" => code == "CheckStatusFailed" && message.contains("is CLOSED"),
        _ => false,
    };
    ensure!(matches, "Unexpected refusal");
    Ok(())
}

impl Case {
    fn policy(&self, row: &Value) -> Result<()> {
        ensure!(
            row["grace_period_policy"] == self.grace
                && row["voting_period_end"] == self.end
                && row["initialization_report_policy"] == self.report,
            "Voting policies differ"
        );
        Ok(())
    }

    fn attempt(&self, driver: &Driver, token: &str, index: usize) -> Result<()> {
        let status = driver.status(token)?;
        let file = one(&status["get_ballot_files_urls"]["files"])?;
        ensure!(file["election_id"] == driver.election, "Wrong election");
        let style = driver.style(file)?;
        let choices = fixture::choices(&style, &driver.contest, &[fixture::CANDIDATES[index]])?;
        let ballot = driver.encrypt(&style, &choices)?;
        ensure!(
            ballot["electionId"] == driver.election,
            "Wrong encrypted election"
        );
        let mutation = portal::query(include_str!(
            "../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
        ))?;
        let args = json!({"electionId":driver.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?});
        let expected = &self.attempts[index];
        if expected == "accepted" {
            let result = driver.query(Some(token), mutation, args)?;
            portal::check_receipt(
                &driver.event,
                &driver.election,
                &ballot,
                &result["insert_cast_vote"],
            )?;
        } else {
            rejection(&driver.execute(Some(token), mutation, args)?, expected)?;
        }
        Ok(())
    }

    fn execute(&self, stage: &mut usize) -> Result<()> {
        let mut driver = Driver::new(1)?;
        let settings = json!({"election":{"num_allowed_revotes":self.limit,"voting_channels.online":self.online,"presentation.grace_period_policy":self.grace,"presentation.grace_period_secs":600,"presentation.voting_period_end":self.end,"presentation.initialization_report_policy":self.report}});
        driver.import(&contracts::document(&driver.tag, &settings)?)?;
        let data=driver.query(None,"query($id:uuid!){rows:sequent_backend_election(where:{id:{_eq:$id}}){num_allowed_revotes voting_channels presentation}}",json!({"id":driver.election}))?;
        let row = one(&data["rows"])?;
        ensure!(
            row["num_allowed_revotes"] == self.limit
                && row["voting_channels"]["online"] == self.online
                && row["presentation"]["grace_period_secs"] == 600,
            "Stored configuration differs"
        );
        self.policy(&row["presentation"])?;
        *stage = 1;
        driver.ceremony()?;
        driver.step(&["publish", "--election-event-id", &driver.event])?;
        let style = revote::published_style(&driver)?;
        ensure!(
            style["num_allowed_revotes"] == self.limit,
            "Published limit differs"
        );
        self.policy(&style["election_presentation"])?;
        *stage = 2;
        let opened = if self.opening { "OPEN" } else { "NOT_STARTED" };
        period::transition(&driver, "OPEN", self.opening, opened)?;
        *stage = 3;
        let token = driver.login(&fixture::voter(&driver.tag, 1))?;
        let status = driver.status(&token)?;
        let file = one(&status["get_ballot_files_urls"]["files"])?;
        ensure!(
            file["election_id"] == driver.election
                && file["num_allowed_revotes"] == self.limit
                && file["voting_channels"]["online"] == self.online,
            "Voter file differs"
        );
        *stage = 4;
        self.attempt(&driver, &token, 0)?;
        *stage = 5;
        self.attempt(&driver, &token, 1)?;
        *stage = 6;
        period::transition(
            &driver,
            "CLOSED",
            self.closing,
            if self.closing { "CLOSED" } else { opened },
        )?;
        *stage = 7;
        self.attempt(&driver, &token, 2)?;
        *stage = 8;
        let status = driver.status(&token)?;
        ensure!(
            array(&status["sequent_backend_cast_vote"])?
                .iter()
                .filter(|v| v["election_id"] == driver.election)
                .count()
                == self.stored,
            "Wrong stored count"
        );
        driver.scratch.close()?;
        Ok(())
    }
}

pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let decision = |ok| if ok { "accepted" } else { "refused" };
        let steps = [
            format!(
                "Import limit {}, online {}, {}, end {}, report {}",
                case.limit, case.online, case.grace, case.end, case.report
            ),
            "Check published limit and voting policies".into(),
            format!("Open: {}", decision(case.opening)),
            "Sign in and check voter ballot flags".into(),
            format!("Alice: {}", case.attempts[0]),
            format!("Bob: {}", case.attempts[1]),
            format!("Close: {}", decision(case.closing)),
            format!("Carol, same session: {}", case.attempts[2]),
            format!("Confirm {} stored ballots", case.stored),
        ];
        let report = |stage, state| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                SUITE,
                steps.iter().cloned(),
                stage,
                state,
            )
        };
        let mut stage = 0;
        report(stage, "running")?;
        let state = if case.execute(&mut stage).is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: {} failed", case.id, steps[stage]);
            "failed"
        };
        report(stage, state)?;
    }
    ensure!(failed == 0, "{failed} access checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_matrix_is_unchanged() {
        let source =
            include_str!("../../../../scripts/e2e/robot/battery/access/access-family.robot");
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 10);
        let decision = |ok| if ok { "accepted" } else { "refused" };
        for c in cases {
            let expected = format!(
                "{}\n    {}    {}    {}    {}    {}\n    ...    {}    {}    {}    {}    {}    {}",
                c.title,
                c.limit,
                c.online,
                c.grace,
                c.end,
                c.report,
                decision(c.opening),
                c.attempts[0],
                c.attempts[1],
                decision(c.closing),
                c.attempts[2],
                c.stored
            );
            assert!(source.contains(&expected), "{}", c.id);
        }
    }
    #[test]
    fn distinguishes_similar_refusals() {
        let response = json!({"errors":[{"message":"Voting Status is CLOSED","extensions":{"code":"CheckStatusFailed"}}]});
        rejection(&response, "refused, voting closed").unwrap();
        assert!(rejection(&response, "refused, online channel disabled").is_err());
        assert!(rejection(&response, "refused, voting not started").is_err());
        assert!(rejection(&response, "refused for the revote limit").is_err());
    }
}
