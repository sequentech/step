// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Exact run coverage for the migrated native cases, not the full Robot ledger.
#[path = "background/seed.rs"]
mod seed;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    io::Read,
    path::Path,
};

const PLAN: &str = include_str!("../../../scripts/e2e/native-cases.tsv");

const STACK: &str = include_str!("../../../scripts/e2e/native-stack-cases.tsv");
const LANES: [&str; 5] = [
    "event-contracts",
    "revote",
    "import-checks",
    "mayoral",
    "ballot-service",
];

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    schema_version: u8,
    case_id: String,
    build_sha: String,
    status: String,
    steps: Vec<Step>,
}

#[derive(Deserialize, Serialize)]
struct Step {
    status: String,
}

fn plan(text: &str) -> Result<BTreeMap<&str, &str>> {
    let mut expected = BTreeMap::new();
    for row in text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (id, lane) = row.split_once('\t').context("Invalid plan row")?;
        ensure!(
            !id.is_empty()
                && matches!(
                    lane,
                    "plurality"
                        | "revote"
                        | "ballot-screen"
                        | "contest-marks"
                        | "area-count"
                        | "event-contracts"
                        | "import-checks"
                        | "mayoral"
                        | "ballot-service"
                ),
            "Invalid case or lane"
        );
        ensure!(
            expected.insert(id, lane).is_none(),
            "Duplicate case in plan"
        );
    }
    ensure!(!expected.is_empty(), "Empty native coverage plan");
    Ok(expected)
}

fn read_run(path: &Path) -> Result<Run> {
    let info = fs::symlink_metadata(path)?;
    ensure!(
        info.is_file() && info.len() < 1024 * 1024,
        "Invalid manifest file"
    );
    let mut data = Vec::new();
    File::open(path)?.take(1024 * 1024).read_to_end(&mut data)?;
    ensure!(data.len() < 1024 * 1024, "Manifest exceeds size limit");
    serde_json::from_slice(&data).map_err(|_| anyhow::anyhow!("Invalid native manifest"))
}

fn collect(dir: &Path, lane: &str, depth: u8, records: &mut Vec<(String, Run)>) -> Result<()> {
    ensure!(depth <= 8, "Native report tree is too deep");
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&entry.path(), lane, depth + 1, records)?;
        } else if entry.file_name() == "run.json" {
            ensure!(records.len() < 4096, "Too many native manifests");
            records.push((lane.to_owned(), read_run(&entry.path())?));
        }
    }
    Ok(())
}

fn verify(expected: &BTreeMap<&str, &str>, records: &[(String, Run)], sha: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    let mut incomplete = BTreeSet::new();
    for (lane, run) in records {
        let id = run.case_id.as_str();
        // Do not echo untrusted directory names or manifest data.
        ensure!(
            expected.get(id) == Some(&lane.as_str()),
            "Unplanned case or wrong execution lane"
        );
        ensure!(seen.insert(id), "Duplicate run for {id}");
        ensure!(
            run.schema_version == 1 && run.build_sha == sha,
            "Invalid version or stale build for {id}"
        );
        if run.status != "passed"
            || run.steps.is_empty()
            || run.steps.iter().any(|step| step.status != "passed")
        {
            incomplete.insert(id);
        }
    }
    let missing: Vec<_> = expected
        .keys()
        .copied()
        .filter(|id| !seen.contains(id))
        .collect();
    ensure!(
        missing.is_empty() && incomplete.is_empty(),
        "Native coverage incomplete: missing [{}]; failed, skipped, or incomplete [{}]",
        missing.join(", "),
        incomplete.into_iter().collect::<Vec<_>>().join(", ")
    );
    Ok(())
}

// Only the fields consumed by verify() survive serialization. Never copy
// raw driver output, diagnostics, or arbitrary paths to the aggregate job.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    seed: String,
    runs: Vec<Run>,
}

