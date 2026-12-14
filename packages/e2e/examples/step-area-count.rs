// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Synthetic nine-voter counts at the decoded-ballot boundary. Velvet alone
//! counts the ballots and marks the winners. No browser, database or real keys.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const NAMES: [&str; 3] = ["Alice", "Bob", "Carol"];
const CASES: &str = include_str!("election_rules/counts.json");
const FAMILY: &str = "scripts/e2e/robot/battery/tally/family_count.robot";
const AREAS: &str = "scripts/e2e/robot/battery/tally/area_settings_count.robot";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    title: String,
    algorithm: String,
    #[serde(default)]
    nested: bool,
    weight: Option<u32>,
    north_operation: Option<String>,
    south_operation: Option<String>,
    // Only an approved sheet reaches Velvet. A pending channel must be absent.
    #[serde(default)]
    sheets: BTreeMap<String, [u32; 3]>,
    pending: Option<String>,
    expect: Expected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    contest: Option<Vec<u32>>,
    winner: Option<String>,
    weight: Option<u32>,
    valid: Option<u32>,
    north: Option<Vec<u32>>,
    south: Option<Vec<u32>>,
    region: Option<Vec<u32>>,
    rollup: Option<Vec<u32>>,
    refused: Option<String>,
}

// IDs are distinct, deterministic and private to each fresh fixture.
fn id(index: u8) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
}
const NORTH: u8 = 4;
const SOUTH: u8 = 5;
const REGION: u8 = 6;
fn contest_dir() -> PathBuf {
    PathBuf::from(format!("election__{}/contest__{}", id(2), id(3)))
}
fn area_dir(area: u8) -> String {
    format!("area__{}", id(area))
}
fn candidate_id(index: usize) -> String {
    id(10 + index as u8)
}

fn write(path: &Path, doc: Value) -> Result<()> {
    fs::create_dir_all(path.parent().context("Missing parent directory")?)?;
    serde_json::to_writer(File::create(path)?, &doc)?;
    Ok(())
}

fn contest(ranked: bool, algorithm: &str) -> Value {
    let candidates:Vec<_>=NAMES.iter().enumerate().map(|(i,name)|json!({
        "id":candidate_id(i),"tenant_id":id(0),"election_event_id":id(1),"election_id":id(2),
        "contest_id":id(3),"name":name,"name_i18n":null,"description":null,
        "description_i18n":null,"alias":null,"alias_i18n":null,"candidate_type":null,
        "presentation":null,"annotations":null
    })).collect();
    json!({"id":id(3),"tenant_id":id(0),"election_event_id":id(1),"election_id":id(2),
        "name":"Mayor","name_i18n":null,"description":null,"description_i18n":null,
        "alias":null,"alias_i18n":null,"max_votes":if ranked{3}else{1},"min_votes":0,
        "winning_candidates_num":1,"voting_type":null,"counting_algorithm":algorithm,
        "is_encrypted":true,"is_acclaimed":false,"candidates":candidates,
        "presentation":null,"created_at":null,"annotations":null,"tie_breaking_policy":null})
}

fn decoded(area: u8, ranked: bool) -> Vec<Value> {
    // North: Alice x3, Bob. South: Alice, Bob x2, Carol > Bob x2.
    let preferences: &[&[usize]] = match area {
        NORTH => &[&[0], &[0], &[0], &[1]],
        SOUTH => &[&[0], &[1], &[1], &[2, 1], &[2, 1]],
        _ => &[],
    };
    preferences
        .iter()
        .map(|pref| {
            let marks = if ranked { *pref } else { &pref[..1] };
            let choices: Vec<_> = (0..3)
                .map(|i| {
                    json!({"id":candidate_id(i),
            "selected":marks.iter().position(|&n|n==i).map_or(-1,|p|p as i32),
            "write_in_text":null})
                })
                .collect();
            json!({"contest_id":id(3),"is_explicit_invalid":false,"is_decline_to_vote":false,
            "is_blank_ballot":false,"invalid_errors":[],"invalid_alerts":[],"choices":choices})
        })
        .collect()
}

