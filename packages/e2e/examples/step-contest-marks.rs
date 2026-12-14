// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Native runner for the minimum/maximum cases in contest_marks_rules.robot.
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const SOURCE: &str = "scripts/e2e/robot/battery/election/contest_marks_rules.robot";
const FIXTURE: &str = include_str!("../../voting-load/fixtures/election.json");

struct Case {
    id: &'static str,
    title: &'static str,
    min: i64,
    max: i64,
    marks: &'static [&'static str],
    state: &'static str,
    error: Option<&'static str>,
    blocked: Option<bool>,
}

const CASES: [Case; 10] = [
    Case {id:"min-below",title:"The release ballot rules count an empty contest below a minimum of one as invalid without stopping the voter",min:1,max:2,marks:&[],state:"invalid",error:Some("errors.implicit.selectedMin"),blocked:Some(false)},
    Case {id:"min-at",title:"One mark meets a minimum of one",min:1,max:2,marks:&["Alice"],state:"valid",error:None,blocked:None},
    Case {id:"min-above",title:"Two marks are above a minimum of one and valid",min:1,max:2,marks:&["Alice","Bob"],state:"valid",error:None,blocked:None},
    Case {id:"min-zero",title:"With a minimum of zero an empty contest is a blank vote",min:0,max:2,marks:&[],state:"blank",error:None,blocked:None},
    Case {id:"min-negative",title:"The release ballot rules stop the voter with an encoding error for a negative minimum",min:-1,max:2,marks:&["Alice"],state:"invalid",error:Some("errors.encoding.invalidMinVotes"),blocked:Some(true)},
    Case {id:"max-below",title:"One mark is below a maximum of two and valid",min:0,max:2,marks:&["Carol"],state:"valid",error:None,blocked:None},
    Case {id:"max-at",title:"Two marks reach a maximum of two and are valid",min:0,max:2,marks:&["Bob","Carol"],state:"valid",error:None,blocked:None},
    Case {id:"max-above",title:"Three marks exceed a maximum of two and make the contest invalid",min:0,max:2,marks:&["Alice","Bob","Carol"],state:"invalid",error:Some("errors.implicit.selectedMax"),blocked:None},
    Case {id:"max-zero",title:"With a maximum of zero any mark is an over-vote",min:0,max:0,marks:&["Alice"],state:"invalid",error:Some("errors.implicit.selectedMax"),blocked:None},
    Case {id:"max-negative",title:"The release ballot rules stop the voter with an encoding error for a negative maximum",min:0,max:-1,marks:&["Alice"],state:"invalid",error:Some("errors.encoding.invalidMaxVotes"),blocked:Some(true)},
];

fn one(value: &Value) -> Result<&Value> {
    match value.as_array().map(Vec::as_slice) {
        Some([item]) => Ok(item),
        _ => bail!("Expected exactly one contest or style"),
    }
}

fn write(dir: &Path, name: &str, value: &Value) -> Result<()> {
    serde_json::to_writer(File::create(dir.join(name))?, value)?;
    Ok(())
}

fn invoke(helper: &Path, dir: &Path, op: &str, files: &[&str]) -> Result<Value> {
    let result = dir.join("response.json");
    let status = Command::new(helper)
        .args(["--out"])
        .arg(&result)
        .arg(op)
        .args(files.iter().map(|name| dir.join(name)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(status.success(), "Release helper failed");
    let mut envelope: Value = serde_json::from_reader(File::open(result)?)?;
    ensure!(
        envelope["ok"] == true && envelope["result"].is_object(),
        "Missing release helper result"
    );
    Ok(envelope["result"].take())
}

fn document(case: &Case) -> Result<Value> {
    let mut doc: Value = serde_json::from_str(FIXTURE)?;
    let contest = &mut doc["contests"][0];
    let contest_id = contest["id"].clone();
    contest["min_votes"] = json!(case.min);
    contest["max_votes"] = json!(case.max);
    for policy in [
        "invalid_vote_policy",
        "blank_vote_policy",
        "under_vote_policy",
        "over_vote_policy",
    ] {
        contest["presentation"][policy] = json!("allowed");
    }
    let template = doc["candidates"][0].clone();
    doc["candidates"] = json!(["Alice", "Bob", "Carol"]
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut candidate = template.clone();
            candidate["id"] = json!(format!("00000000-0000-4000-8000-{:012}", i + 1));
            candidate["contest_id"] = contest_id.clone();
            for language in candidate["presentation"]["i18n"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                language["name"] = json!(name);
                if !language["alias"].is_null() {
                    language["alias"] = json!(name);
                }
            }
            candidate
        })
        .collect::<Vec<_>>());
    Ok(doc)
}

