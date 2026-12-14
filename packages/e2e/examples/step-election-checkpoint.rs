// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Rust parity checkpoint for the persisted five-ballot tally. This is not an
//! election provisioner: input is the result read by the real-stack scenario.

// The producer uses additional constructors; this writer only renders the wire types.
#[allow(dead_code)]
mod plurality_evidence;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct ContestTotals {
    eligible: u64,
    total_votes: u64,
    total_valid_votes: u64,
    total_blank_votes: u64,
    total_invalid_votes: u64,
}

#[derive(Deserialize)]
struct Candidate {
    candidate_id: String,
    cast_votes: u64,
    winning_position: Option<u64>,
}

#[derive(Deserialize)]
struct ResultRows {
    contests: Vec<ContestTotals>,
    candidates: Vec<Candidate>,
}

#[derive(Deserialize)]
struct Input {
    candidate_names: BTreeMap<String, String>,
    results: ResultRows,
}

#[derive(Serialize)]
struct Summary {
    turnout: ContestTotals,
    candidate_totals: BTreeMap<String, u64>,
    elected_candidates: Vec<String>,
}

fn verify(input: Input, electorate: u64) -> Result<Summary, &'static str> {
    if electorate < 5 {
        return Err("The fixture needs at least five eligible voters");
    }
    let [turnout]: [ContestTotals; 1] = input
        .results
        .contests
        .try_into()
        .map_err(|_| "Expected exactly one persisted contest")?;
    if turnout
        != (ContestTotals {
            eligible: electorate,
            total_votes: 5,
            total_valid_votes: 5,
            total_blank_votes: 0,
            total_invalid_votes: 0,
        })
    {
        return Err("Persisted ballot or eligible voter totals did not match");
    }
    let expected = BTreeMap::from([
        ("Alice".to_owned(), 4),
        ("Bob".into(), 3),
        ("Carol".into(), 1),
    ]);
    if input.candidate_names.len() != expected.len()
        || input.results.candidates.len() != expected.len()
    {
        return Err("Expected exactly three distinct candidates and result rows");
    }
    let mut totals = BTreeMap::new();
    let mut winners = BTreeMap::new();
    for candidate in input.results.candidates {
        let name = input
            .candidate_names
            .get(&candidate.candidate_id)
            .ok_or("An unexpected candidate appeared in the results")?;
        if totals.insert(name.clone(), candidate.cast_votes).is_some() {
            return Err("Duplicate candidate result");
        }
        if let Some(position) = candidate.winning_position {
            if winners.insert(position, name.clone()).is_some() {
                return Err("Duplicate winning position");
            }
        }
    }
    if totals != expected {
        return Err("Candidate totals did not match Alice 4, Bob 3, Carol 1");
    }
    if winners != BTreeMap::from([(1, "Alice".into()), (2, "Bob".into())]) {
        return Err("Winner order did not match Alice and Bob");
    }
    Ok(Summary {
        turnout,
        candidate_totals: totals,
        elected_candidates: winners.into_values().collect(),
    })
}

const STEPS: [&str; 8] = [
    "Import the two-seat election and synthetic electorate",
    "Complete the automatic two-trustee ceremony",
    "Publish the ballot and open online voting",
    "Cast five distinct ballots and verify voter receipts",
    "Close voting and calculate electoral results",
    "Check persisted turnout and ballot classifications",
    "Check the candidate totals",
    "Check winner order and Rust tally parity",
];