fn sheet(sheet_id: &str, channel: &str, counts: &[u32; 3]) -> Value {
    let mut results = json!({});
    for (i, n) in counts.iter().enumerate() {
        results[candidate_id(i)] = json!({"candidate_id":candidate_id(i),"total_votes":n});
    }
    let total: u32 = counts.iter().sum();
    json!({"id":sheet_id,"tenant_id":id(0),"election_event_id":id(1),"election_id":id(2),
        "contest_id":id(3),"area_id":id(SOUTH),"created_at":null,"last_updated_at":null,
        "labels":null,"annotations":null,"reviewed_at":null,"reviewed_by_user_id":null,
        "content":{"area_id":id(SOUTH),"contest_id":id(3),"total_votes":total,"total_valid_votes":total,
            "invalid_votes":{"total_invalid":0,"implicit_invalid":0,"explicit_invalid":0},
            "total_blank_votes":0,"blank_ballots":null,"census":total,"candidate_results":results,
            "annotations":null},
        "channel":channel,"deleted_at":null,"created_by_user_id":"battery",
        "status":"APPROVED","version":1,"import_id":null})
}

impl Case {
    fn prepare(&self, root: &Path) -> Result<()> {
        let ranked = self.algorithm == "instant-runoff";
        ensure!(
            ranked || self.algorithm == "plurality-at-large",
            "Invalid counting algorithm"
        );
        let contest = contest(ranked, &self.algorithm);
        let configs = root.join("input/default/configs").join(contest_dir());
        write(&configs.join("contest-config.json"), contest.clone())?;
        let mut areas = vec![];
        let mut styles = vec![];
        for (area, name) in [(REGION, "Region"), (NORTH, "North"), (SOUTH, "South")] {
            if area == REGION && !self.nested {
                continue;
            }
            let parent = (self.nested && area != REGION).then(|| id(REGION));
            let ballots = decoded(area, ranked);
            let voters = ballots.len();
            areas.push(json!({"id":id(area),"tenant_id":id(0),"election_event_id":id(1),"parent_id":parent,"annotations":null}));
            let weight = if area == NORTH { self.weight } else { None };
            let operation = match area {
                NORTH => self.north_operation.as_ref(),
                SOUTH => self.south_operation.as_ref(),
                _ => None,
            };
            let annotations = (weight.is_some() || operation.is_some())
                .then(|| json!({"weight":weight,"tally_operation":operation}));
            styles.push(json!({"id":id(20+area),"tenant_id":id(0),"election_event_id":id(1),
                "election_id":id(2),"area_id":id(area),"contests":[contest],"area_annotations":annotations}));
            write(
                &configs.join(area_dir(area)).join("area-config.json"),
                json!({"id":id(area),
                "name":name,"tenant_id":id(0),"election_event_id":id(1),"election_id":id(2),"census":voters,
                "parent_id":parent,"auditable_votes":0,"votes_by_channel":(voters>0).then(||json!({"ONLINE":voters}))}),
            )?;
            write(
                &root
                    .join("output/velvet-decode-ballots")
                    .join(contest_dir())
                    .join(area_dir(area))
                    .join("decoded_ballots.json"),
                json!(ballots),
            )?;
        }
        write(
            &configs
                .parent()
                .context("Missing election")?
                .join("election-config.json"),
            json!({
            "id":id(2),"name":"City election","alias":"City election","description":"","annotations":{},
            "election_event_annotations":{},"tenant_id":id(0),"election_event_id":id(1),"census":9,
            "total_votes":9,"ballot_styles":styles,"areas":areas,"dates":null,"presentation":null}),
        )?;
        for (i, (channel, counts)) in self.sheets.iter().enumerate() {
            let sheet_id = id(30 + i as u8);
            let folder = root
                .join("input/default/tally_sheets")
                .join(contest_dir())
                .join(area_dir(SOUTH))
                .join(format!("tally_sheet__{sheet_id}"));
            write(
                &folder.join("tally-sheet.json"),
                sheet(&sheet_id, channel, counts),
            )?;
        }
        write(
            &root.join("velvet-config.json"),
            json!({"version":"0.0.0","stages":{"order":["main"],"main":{"pipeline":[
                {"id":"do-tally","pipe":"DoTally","config":null},{"id":"mark-winners","pipe":"MarkWinners","config":null}
            ]}}}),
        )
    }

