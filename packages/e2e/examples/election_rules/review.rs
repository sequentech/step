// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Core decisions behind the portal's review screen, not a browser test.
use super::{council, list, manifest, text, Operation};
use anyhow::{ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, path::Path};

const RULES: &str = "scripts/e2e/robot/battery/portal/review-rules.robot";
const REFUSALS: &str = "scripts/e2e/robot/battery/portal/review-refusals.robot";
const STEPS: [&str; 2] = [
    "Publish Council and verify all five settings",
    "Select Alice only and check Next and the under-vote flag",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    pub(super) id: String,
    title: String,
    max: u8,
    unfilled: String,
    confirm: bool,
    audit: String,
    order: String,
    flagged: Option<bool>,
    refused: Option<String>,
}

pub(super) fn cases() -> Result<Vec<Review>> {
    let rows: Vec<Review> = serde_json::from_str(include_str!("review.json"))?;
    for row in &rows {
        ensure!(
            row.id.starts_with("core-review-")
                && row
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Invalid review ID"
        );
        ensure!(
            row.flagged.is_some() != row.refused.is_some(),
            "Expected a review decision or publication refusal"
        );
    }
    Ok(rows)
}

impl Review {
    fn request(&self, template: &Value, key: &str) -> Result<Value> {
        let mut doc = council::document(template, &["Alice", "Bob", "Carol"])?;
        doc["elections"][0]["keys_ceremony_id"] = json!(super::CEREMONY_ID);
        let contest = &mut doc["contests"][0];
        contest["min_votes"] = json!(0);
        contest["max_votes"] = json!(self.max);
        contest["winning_candidates_num"] = json!(1);
        contest["presentation"]["under_vote_policy"] = json!(self.unfilled);
        contest["presentation"]["candidates_order"] = json!(self.order);
        let presentation = &mut doc["elections"][0]["presentation"];
        presentation["cast_vote_confirm"] = json!(self.confirm);
        presentation["audit_button_cfg"] = json!(self.audit);
        for (i, position) in [1, 2, 0].into_iter().enumerate() {
            doc["candidates"][i]["presentation"]["sort_order"] = json!(position);
        }
        Ok(
            json!({"style_id":uuid::Uuid::new_v4().to_string(),"area":doc["areas"][0],"election_event":doc["election_event"],
            "election":doc["elections"][0],"contests":doc["contests"],"candidates":doc["candidates"],"public_key":key}),
        )
    }

    fn screen_request(&self, style: &Value, request: &Value) -> Result<Value> {
        let contests = list(&style["contests"])?;
        ensure!(contests.len() == 1, "Expected one council contest");
        let contest = &contests[0];
        ensure!(
            contest["id"] == request["contests"][0]["id"]
                && contest["min_votes"] == 0
                && contest["max_votes"] == self.max,
            "Wrong contest or bounds"
        );
        ensure!(
            contest["presentation"]["under_vote_policy"] == self.unfilled,
            "Wrong unfilled-positions policy"
        );
        ensure!(
            contest["presentation"]["candidates_order"] == self.order,
            "Wrong candidate order"
        );
        let presentation = &style["election_presentation"];
        ensure!(
            presentation["cast_vote_confirm"] == self.confirm,
            "Wrong cast confirmation"
        );
        ensure!(
            presentation["audit_button_cfg"] == self.audit,
            "Wrong audit button"
        );
        // Select by fixture ID, not by assuming the published order.
        let alice = &request["candidates"][0]["id"];
        let mut choices = vec![];
        let mut selected_count = 0;
        for c in list(&contest["candidates"])? {
            let id = text(&c["id"])?;
            let selected = alice == id;
            selected_count += usize::from(selected);
            choices.push(json!({"id":id,"selected":if selected {0}else{-1},"write_in_text":null}));
        }
        ensure!(
            choices.len() == 3 && selected_count == 1,
            "Alice should occur exactly once"
        );
        Ok(
            json!({"ballot_style":style,"selections":[{"contest_id":contest["id"],"is_explicit_invalid":false,"is_decline_to_vote":false,"is_blank_ballot":false,"invalid_errors":[],"invalid_alerts":[],"choices":choices}]}),
        )
    }

