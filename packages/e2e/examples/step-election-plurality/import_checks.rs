// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Configuration import validation on an isolated, sequential synthetic stack.
//! Never make CLI output, task logs or request bodies part of published evidence.
use crate::{array, contracts, one, text, Driver};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const CASES: &str = include_str!("import_checks.json");
const SUITE: &str = "scripts/e2e/robot/battery/event/settings-refused-at-import.robot";

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Control,
    Task,
    File,
    Omit,
    Combination,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    kind: Kind,
    step: Option<String>,
    owner: Option<String>,
    path: Option<String>,
    value: Option<Value>,
    reason: Option<String>,
}

pub(super) fn tasks(driver: &Driver, filter: Value, limit: usize) -> Result<Vec<Value>> {
    let response = driver.query(
        None,
        "query($where:sequent_backend_tasks_execution_bool_exp!,$limit:Int!){
        rows: sequent_backend_tasks_execution(where:$where,order_by:{created_at:desc},limit:$limit){
          created_at execution_status logs
        }
    }",
        json!({"where":filter,"limit":limit}),
    )?;
    Ok(array(&response["rows"])?.to_vec())
}

impl Case {
    fn fixture(&self, tag: &str) -> Result<Value> {
        let overlay = match self.kind {
            Kind::Combination => self.value.clone().context("Missing settings")?,
            Kind::Control | Kind::Omit => json!({}),
            _ => {
                let owner = self.owner.as_deref().context("Missing owner")?;
                let path = self.path.as_deref().context("Missing field")?;
                json!({(owner):{(path):self.value.as_ref().context("Missing test value")?}})
            }
        };
        let mut doc = contracts::document(tag, &overlay)?;
        if self.kind == Kind::Omit {
            let path = self.path.as_deref().context("Missing field")?;
            ensure!(
                doc["election_event"]
                    .as_object_mut()
                    .context("Missing event")?
                    .remove(path)
                    .is_some(),
                "Expected field absent before omission"
            );
        }
        Ok(doc)
    }

    fn matches(&self, diagnostic: &str, failed: &[Value]) -> Result<()> {
        let reason = self
            .reason
            .as_deref()
            .context("Missing refusal expectation")?;
        if self.kind == Kind::Task {
            ensure!(
                diagnostic.contains("Import election event task failed"),
                "Expected task rejection"
            );
            let step = format!(
                "Error processing election event file: {}",
                self.step.as_deref().context("Missing import step")?
            );
            ensure!(
                failed.iter().any(|row| row["execution_status"] == "FAILED"
                    && row["logs"]
                        .as_array()
                        .is_some_and(|logs| logs.iter().any(|item| item["log_text"]
                            .as_str()
                            .or_else(|| item.as_str())
                            .is_some_and(|s| {
                                let message = s.replace("\\\"", "\"");
                                message.contains(&step) && message.contains(reason)
                            })))),
                "No failed task entry matched both the step and the reason"
            );
        } else {
            ensure!(
                diagnostic.replace("\\\"", "\"").contains(reason),
                "Missing file validation reason"
            );
        }
        Ok(())
    }