    fn verify(&self, root: &Path) -> Result<()> {
        let dir = root.join("output/velvet-do-tally").join(contest_dir());
        let result = read(&dir.join("contest_result.json"))?;
        let expected = &self.expect;
        if let Some(totals) = &expected.contest {
            check_totals(&result, totals, "Contest")?;
        }
        if let Some(valid) = expected.valid {
            ensure!(
                result["total_valid_votes"] == valid && result["total_votes"] == valid,
                "Incorrect turnout"
            );
        }
        if let Some(winner) = &expected.winner {
            let winners = read(
                &root
                    .join("output/velvet-mark-winners")
                    .join(contest_dir())
                    .join("winners.json"),
            )?;
            let first: Vec<_> = winners
                .as_array()
                .context("Missing winners")?
                .iter()
                .filter(|r| r["winning_position"] == 1)
                .map(|r| &r["candidate"]["name"])
                .collect();
            ensure!(
                first.len() == 1 && first[0] == winner,
                "Wrong contest winner"
            );
        }
        for (area, name, totals) in [
            (NORTH, "North", &expected.north),
            (SOUTH, "South", &expected.south),
            (REGION, "Region", &expected.region),
        ] {
            let folder = dir.join(area_dir(area));
            if totals.is_some() || (area == NORTH && expected.weight.is_some()) {
                let data = read(&folder.join("contest_result.json"))?;
                if let Some(counts) = totals {
                    check_totals(&data, counts, name)?;
                }
                if let (NORTH, Some(weight)) = (area, expected.weight) {
                    ensure!(
                        data["extended_metrics"]["weight"] == weight,
                        "Wrong weight in North"
                    );
                }
            }
        }
        if let Some(rollup) = &expected.rollup {
            check_totals(
                &read(
                    &dir.join(area_dir(REGION))
                        .join("aggregate/contest_result.json"),
                )?,
                rollup,
                "Region aggregate",
            )?;
        } else if !self.nested {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                if entry.file_name().to_string_lossy().starts_with("area__") {
                    ensure!(
                        !entry.path().join("aggregate").try_exists()?,
                        "Unexpected aggregate"
                    );
                }
            }
        }
        let breakdowns = dir.join("breakdowns");
        if self.pending.is_some() && breakdowns.try_exists()? {
            ensure!(
                fs::read_dir(&breakdowns)?.next().is_none(),
                "Pending count unexpectedly included"
            );
        }
        if self.pending.is_some() || !self.sheets.is_empty() {
            let mut channels = json!({"ONLINE":9});
            for (channel, counts) in &self.sheets {
                let data = read(&breakdowns.join(channel).join("contest_result.json"))?;
                check_totals(&data, counts, channel)?;
                channels[channel] = json!(counts.iter().sum::<u32>());
            }
            ensure!(
                result["extended_metrics"]["votes_by_channel"] == channels,
                "Wrong participation by channel"
            );
        }
        Ok(())
    }

    fn run(&self, helper: &Path, step: &mut usize) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        self.prepare(root)?;
        *step = 1;
        let output = Command::new(helper)
            .current_dir(root)
            .env("NO_COLOR", "1")
            .args(["run", "main", "do-tally", "--config"])
            .arg(root.join("velvet-config.json"))
            .arg("--input-dir")
            .arg(root.join("input"))
            .arg("--output-dir")
            .arg(root.join("output"))
            .stdin(Stdio::null())
            .output()?;
        if let Some(reason) = &self.expect.refused {
            ensure!(
                !output.status.success()
                    && [output.stdout, output.stderr]
                        .iter()
                        .any(|stream| String::from_utf8_lossy(stream).contains(reason)),
                "Missing expected area-operation refusal"
            );
            return Ok(());
        }
        ensure!(output.status.success(), "Velvet count failed");
        *step = 2;
        self.verify(root)
    }
}

fn read(path: &Path) -> Result<Value> {
    let f = File::open(path).context("Expected Velvet output missing")?;
    Ok(serde_json::from_reader(f).context("Malformed Velvet output")?)
}