    fn verify(&self, screen: &Value) -> Result<()> {
        ensure!(
            screen.get("refusal") == Some(&Value::Null),
            "Review selection refused"
        );
        ensure!(
            screen["next_refused"] == false && screen["warning_dialog"] == false,
            "Expected to continue without a warning at Next"
        );
        let contests = list(&screen["contests"])?;
        ensure!(
            contests.len() == 1 && list(&contests[0]["invalid_errors"])?.is_empty(),
            "Unexpected contest errors"
        );
        let flagged = list(&contests[0]["invalid_alerts"])?
            .iter()
            .any(|v| v == "errors.implicit.underVote");
        ensure!(
            self.flagged == Some(flagged),
            "Incorrect under-vote flag: got {flagged}"
        );
        Ok(())
    }

    pub(super) fn run(&self, helper: &Path, out: &Path, template: &Value) -> Result<()> {
        fs::create_dir(out)?;
        let (suite, titles): (&str, &[&str]) = if self.refused.is_some() {
            (REFUSALS, &["Check the exact publication refusal"])
        } else {
            (RULES, &STEPS)
        };
        let report =
            |step, status| manifest(&self.id, &self.title, suite, titles, out, step, status);
        let mut step = 0;
        let result = (|| {
            report(step, "running")?;
            let keys = Operation::Keygen.run(helper, &json!({}))?;
            let request = self.request(template, text(&keys["public_key"])?)?;
            let published = Operation::Publish.run(helper, &request)?;
            if let Some(reason) = &self.refused {
                ensure!(
                    published["ballot_style"].is_null()
                        && text(&published["refusal"])?.contains(reason),
                    "Missing or incorrect publication refusal"
                );
            } else {
                ensure!(published["refusal"].is_null(), "Council publication failed");
                let input = self.screen_request(&published["ballot_style"], &request)?;
                step = 1;
                report(step, "running")?;
                self.verify(&Operation::Screen.run(helper, &input)?)?;
            }
            Ok(())
        })();
        report(step, if result.is_ok() { "passed" } else { "failed" })?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_32_combinations_and_two_refusals() {
        let rows = cases().unwrap();
        let mut combinations = std::collections::BTreeSet::new();
        for suite in [RULES, REFUSALS] {
            let reference =
                fs::read_to_string(format!("{}/../../{suite}", env!("CARGO_MANIFEST_DIR")))
                    .unwrap();
            let titles = reference
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .split("*** Keywords ***")
                .next()
                .unwrap()
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with(char::is_whitespace));
            assert!(titles.eq(rows
                .iter()
                .filter(|r| r.refused.is_some() == (suite == REFUSALS))
                .map(|r| r.title.as_str())));
        }
        for row in rows.iter().filter(|r| r.flagged.is_some()) {
            assert!(combinations.insert((
                row.max,
                &row.unfilled,
                row.confirm,
                &row.audit,
                &row.order
            )));
            assert_eq!(
                row.flagged,
                Some(row.max == 2 && row.unfilled == "warn-and-confirm-in-review")
            );
        }
        assert_eq!(combinations.len(), 32);
        assert_eq!(rows.len(), 34);
        let plan = include_str!("../../../../scripts/e2e/native-cases.tsv");
        assert!(plan
            .lines()
            .filter(|l| l.starts_with("core-review-"))
            .eq(rows.iter().map(|r| format!("{}\tballot-screen", r.id))));
    }
    #[test]
    fn a_dialog_or_an_absent_expected_alert_fails() {
        let rows = cases().unwrap();
        let last = &rows[31];
        let mut screen = json!({"refusal":null,"next_refused":false,"warning_dialog":false,"contests":[{"invalid_errors":[],"invalid_alerts":[]} ]});
        assert!(last.verify(&screen).is_err());
        screen["contests"][0]["invalid_alerts"] = json!(["errors.implicit.underVote"]);
        last.verify(&screen).unwrap();
        screen["warning_dialog"] = json!(true);
        assert!(last.verify(&screen).is_err());
    }
}