    fn execute(&self, stage: &mut usize) -> Result<()> {
        let mut driver = Driver::new(1)?;
        let doc = self.fixture(&driver.tag)?;
        let external = text(&doc["elections"][0]["external_id"])?;
        *stage = 1;
        if self.kind == Kind::Control {
            driver.import(&doc)?;
        } else {
            driver.configure()?;
            let file = driver.write("event.json", serde_json::to_vec(&doc)?)?;
            let mut filter = json!({"tenant_id":{"_eq":driver.tenant}});
            if self.kind == Kind::Task {
                if let Some(last) = tasks(&driver, filter.clone(), 1)?.first() {
                    filter["created_at"] = json!({"_gt":text(&last["created_at"])?});
                }
            }
            let output = driver.cli_output(
                "step",
                &["import-election", "--file-path", &file, "--is-local"],
            )?;
            let diagnostic = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            ensure!(
                !output.status.success()
                    || diagnostic
                        .lines()
                        .any(|line| line.trim_start().starts_with("Error!")),
                "Expected rejection"
            );
            *stage = 2;
            let failed = if self.kind == Kind::Task {
                filter["execution_status"] = json!({"_eq":"FAILED"});
                tasks(&driver, filter, 5)?
            } else {
                vec![]
            };
            self.matches(&diagnostic, &failed)?;
        }
        *stage = 3;
        let response = driver.query(
            None,
            "query ($external:String!){
            rows:sequent_backend_election(where:{external_id:{_eq:$external}}){election_event_id}
        }",
            json!({"external":external}),
        )?;
        if self.kind == Kind::Control {
            ensure!(
                one(&response["rows"])?["election_event_id"] == driver.event,
                "Imported control not found"
            );
        } else {
            ensure!(
                array(&response["rows"])?.is_empty(),
                "Rejected election was stored"
            );
        }
        driver.scratch.close()?;
        Ok(())
    }
}

pub fn run(root: &Path) -> Result<()> {
    let cases: Vec<Case> = serde_json::from_str(CASES)?;
    let mut failed = 0;
    for case in cases {
        let mut stage = 0;
        let titles = if case.kind == Kind::Control {
            [
                "Prepare the control fixture",
                "Import the unchanged election",
                "Check the imported roster",
                "Find the event by election code",
            ]
        } else {
            [
                "Prepare one changed setting",
                "Check that import refuses the file",
                case.reason.as_deref().context("Missing expected reason")?,
                "Check that no election was stored",
            ]
        };
        let report = |stage, state| {
            contracts::write_record(
                root,
                &case.id,
                &case.title,
                SUITE,
                titles.map(String::from),
                stage,
                state,
            )
        };
        report(stage, "running")?;
        let status = if case.execute(&mut stage).is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: step {} failed", case.id, stage + 1);
            "failed"
        };
        report(stage, status)?;
    }
    ensure!(failed == 0, "{failed} import checks failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_original_cases_prepare() {
        let source = include_str!(
            "../../../../scripts/e2e/robot/battery/event/settings-refused-at-import.robot"
        );
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 76);
        let titles = source
            .split_once("*** Test Cases ***")
            .unwrap()
            .1
            .lines()
            .filter(|s| {
                !s.is_empty() && !s.starts_with(char::is_whitespace) && !s.starts_with('#')
            });
        assert!(titles.eq(cases.iter().map(|c| c.title.as_str())));
        let mut ids = std::collections::HashSet::new();
        for case in cases {
            assert!(ids.insert(case.id.clone()));
            assert_eq!(case.kind == Kind::Task, case.step.is_some());
            assert_eq!(case.kind == Kind::Control, case.reason.is_none());
            let doc = case.fixture("test").unwrap();
            if case.kind == Kind::Omit {
                assert!(doc["election_event"].get("encryption_protocol").is_none());
            }
        }
    }
    #[test]
    fn unrelated_errors_do_not_count() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        let task = cases.iter().find(|c| c.kind == Kind::Task).unwrap();
        let failed = json!({"execution_status":"FAILED","logs":[{"log_text":"Error processing election event file: Error inserting election event"}]});
        let cli = "Import election event task failed";
        assert!(task.matches(cli, &[]).is_err());
        assert!(task
            .matches("unexpected error", std::slice::from_ref(&failed))
            .is_err());
        assert!(task.matches(cli, &[failed]).is_err());
        let message = format!(
            "Error processing election event file: {}: {}",
            task.step.as_deref().unwrap(),
            task.reason.as_deref().unwrap()
        );
        let row = json!({"execution_status":"FAILED","logs":[{"log_text":message}]});
        task.matches(cli, &[row]).unwrap();
    }
}
