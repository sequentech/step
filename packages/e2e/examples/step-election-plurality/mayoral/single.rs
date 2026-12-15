// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{fixture, portal, revote};
use std::{
    thread,
    time::{Duration, Instant},
};

const CASES: &str = include_str!("single.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Story {
    id: String,
    title: String,
    suite: String,
}

struct Scenario {
    settings: Value,
    marks: &'static [&'static [&'static str]],
    voters: usize,
}
fn scenario(key: &str) -> Result<Scenario> {
    let (settings, marks): (Value, &'static [&'static [&'static str]]) = match key {
        "random" | "external" => (
            json!({"contest":{"counting_algorithm":"instant-runoff","max_votes":3,
       "tally_configuration":{"tie_breaking_policy":if key=="random"{"random"}else{"external-procedure"}}}}),
            &[&["Alice"], &["Bob"], &["Carol"]],
        ),
        "one-seat" | "two-seats" => (
            json!({"contest":{"max_votes":2,"winning_candidates_num":if key=="one-seat"{1}else{2}}}),
            &[&["Alice", "Bob"], &["Alice", "Bob"], &["Alice"], &["Carol"]],
        ),
        "blank" | "invalid" => (
            json!({"contest":{"min_votes":if key=="blank"{0}else{1},"presentation.blank_vote_policy":"allowed"}}),
            &[&["Alice"], &[]],
        ),
        "overvote" => (
            json!({"contest":{"min_votes":0,"presentation.over_vote_policy":"allowed"}}),
            &[&["Alice"], &["Alice", "Bob"]],
        ),
        "disabled" | "waiting" | "closed" => (
            json!({"election":{"status.allow_tally":if key=="disabled"{"disallowed"}else{"requires-voting-period-end"}}}),
            &[&["Alice"]],
        ),
        "acclaimed" => (json!({"contest":{"is_acclaimed":true}}), &[]),
        "ordinary" => (json!({"contest":{"is_acclaimed":false}}), &[&["Alice"]]),
        _ => bail!("Unknown tally case"),
    };
    Ok(Scenario {
        settings,
        marks,
        voters: marks.len().max(1),
    })
}

fn cast(d: &Driver, index: usize, marks: &[&str]) -> Result<()> {
    let token = d.login(&fixture::voter(&d.tag, index))?;
    let status = d.status(&token)?;
    let file = one(&status["get_ballot_files_urls"]["files"])?;
    ensure!(file["election_id"] == d.election, "Wrong election");
    let style = d.style(file)?;
    let choices = if marks.is_empty() {
        let contest = one(&style["contests"])?;
        ensure!(contest["id"] == d.contest, "Wrong contest");
        let options = array(&contest["candidates"])?
            .iter()
            .map(|row| json!({"id":row["id"],"selected":-1,"write_in_text":null}))
            .collect::<Vec<_>>();
        json!([{"contest_id":d.contest,"is_explicit_invalid":false,"is_decline_to_vote":false,"is_blank_ballot":false,"invalid_errors":[],"invalid_alerts":[],"choices":options}])
    } else {
        fixture::choices(&style, &d.contest, marks)?
    };
    let ballot = d.encrypt(&style, &choices)?;
    let mutation = portal::query(include_str!(
        "../../../../../packages/voting-portal/src/queries/InsertCastVote.ts"
    ))?;
    let data=d.query(Some(&token),mutation,json!({"electionId":d.election,"ballotId":text(&ballot["ballotId"])?,"content":text(&ballot["content"])?}))?;
    portal::check_receipt(&d.event, &d.election, &ballot, &data["insert_cast_vote"])
}

fn tie(d: &Driver, args: &[&str]) -> Result<()> {
    let session = crate::last_id(&d.step(args)?)?;
    let start = Instant::now();
    loop {
        let data=d.query(None,"query($session:uuid!){
    sessions:sequent_backend_tally_session(where:{id:{_eq:$session}}){execution_status}
    resolutions:sequent_backend_tally_session_resolution(where:{tally_session_id:{_eq:$session}}){resolution_type status resolution_data}
  }",json!({"session":session}))?;
        let status = text(&one(&data["sessions"])?["execution_status"])?;
        ensure!(
            !matches!(status, "SUCCESS" | "CANCELLED" | "FAILED"),
            "Tally ended without requesting a tie break"
        );
        if status == "AWAITING_INPUT" && !array(&data["resolutions"])?.is_empty() {
            let row = one(&data["resolutions"])?;
            ensure!(
                row["resolution_type"] == "irv_tie_break" && row["status"] == "pending",
                "Expected a pending IRV tie"
            );
            let mut ids = array(&row["resolution_data"]["tied_candidate_ids"])?
                .iter()
                .map(text)
                .collect::<Result<Vec<_>>>()?;
            ids.sort();
            ensure!(
                ids.into_iter().eq(d.names.keys().map(String::as_str)),
                "Wrong tied candidates"
            );
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(900),
            "Tally did not pause"
        );
        thread::sleep(Duration::from_secs(3));
    }
}

fn verify(d: &Driver, key: &str, results: &Value) -> Result<()> {
    let candidates = crate::named_rows(results, &d.names)?;
    let mut elected = Vec::new();
    for (name, row) in &candidates {
        if !row["winning_position"].is_null() {
            elected.push((
                row["winning_position"]
                    .as_u64()
                    .context("Invalid winning position")?,
                name.name(),
            ));
        }
    }
    elected.sort();
    let mut winners = elected.iter().map(|(_, name)| *name).collect::<Vec<_>>();
    let contest = one(&results["contests"])?;
    let expected = match key {
        "one-seat" | "two-seats" => {
            let n = if key == "two-seats" { 2 } else { 1 };
            ensure!(winners == fixture::CANDIDATES[..n], "Wrong winners");
            [3, 2, 1]
        }
        "blank" | "invalid" | "overvote" | "closed" => [1, 0, 0],
        "ordinary" | "acclaimed" => {
            winners.sort();
            let (expected, turnout, counts) = if key == "ordinary" {
                (&fixture::CANDIDATES[..1], 1, [1, 0, 0])
            } else {
                (&fixture::CANDIDATES[..], 0, [0, 0, 0])
            };
            ensure!(
                winners == expected
                    && contest["eligible"] == turnout
                    && contest["total_votes"] == turnout,
                "Wrong acclamation outcome"
            );
            counts
        }
        "random" => {
            ensure!(winners.len() == 1, "Expected one winner by lot");
            return Ok(());
        }
        _ => bail!("Unknown outcome"),
    };
    for (name, row) in candidates {
        let i = fixture::CANDIDATES
            .iter()
            .position(|candidate| *candidate == name.name())
            .context("Unknown candidate")?;
        ensure!(row["cast_votes"] == expected[i], "Wrong candidate count");
    }
    let [valid, blank, invalid] = match key {
        "one-seat" | "two-seats" => [4, 0, 0],
        "blank" => [2, 1, 0],
        "invalid" | "overvote" => [1, 0, 1],
        _ => return Ok(()),
    };
    ensure!(
        contest["eligible"] == d.size
            && contest["total_votes"] == valid + invalid
            && contest["total_valid_votes"] == valid
            && contest["total_blank_votes"] == blank
            && contest["total_invalid_votes"] == invalid,
        "Unexpected turnout"
    );
    Ok(())
}

impl Scenario {
    fn execute(&self, d: &mut Driver, key: &str, stage: &mut usize) -> Result<()> {
        d.import(&contracts::document(&d.tag, &self.settings)?)?;
        *stage = 1;
        d.ceremony()?;
        d.step(&["publish", "--election-event-id", &d.event])?;
        d.voting("OPEN")?;
        if matches!(key, "ordinary" | "acclaimed") {
            let style = revote::published_style(d)?;
            ensure!(
                one(&style["contests"])?["is_acclaimed"] == (key == "acclaimed"),
                "Wrong published acclamation"
            );
        }
        *stage = 2;
        for (i, marks) in self.marks.iter().enumerate() {
            cast(d, i + 1, marks)?;
        }
        *stage = 3;
        let args = [
            "start-tally",
            "--election-event-id",
            &d.event,
            "--tally-type",
            "ELECTORAL_RESULTS",
        ];
        if matches!(key, "disabled" | "waiting" | "external") {
            if key != "waiting" {
                d.voting("CLOSED")?;
            }
            *stage = 4;
            if key == "external" {
                return tie(d, &args);
            }
            let reason = if key == "disabled" {
                "tallying is disabled by its configuration"
            } else {
                "end its voting period and stop all active voting channels before tallying"
            };
            return d.rejection(&args, reason, false);
        }
        let (_, results) = d.tally()?;
        *stage = 4;
        verify(d, key, &results)
    }
}

pub(super) fn run(root: &Path) -> Result<()> {
    let mut failed = 0;
    for row in serde_json::from_str::<Vec<Story>>(CASES)? {
        let key = row
            .id
            .strip_prefix("contest-count-")
            .context("Missing contest key")?;
        let case = scenario(key)?;
        let suite = format!("scripts/e2e/robot/battery/election/{}.robot", row.suite);
        let steps = [
            format!("Import {} eligible voter(s)", case.voters),
            "Complete ceremony, publish and open".into(),
            format!("Match {} ballot receipt(s)", case.marks.len()),
            "Exercise the configured tally policy".into(),
            row.title.clone(),
            "Archive this event".into(),
        ];
        let report = |stage, state| {
            contracts::write_record(
                root,
                &row.id,
                &row.title,
                &suite,
                steps.iter().cloned(),
                stage,
                state,
            )
        };
        let mut stage = 0;
        report(stage, "running")?;
        let mut d = Driver::new(case.voters)?;
        let result = case.execute(&mut d, key, &mut stage);
        let cleanup = if d.event.is_empty() {
            Ok(())
        } else {
            archive(&d)
        };
        if result.is_ok() || cleanup.is_err() {
            stage = 5;
        }
        let state = if result.is_ok() && cleanup.is_ok() {
            "passed"
        } else {
            failed += 1;
            eprintln!("{}: {} failed", row.id, steps[stage]);
            "failed"
        };
        report(stage, state)?;
        cleanup?;
        d.scratch.close()?;
    }
    ensure!(failed == 0, "{failed} single-contest counts failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_ordinary_election_contracts() {
        let rows: Vec<Story> = serde_json::from_str(CASES).unwrap();
        assert_eq!(rows.len(), 12);
        for row in rows {
            let path = format!(
                "{}/../../scripts/e2e/robot/battery/election/{}.robot",
                env!("CARGO_MANIFEST_DIR"),
                row.suite
            );
            let source = std::fs::read_to_string(path).unwrap();
            assert!(source.lines().any(|l| l == row.title));
            let config = scenario(row.id.strip_prefix("contest-count-").unwrap()).unwrap();
            let doc = contracts::document("test", &config.settings).unwrap();
            assert_eq!(doc["contests"].as_array().unwrap().len(), 1);
        }
    }
}
