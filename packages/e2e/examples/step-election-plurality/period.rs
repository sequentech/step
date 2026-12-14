// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Do not collapse same-title cases. One suite imports only; the other
//! completes a ceremony and publishes before changing the election status.
use crate::{contracts, one, Driver};
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const CASES: &str = include_str!("period.json");
const ACCESS: &str = "scripts/e2e/robot/battery/access/access-refusals.robot";
const ELECTION: &str = "scripts/e2e/robot/battery/election/election_stack.robot";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    published: bool,
    opening: bool,
    accepted: bool,
}

pub(super) fn transition(
    driver: &Driver,
    requested: &str,
    accepted: bool,
    expected: &str,
) -> Result<()> {
    driver.configure()?;
    let out = driver.cli_output(
        "step",
        &[
            "update-election-voting-status",
            "--election-event-id",
            &driver.event,
            "--election-id",
            &driver.election,
            "--voting-status",
            requested,
            "--voting-channel",
            "ONLINE",
        ],
    )?;
    let ok = out.status.success()
        && !String::from_utf8_lossy(&out.stdout)
            .lines()
            .chain(String::from_utf8_lossy(&out.stderr).lines())
            .any(|line| line.trim_start().starts_with("Error!"));
    ensure!(ok == accepted, "Unexpected status change outcome");
    let stored = driver.query(
        None,
        "query($id:uuid!){rows:sequent_backend_election(where:{id:{_eq:$id}}){status}}",
        json!({"id":driver.election}),
    )?;
    ensure!(
        one(&stored["rows"])?["status"]["voting_status"] == expected,
        "Unexpected stored online status"
    );
    Ok(())
}

impl Case {
    fn input(&self) -> Value {
        if self.opening {
            json!({"election":{"presentation.initialization_report_policy":if self.accepted{"not-required"}else{"required"}}})
        } else {
            json!({"election":{"presentation.voting_period_end":if self.accepted{"allowed"}else{"disallowed"}}})
        }
    }
    fn states(&self) -> (&'static str, &'static str) {
        match (self.opening, self.accepted) {
            (true, true) => ("OPEN", "OPEN"),
            (true, false) => ("OPEN", "NOT_STARTED"),
            (false, true) => ("CLOSED", "CLOSED"),
            (false, false) => ("CLOSED", "OPEN"),
        }
    }
    fn execute(&self, stage: &mut usize) -> Result<()> {
        let mut driver = Driver::new(1)?;
        driver.import(&contracts::document(&driver.tag, &self.input())?)?;
        if self.published {
            *stage += 1;
            driver.ceremony()?;
            driver.step(&["publish", "--election-event-id", &driver.event])?;
        }
        if !self.opening {
            *stage += 1;
            if self.published {
                driver.voting("OPEN")?;
            } else {
                transition(&driver, "OPEN", true, "OPEN")?;
            }
        }
        *stage += 1;
        let (requested, expected) = self.states();
        transition(&driver, requested, self.accepted, expected)?;
        driver.scratch.close()?;
        Ok(())
    }
}

pub fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        let mut steps = vec![format!("Import {}", case.input()["election"])];
        if case.published {
            steps.push("Complete ceremony and publish".into());
        }
        if !case.opening {
            steps.push("Open online voting and confirm the stored status".into());
        }
        let (requested, expected) = case.states();
        let outcome = if case.accepted { "accept" } else { "refuse" };
        steps.push(format!(
            "Expect the election to {outcome} {requested} and store {expected}"
        ));
        let suite = if case.published { ELECTION } else { ACCESS };
        let report = |stage, state| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                suite,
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
    ensure!(failed == 0, "{failed} voting period checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transition_expectations_follow_both_original_suites() {
        let rows: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(rows.len(), 8);
        for case in rows {
            let source = if case.published {
                include_str!("../../../../scripts/e2e/robot/battery/election/election_stack.robot")
            } else {
                include_str!("../../../../scripts/e2e/robot/battery/access/access-refusals.robot")
            };
            let body = source
                .split_once(&case.title)
                .unwrap()
                .1
                .split("\n\n")
                .next()
                .unwrap();
            let (requested, stored) = case.states();
            assert!(body.contains(&format!(
                "tries to set online voting of the election to {requested}"
            )));
            assert!(body.contains(&format!(
                "stored online voting status of the election should be {stored}"
            )));
            assert!(body.contains(if case.accepted {
                "should be accepted"
            } else {
                "should be refused"
            }));
            let input = case.input();
            for (field, value) in input["election"].as_object().unwrap() {
                assert!(body.contains(field) && body.contains(value.as_str().unwrap()));
            }
        }
    }
}