fn gather(dir: &Path, seed: &str, attempt: u32) -> Result<Vec<(String, Run)>> {
    let mut records = vec![];
    ensure!(
        fs::read_dir(dir)?.count() == LANES.len(),
        "Expected one artifact per stack lane"
    );
    for lane in LANES {
        let path = dir
            .join(format!("native-stack-10-1-{lane}-{attempt}"))
            .join("coverage.json");
        let info = fs::symlink_metadata(&path)?;
        ensure!(
            info.is_file() && info.len() < 1024 * 1024,
            "Invalid stack evidence file"
        );
        let data = fs::read(path)?;
        let evidence: Evidence = serde_json::from_slice(&data).context("Invalid stack evidence")?;
        ensure!(evidence.seed == seed, "Mismatched stack seed for {lane}");
        records.extend(evidence.runs.into_iter().map(|run| (lane.to_owned(), run)));
    }
    Ok(records)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [dir, sha, mode @ ..] = args.as_slice() else {
        bail!("Usage: step-native-coverage RUN_DIR BUILD_SHA [--stack ATTEMPT | --stack-lane LANE REPORT_DIR]");
    };
    let (ledger, lane_output) = match mode {
        [] => (PLAN, None),
        [flag, _] if flag == "--stack" => (STACK, None),
        [flag, lane, output] if flag == "--stack-lane" => {
            let lane = lane.to_str().context("Invalid lane")?;
            ensure!(LANES.contains(&lane), "Unknown stack lane");
            (STACK, Some((lane, Path::new(output))))
        }
        _ => bail!("Invalid coverage profile"),
    };
    let sha = sha.to_str().context("Invalid build SHA")?;
    ensure!(
        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid build SHA"
    );
    let seed = seed::Seed::read()?;
    println!("Background seed {} ({})", seed.digits, seed.source);
    let seeded = ledger
        .replace(
            "ballot-background-seed-1-",
            &format!("ballot-background-seed-{}-", seed.digits),
        )
        .replace(
            "mayoral-count-seed1\t",
            &format!("mayoral-count-seed{}\t", seed.digits),
        );
    let mut expected = plan(&seeded)?;
    if let Some((lane, _)) = lane_output {
        expected.retain(|_, planned| *planned == lane);
        ensure!(!expected.is_empty(), "Empty stack lane");
    }
    let dir = Path::new(dir);
    ensure!(
        fs::symlink_metadata(dir)?.is_dir(),
        "Expected a regular results directory"
    );
    let mut records = vec![];
    if let [_, attempt] = mode {
        let attempt: u32 = attempt.to_str().context("Invalid attempt")?.parse()?;
        ensure!(attempt > 0, "Invalid run attempt");
        records = gather(dir, &seed.digits, attempt)?;
    } else {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let lane = entry.file_name();
            let lane = lane.to_str().context("Invalid result lane")?;
            ensure!(
                entry.file_type()?.is_dir() && expected.values().any(|known| *known == lane),
                "Unplanned result lane"
            );
            collect(&entry.path(), lane, 0, &mut records)?;
        }
    }
    verify(&expected, &records, sha)?;
    if let Some((_, output)) = lane_output {
        let evidence = Evidence {
            seed: seed.digits,
            runs: records.into_iter().map(|(_, run)| run).collect(),
        };
        serde_json::to_writer(File::create_new(output.join("coverage.json"))?, &evidence)?;
    }
    println!(
        "Passed all {} planned native scenarios on the expected build",
        expected.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(status: &str, step: &str) -> Run {
        Run {
            schema_version: 1,
            case_id: "a".into(),
            build_sha: "expected".into(),
            status: status.into(),
            steps: vec![Step {
                status: step.into(),
            }],
        }
    }

    #[test]
    fn known_plan_and_real_execution() {
        let baseline = plan(PLAN).unwrap();
        let stack = plan(STACK).unwrap();
        assert_eq!(baseline.len(), 462);
        assert_eq!(baseline["revote-limit-configuration"], "revote");
        assert_eq!(stack.len(), 426);
        assert!(stack.keys().all(|id| !baseline.contains_key(id)));
        for (lane, n) in LANES.iter().zip([240, 13, 70, 53, 50]) {
            assert_eq!(stack.values().filter(|v| *v == lane).count(), n);
        }
        let p = plan("a\tplurality\n").unwrap();
        assert!(verify(
            &p,
            &[("plurality".into(), result("passed", "passed"))],
            "expected"
        )
        .is_ok());
        assert!(verify(&p, &[], "expected")
            .unwrap_err()
            .to_string()
            .contains("missing [a]"));
        assert!(verify(
            &p,
            &[("revote".into(), result("passed", "passed"))],
            "expected"
        )
        .is_err());
        assert!(verify(
            &p,
            &[("plurality".into(), result("passed", "passed"))],
            "different"
        )
        .is_err());
    }

    #[test]
    fn stack_rejects_a_missing_shard_or_mismatched_seed() {
        let dir = tempfile::tempdir().unwrap();
        for lane in LANES {
            assert!(gather(dir.path(), "42", 2).is_err());
            let out = dir.path().join(format!("native-stack-10-1-{lane}-2"));
            fs::create_dir(&out).unwrap();
            serde_json::to_writer(
                File::create(out.join("coverage.json")).unwrap(),
                &Evidence {
                    seed: "42".to_owned(),
                    runs: vec![result("passed", "passed")],
                },
            )
            .unwrap();
        }
        assert!(gather(dir.path(), "1", 2).is_err());
        assert!(gather(dir.path(), "42", 1).is_err());
        let rows = gather(dir.path(), "42", 2).unwrap();
        assert_eq!(rows.len(), LANES.len());
        assert!(verify(&plan(STACK).unwrap(), &rows, "expected").is_err());
    }

    #[test]
    fn never_lets_a_duplicate_overwrite_pass_or_fail() {
        let p = plan("a\tplurality\n").unwrap();
        for statuses in [["failed", "passed"], ["passed", "failed"]] {
            let rows = statuses.map(|s| ("plurality".into(), result(s, s)));
            assert!(verify(&p, &rows, "expected")
                .unwrap_err()
                .to_string()
                .contains("Duplicate"));
        }
        assert!(plan("a\tplurality\na\trevote").is_err());
    }

    #[test]
    fn passed_requires_completed_steps_and_all_planned_cases() {
        let p = plan("a\tplurality\nb\trevote").unwrap();
        let error = verify(
            &p,
            &[("plurality".into(), result("passed", "skipped"))],
            "expected",
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("missing [b]"));
        assert!(error.contains("incomplete [a]"));
    }
}