fn verify(case: &Case, result: &Value, marks: &BTreeMap<String, i64>) -> Result<()> {
    let contest = one(&result["contests"])?;
    ensure!(contest["encoded"] == true, "Contest did not encode");
    let (Some(invalid), Some(blank)) = (contest["invalid"].as_bool(), contest["blank"].as_bool())
    else {
        bail!("Missing contest validity");
    };
    let state = if invalid {
        "invalid"
    } else if blank {
        "blank"
    } else {
        "valid"
    };
    ensure!(state == case.state, "Wrong contest validity");
    ensure!(
        contest["errors"] == json!(case.error.iter().collect::<Vec<_>>()),
        "Wrong contest errors"
    );
    if let Some(blocked) = case.blocked {
        ensure!(
            result["blocks_next"] == blocked,
            "Wrong Next button outcome"
        );
    }
    let rows = contest["choices"]
        .as_array()
        .context("Missing decoded choices")?;
    let mut decoded = BTreeMap::new();
    for row in rows {
        let id = row["id"].as_str().context("Missing decoded choice ID")?;
        let selected = row["selected"].as_i64().context("Missing decoded mark")?;
        ensure!(
            decoded.insert(id.to_owned(), selected).is_none(),
            "Duplicate decoded choice"
        );
    }
    ensure!(
        &decoded == marks,
        "Contest marks changed during encoding and decoding"
    );
    Ok(())
}

fn run_case(case: &Case, helper: &Path, step: &mut usize) -> Result<()> {
    let work = tempfile::tempdir()?;
    let dir = work.path();
    write(dir, "doc.json", &document(case)?)?;
    let result = invoke(helper, dir, "publish", &["doc.json"])?;
    let style = one(&result["styles"]).context("Missing published ballot style")?;
    let contest = one(&style["contests"])?;
    ensure!(
        contest["min_votes"] == case.min && contest["max_votes"] == case.max,
        "Wrong published bounds"
    );
    let candidates = contest["candidates"]
        .as_array()
        .context("No published candidates")?;
    ensure!(candidates.len() == 3, "Wrong published candidates");
    let mut names = vec![];
    let mut marks = BTreeMap::new();
    let mut choices = vec![];
    for c in candidates {
        let name = c["name"].as_str().context("Missing candidate name")?;
        let id = c["id"].as_str().context("Missing candidate ID")?;
        ensure!(
            c["presentation"]["is_explicit_invalid"] != true,
            "Unexpected invalid marker"
        );
        names.push(name);
        let selected = if case.marks.contains(&name) { 0 } else { -1 };
        marks.insert(id.to_owned(), selected);
        choices.push(json!({"id":id,"selected":selected,"write_in_text":null}));
    }
    names.sort_unstable();
    ensure!(
        names == ["Alice", "Bob", "Carol"],
        "Wrong published candidate names"
    );
    *step = 1;
    write(dir, "style.json", style)?;
    write(
        dir,
        "selection.json",
        &json!([{
            "contest_id":contest["id"],"is_explicit_invalid":false,"is_decline_to_vote":false,
            "is_blank_ballot":false,"invalid_errors":[],"invalid_alerts":[],"choices":choices
        }]),
    )?;
    verify(
        case,
        &invoke(helper, dir, "interpret", &["style.json", "selection.json"])?,
        &marks,
    )
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [helper, out] = args.as_slice() else {
        bail!("Usage: step-contest-marks RELEASE_HELPER NEW_REPORT_DIR");
    };
    let out = Path::new(out);
    let helper = Path::new(helper).canonicalize()?;
    fs::create_dir(out)?;
    let mut failed = 0;
    for case in &CASES {
        let id = format!("contest-marks-{}", case.id);
        let dir = out.join(&id);
        fs::create_dir(&dir)?;
        let mut step = 0;
        let result = run_case(case, &helper, &mut step);
        let verdict = if result.is_ok() { "passed" } else { "failed" };
        let titles = [
            "Publish the ballot with the requested mark limits",
            "Check exact rules and decoded marks",
        ];
        let steps: Vec<_> = titles
            .into_iter()
            .enumerate()
            .map(|(i, title)| {
                let s = if i < step {
                    "passed"
                } else if i == step {
                    verdict
                } else {
                    "pending"
                };
                json!({"title":title,"status":s})
            })
            .collect();
        let report = json!({"schemaVersion":1,"caseId":id,"title":case.title,"status":verdict,"steps":steps,
            "source":{"suite":SOURCE,"case":case.title},"artifacts":[],"buildSha":env::var("STEP_E2E_BUILD_SHA").ok()});
        let mut file = NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(&mut file, &report)?;
        file.persist(dir.join("run.json"))?;
        match result {
            Ok(()) => println!("{id}: passed"),
            Err(error) => {
                failed += 1;
                eprintln!("{id}: {error:#}");
            }
        }
    }
    ensure!(failed == 0, "{failed} contest mark cases failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases_match_the_first_ten_robot_stories() {
        let suite =
            include_str!("../../../scripts/e2e/robot/battery/election/contest_marks_rules.robot");
        let original = suite
            .split_once("*** Test Cases ***")
            .unwrap()
            .1
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with(char::is_whitespace))
            .take(10);
        assert_eq!(
            original.collect::<Vec<_>>(),
            CASES.iter().map(|c| c.title).collect::<Vec<_>>()
        );
    }
}