fn manifest(args: &[std::ffi::OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let [out, state, step, sha, mode @ ..] = args else {
        return Err(
            "usage: step-election-checkpoint manifest OUT STATE STEP_INDEX BUILD_SHA [--native]"
                .into(),
        );
    };
    let mut eligible = None;
    let native = match mode {
        [] => false,
        [arg] if arg == "--native" => true,
        [arg, census] if arg == "--native" => {
            let count = census
                .to_str()
                .ok_or("Invalid electorate")?
                .parse::<usize>()?;
            if !(5..=1000).contains(&count) {
                return Err("Invalid electorate".into());
            }
            eligible = Some(count);
            true
        }
        _ => return Err("Invalid manifest mode".into()),
    };
    let mut titles = STEPS.to_vec();
    if native {
        titles.push("Save the product's aggregate tally report");
        titles.push("Reimport the portable setup and verify its district, rules and candidates");
    }
    let state = state.to_str().ok_or("Invalid state")?;
    let step: usize = step.to_str().ok_or("Invalid step")?.parse()?;
    let replay =
        native && state == "skipped" && plurality_evidence::REPLAY.iter().any(|(i, _)| *i == step);
    if step >= titles.len()
        || (!replay && !matches!(state, "running" | "failed" | "passed"))
        || (state == "passed" && step + 1 != titles.len())
    {
        return Err("Invalid manifest transition".into());
    }
    let sha = sha
        .to_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let out = Path::new(out);
    let mut steps: Vec<_> = titles
        .iter()
        .enumerate()
        .map(|(i, title)| {
            let status = if i < step {
                "passed"
            } else if i == step {
                state
            } else {
                "pending"
            };
            serde_json::json!({"title":title, "status":status})
        })
        .collect();
    if native {
        for (completed, name) in plurality_evidence::REPLAY {
            if completed <= step {
                steps[completed - 1]["replay"] = serde_json::json!(name);
            }
        }
    }
    if native && state == "failed" {
        // Only this intended internal pipe may augment reports. It accepts a
        // bounded allowlisted type, never the runtime's arbitrary error text.
        let mut wire = Vec::new();
        io::stdin().lock().take(1025).read_to_end(&mut wire)?;
        let failure = match wire.len() {
            0 => plurality_evidence::Failure::new(
                plurality_evidence::Check::Stage,
                plurality_evidence::Observed::Unavailable,
            ),
            1..=1024 => serde_json::from_slice::<plurality_evidence::Failure>(&wire)
                .map_err(|_| "Invalid native report evidence")?,
            _ => return Err("Native report evidence exceeds its limit".into()),
        };
        steps[step]["detail"] = serde_json::json!(failure.detail());
        steps[step]["expected"] = serde_json::json!(failure.expected());
        steps[step]["actual"] = serde_json::json!(failure.actual_label());
    }
    let artifacts = if state == "passed" || (replay && step == STEPS.len()) {
        if !out.join("tally-summary.json").is_file() {
            return Err("A passing manifest requires the Rust tally summary".into());
        }
        let mut files = vec![
            serde_json::json!({"label":"Recorded tally summary","path":"tally-summary.json","kind":"json"}),
        ];
        if native && !replay {
            if !out.join("tally-report.html").is_file() {
                return Err("A passing native manifest requires the original tally report".into());
            }
            if !out.join("election-setup.json").is_file() {
                return Err("A passing native manifest requires a verified portable setup".into());
            }
            files.push(serde_json::json!({"label":"Election setup","path":"election-setup.json","kind":"json"}));
            files.push(serde_json::json!({"label":"Tally report","path":"tally-report.html","kind":"html"}));
        }
        files
    } else {
        vec![]
    };
    let mut manifest = serde_json::json!({
        "schemaVersion":1, "caseId":"plurality-five-ballot", "title":"Five ballots elect two council members",
        "status":state, "steps":steps, "artifacts":artifacts
    });
    if let Some(count) = eligible.filter(|_| step > 0) {
        manifest["verifiedElectorate"] = serde_json::json!(count);
    }
    if let Some(sha) = sha {
        manifest["buildSha"] = serde_json::json!(sha);
    }
    atomic_json(&out.join("run.json"), &manifest)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|first| first == "manifest") {
        return manifest(&args[1..]);
    }
    let [electorate, out] = args.as_slice() else {
        return Err(
            "usage: step-election-checkpoint ELIGIBLE_VOTERS SUMMARY_JSON < RESULTS_JSON".into(),
        );
    };
    let electorate = electorate.to_str().ok_or("Invalid electorate")?.parse()?;
    let input = serde_json::from_reader(io::stdin().lock()).map_err(|_| "Invalid tally input")?;
    let summary = verify(input, electorate)?;
    atomic_json(Path::new(out), &summary)
}

fn atomic_json(path: &Path, value: &impl Serialize) -> Result<(), Box<dyn std::error::Error>> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::options().write(true).create_new(true).open(&tmp)?;
    let write = (|| {
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        fs::rename(&tmp, path)?;
        Ok::<_, Box<dyn std::error::Error>>(())
    })();
    if write.is_err() {
        let _ = fs::remove_file(tmp);
    }
    write
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Input {
        serde_json::from_str(r#"{
          "candidate_names":{"a":"Alice","b":"Bob","c":"Carol"},
          "results":{
            "contests":[{"eligible":1000,"total_votes":5,"total_valid_votes":5,"total_blank_votes":0,"total_invalid_votes":0}],
            "candidates":[
              {"candidate_id":"b","cast_votes":3,"winning_position":2},
              {"candidate_id":"c","cast_votes":1,"winning_position":null},
              {"candidate_id":"a","cast_votes":4,"winning_position":1}
            ]
          }
        }"#).unwrap()
    }

    #[test]
    fn partial_replays_do_not_satisfy_coverage_or_leak_downloads() {
        let out = tempfile::tempdir().unwrap();
        let run = |index: &str, native: bool| {
            let mut args = vec![
                out.path().as_os_str().to_owned(),
                "skipped".into(),
                index.into(),
                "".into(),
            ];
            if native {
                args.push("--native".into());
                args.push("500".into());
            }
            manifest(&args)
        };
        assert!(run("0", true).is_err());
        assert!(run("3", false).is_err());
        assert!(run("9", true).is_err());
        assert!(run("8", true).is_err());
        run("3", true).unwrap();
        let read = || {
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(out.path().join("run.json")).unwrap(),
            )
            .unwrap()
        };
        let row = read();
        assert_eq!(row["status"], "skipped");
        assert_eq!(row["verifiedElectorate"], 500);
        assert_eq!(row["steps"][2]["replay"], "open");
        assert_eq!(row["steps"][2]["status"], "passed");
        assert_eq!(row["steps"][3]["status"], "skipped");
        assert_eq!(row["steps"][4]["status"], "pending");
        assert_eq!(row["artifacts"], serde_json::json!([]));
        atomic_json(
            &out.path().join("tally-summary.json"),
            &verify(fixture(), 1000).unwrap(),
        )
        .unwrap();
        run("8", true).unwrap();
        assert_eq!(read()["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(read()["artifacts"][0]["path"], "tally-summary.json");
    }

    #[test]
    fn preserves_tally_and_winner_order() {
        let result = verify(fixture(), 1000).unwrap();
        assert_eq!(result.elected_candidates, ["Alice", "Bob"]);
        assert_eq!(result.candidate_totals["Bob"], 3);
    }

    #[test]
    fn rejects_a_wrong_count_and_duplicate_winning_position() {
        let mut input = fixture();
        input.results.candidates[0].cast_votes = 2;
        assert!(verify(input, 1000).is_err());
        let mut input = fixture();
        input.results.candidates[0].winning_position = Some(1);
        assert!(verify(input, 1000).is_err());
    }

    #[test]
    fn rejects_wrong_census_and_duplicated_result_rows() {
        assert!(verify(fixture(), 999).is_err());
        let mut input = fixture();
        input.results.candidates[0].candidate_id = "a".into();
        assert!(verify(input, 1000).is_err());
    }
}
