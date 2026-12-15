// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Exact run coverage for the migrated native cases, not the full Robot ledger.
#[path = "background/seed.rs"]
mod seed;
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fs::{self, File},
    io::Read,
    path::Path,
};

const PLAN: &str = include_str!("../../../scripts/e2e/native-cases.tsv");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    schema_version: u8,
    case_id: String,
    build_sha: String,
    status: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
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
                    "plurality" | "revote" | "ballot-screen" | "contest-marks" | "area-count"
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

// The explicitly selected service trial is never combined with the required
// native plan. Read only the case identifiers from the typed driver fixtures.
fn service_plan() -> Result<BTreeMap<&'static str, &'static str>> {
    #[derive(Deserialize)]
    struct Entry<'a> {
        id: &'a str,
    }
    let mut expected = BTreeMap::from([
        ("online-accepted", "voting-checks"),
        ("online-refused", "voting-checks"),
    ]);
    for (lane, count, data) in [
        (
            "event-contracts",
            115,
            include_str!("step-election-plurality/contracts.json"),
        ),
        (
            "election-contracts",
            61,
            include_str!("step-election-plurality/election-contracts.json"),
        ),
        (
            "import-checks",
            76,
            include_str!("step-election-plurality/import_checks.json"),
        ),
        (
            "voting-checks",
            8,
            include_str!("step-election-plurality/period.json"),
        ),
        (
            "access-checks",
            10,
            include_str!("step-election-plurality/access.json"),
        ),
    ] {
        let cases: Vec<Entry<'static>> = serde_json::from_str(data)?;
        ensure!(
            cases.len() == count,
            "Unexpected number of {lane} contracts"
        );
        for case in cases {
            ensure!(
                !case.id.is_empty()
                    && case
                        .id
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
                "Invalid contract identifier"
            );
            ensure!(
                expected.insert(case.id, lane).is_none(),
                "Duplicate contract identifier"
            );
        }
    }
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

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let seed = seed::Seed::read()?;
    println!("Background seed {} ({})", seed.digits, seed.source);
    let seeded = PLAN.replace(
        "ballot-background-seed-1-",
        &format!("ballot-background-seed-{}-", seed.digits),
    );
    let (expected, dir, sha) = match args.as_slice() {
        [dir, sha] => (plan(&seeded)?, dir, sha),
        [flag, dir, sha] if flag == "--service-trial" => (service_plan()?, dir, sha),
        _ => bail!("Usage: step-native-coverage [--service-trial] RUN_DIR BUILD_SHA"),
    };
    let sha = sha.to_str().context("Invalid build SHA")?;
    ensure!(
        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid build SHA"
    );
    let dir = Path::new(dir);
    ensure!(
        fs::symlink_metadata(dir)?.is_dir(),
        "Expected a regular results directory"
    );
    let mut records = vec![];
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
    verify(&expected, &records, sha)?;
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
    fn service_trial_cannot_substitute_for_required_coverage() {
        let trial = service_plan().unwrap();
        let required = plan(PLAN).unwrap();
        assert_eq!(trial.len(), 272);
        let mut records: Vec<_> = trial
            .iter()
            .map(|(id, lane)| {
                let mut r = result("passed", "passed");
                r.case_id = id.to_string();
                (lane.to_string(), r)
            })
            .collect();
        verify(&trial, &records, "expected").unwrap();
        assert!(verify(&required, &records, "expected").is_err());
        assert!(verify(&trial, &records, "another-build").is_err());
        records[0].1.steps[0].status = "pending".into();
        assert!(verify(&trial, &records, "expected").is_err());
        records.remove(0);
        assert!(verify(&trial, &records, "expected").is_err());
    }

    #[test]
    fn known_plan_and_real_execution() {
        assert_eq!(plan(PLAN).unwrap().len(), 465);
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