fn check_totals(result: &Value, expected: &[u32], scope: &str) -> Result<()> {
    let rows = result["candidate_result"]
        .as_array()
        .context("Missing candidate results")?;
    ensure!(
        rows.len() == expected.len() && matches!(expected.len(), 0 | 3),
        "Wrong number of candidate totals: {scope}"
    );
    for (name, count) in NAMES.iter().zip(expected) {
        let row = rows
            .iter()
            .find(|row| row["candidate"]["name"] == *name)
            .context("Missing candidate")?;
        ensure!(
            row["total_count"] == *count,
            "Incorrect count for {name} in {scope}: expected {count}"
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let helper = PathBuf::from(args.next().context("Provide Velvet binary")?).canonicalize()?;
    let out = PathBuf::from(args.next().context("Provide a new result directory")?);
    let id = args.next();
    ensure!(
        args.next().is_none(),
        "Usage: step-area-count VELVET NEW_REPORT_DIR [CASE_ID]"
    );
    fs::create_dir(&out)?;
    let mut failed = 0;
    let mut executed = 0;
    for case in serde_json::from_str::<Vec<Case>>(CASES)? {
        if id
            .as_deref()
            .is_some_and(|v| v != std::ffi::OsStr::new(&case.id))
        {
            continue;
        }
        ensure!(
            case.id.starts_with("velvet-")
                && case
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Invalid case ID"
        );
        ensure!(
            case.sheets
                .keys()
                .all(|c| matches!(c.as_str(), "IN_PERSON" | "PAPER" | "POSTAL")),
            "Invalid channel"
        );
        let dest = out.join(&case.id);
        fs::create_dir(&dest)?;
        let mut step = 0;
        let result = case.run(&helper, &mut step);
        let verdict = if result.is_ok() { "passed" } else { "failed" };
        let titles: &[&str] = if case.expect.refused.is_some() {
            &[
                "Prepare nine synthetic ballots",
                "Check the area operation refusal",
            ]
        } else {
            &[
                "Prepare nine synthetic ballots and approved sheets",
                "Count with Velvet and mark winners",
                "Verify the hand-counted results and area rules",
            ]
        };
        let mut steps:Vec<_>=titles.iter().enumerate().map(|(i,title)|json!({"title":title,"status":if i<step{"passed"}else if i==step{verdict}else{"pending"}})).collect();
        if let Some(reason) = &case.expect.refused {
            steps[1]["expected"] = json!(reason);
        }
        if let Some(counts) = &case.expect.contest {
            let totals: Vec<_> = NAMES
                .iter()
                .zip(counts)
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            steps[2]["expected"] = json!(totals.join(", "));
            if result.is_ok() {
                steps[2]["actual"] = json!("All candidate totals matched");
            }
        }
        if let Err(error) = result {
            failed += 1;
            let detail = if error.is::<std::io::Error>() || error.is::<serde_json::Error>() {
                "Could not read or write the expected Velvet files".to_owned()
            } else {
                error.to_string()
            };
            steps[step]["detail"] = json!(detail);
            eprintln!("{}: {detail}", case.id);
        } else {
            println!("{}: passed", case.id);
        }
        let source = if case.id.starts_with("velvet-f") {
            FAMILY
        } else {
            AREAS
        };
        let report = json!({"schemaVersion":1,"caseId":case.id,"title":case.title,"status":verdict,
            "source":{"suite":source,"case":case.title},"steps":steps,"artifacts":[],"buildSha":env::var("STEP_E2E_BUILD_SHA").ok()});
        let mut file = NamedTempFile::new_in(&dest)?;
        serde_json::to_writer(&mut file, &report)?;
        file.persist(dest.join("run.json"))?;
        executed += 1;
    }
    ensure!(executed > 0, "Unknown case ID");
    ensure!(failed == 0, "{failed} area tally cases failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_titles() {
        let cases: Vec<Case> = serde_json::from_str(CASES).unwrap();
        assert_eq!(cases.len(), 29);
        for path in [FAMILY, AREAS] {
            let reference =
                fs::read_to_string(format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let titles = reference
                .split_once("*** Test Cases ***")
                .unwrap()
                .1
                .split("*** Keywords ***")
                .next()
                .unwrap()
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with(char::is_whitespace))
                .map(|l| l.split("    ").next().unwrap());
            assert!(titles.eq(cases
                .iter()
                .filter(|c| c.id.starts_with("velvet-f") == (path == FAMILY))
                .map(|c| c.title.as_str())));
        }
    }
    #[test]
    fn absent_is_not_empty() {
        assert!(check_totals(&json!({}), &[], "North").is_err());
        assert!(check_totals(&json!({"candidate_result":[]}), &[], "North").is_ok());
        assert!(check_totals(&json!({"candidate_result":[]}), &[0, 0, 0], "North").is_err());
    }
    #[test]
    fn only_runoff_ranks_the_second_preference() {
        assert_eq!(decoded(SOUTH, true)[3]["choices"][1]["selected"], 1);
        assert_eq!(decoded(SOUTH, false)[3]["choices"][1]["selected"], -1);
    }
}
