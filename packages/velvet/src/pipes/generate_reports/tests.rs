// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! End-to-end tests of the generate-reports pipe over a synthetic election
//! written straight into the do-tally and mark-winners output folders.
//! Every id is fixed, so the reports are the same bytes on every run.

use super::*;
use crate::cli::{state::Stage, CliRun};
use crate::config::PipeConfig;
use crate::fixtures::contests::get_contest_1;
use crate::pipes::do_tally::OUTPUT_BREAKDOWNS_FOLDER;
use crate::pipes::pipe_inputs::{
    InputElectionConfig, PREFIX_ALL_AREAS, PREFIX_AREA, PREFIX_TALLY_SHEET,
};
use crate::pipes::pipe_name::PipeName;
use sequent_core::ballot::ElectionPresentation;
use std::path::Path;
use std::time::{Duration, Instant};
use walkdir::WalkDir;

const SYSTEM_TEMPLATE: &str =
    "<html><script src=\"{{file_qrcode_lib}}\"></script>{{{rendered_user_template}}}</html>";

/// The shape of a synthetic election.
#[derive(Clone, Copy)]
pub(super) struct Shape {
    pub contests: u128,
    pub areas: u128,
    /// How many areas each contest is in.
    pub areas_per_contest: u128,
    /// Add tally sheets, aggregates and breakdowns to the first contest.
    pub extras: bool,
}

pub(super) struct SyntheticTally {
    pub dir: tempfile::TempDir,
    pub pipe: GenerateReports,
}

impl SyntheticTally {
    pub fn reports_dir(&self) -> PathBuf {
        self.dir
            .path()
            .join(PipeNameOutputDir::GenerateReports.as_ref())
    }
}

fn id(kind: u128, index: u128) -> Uuid {
    Uuid::from_u128((kind << 64) | index)
}

fn tenant_id() -> Uuid {
    id(1, 0)
}

fn election_event_id() -> Uuid {
    id(2, 0)
}

fn election_id() -> Uuid {
    id(3, 0)
}

fn contest_id(index: u128) -> Uuid {
    id(4, index)
}

fn area_id(index: u128) -> Uuid {
    id(5, index)
}

fn contest(index: u128) -> Contest {
    let mut contest = get_contest_1(&tenant_id(), &election_event_id(), &election_id());
    contest.id = contest_id(index).to_string();
    contest.name = Some(format!("Contest {index:04}"));
    for candidate in &mut contest.candidates {
        candidate.contest_id = contest.id.clone();
    }
    contest
}

fn area_config(index: u128) -> AreaConfig {
    AreaConfig {
        id: area_id(index),
        name: format!("Area {index:04}"),
        tenant_id: tenant_id(),
        election_event_id: election_event_id(),
        election_id: election_id(),
        census: 100 + index as u64,
        parent_id: None,
        auditable_votes: 0,
        votes_by_channel: None,
    }
}

fn contest_result(contest: &Contest, seed: u64) -> ContestResult {
    let candidate_result = contest
        .candidates
        .iter()
        .enumerate()
        .map(|(position, candidate)| CandidateResult {
            candidate: candidate.clone(),
            percentage_votes: (position as f64) * 10.0 + 0.5,
            total_count: seed % 7 + position as u64,
        })
        .collect();
    ContestResult {
        contest: contest.clone(),
        census: 1000 + seed,
        percentage_census: 100.0,
        total_votes: 20 + seed % 5,
        percentage_total_votes: 2.25,
        total_valid_votes: 18,
        candidate_result,
        ..Default::default()
    }
}

fn winners(contest: &Contest, seed: u64) -> Vec<WinnerResult> {
    contest
        .candidates
        .iter()
        .take(1)
        .map(|candidate| WinnerResult {
            candidate: candidate.clone(),
            total_count: seed % 7 + 4,
            winning_position: 1,
        })
        .collect()
}

fn write_json(path: &Path, value: &impl Serialize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

/// Writes the contest result and winners of one tally unit below `relative`
/// (a path relative to an election/contest/area folder).
fn write_unit(
    root: &Path,
    contest: &Contest,
    contest_index: u128,
    area_index: Option<u128>,
    relative: &Path,
    seed: u64,
) {
    let tally = PipeInputs::build_path(
        &root.join(PipeNameOutputDir::DoTally.as_ref()),
        &election_id(),
        Some(&contest_id(contest_index)),
        area_index.map(area_id).as_ref(),
    )
    .join(relative);
    let marked = PipeInputs::build_path(
        &root.join(PipeNameOutputDir::MarkWinners.as_ref()),
        &election_id(),
        Some(&contest_id(contest_index)),
        area_index.map(area_id).as_ref(),
    )
    .join(relative);
    write_json(
        &tally.join(OUTPUT_CONTEST_RESULT_FILE),
        &contest_result(contest, seed),
    );
    write_json(&marked.join(OUTPUT_WINNERS), &winners(contest, seed));
}

fn write_unit_with_extras(
    root: &Path,
    contest: &Contest,
    contest_index: u128,
    area_index: Option<u128>,
    seed: u64,
    extras: bool,
) {
    write_unit(
        root,
        contest,
        contest_index,
        area_index,
        Path::new(""),
        seed,
    );
    if !extras {
        return;
    }
    let breakdown = Path::new(OUTPUT_BREAKDOWNS_FOLDER).join("ONLINE");
    write_unit(
        root,
        contest,
        contest_index,
        area_index,
        &breakdown,
        seed + 1,
    );
    if area_index.is_some() {
        let aggregate = Path::new(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        write_unit(
            root,
            contest,
            contest_index,
            area_index,
            aggregate,
            seed + 2,
        );
        let sheet = PathBuf::from(format!("{PREFIX_TALLY_SHEET}sheet-1"));
        write_unit(root, contest, contest_index, area_index, &sheet, seed + 3);
    }
}

/// The areas of contest `index`.
fn contest_areas(shape: Shape, index: u128) -> Vec<u128> {
    (0..shape.areas_per_contest)
        .map(|offset| (index * 3 + offset) % shape.areas)
        .collect()
}

pub(super) fn synthetic_tally(shape: Shape, config_overrides: serde_json::Value) -> SyntheticTally {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();

    let contest_list = (0..shape.contests)
        .map(|contest_index| {
            let contest = contest(contest_index);
            let extras = shape.extras && contest_index == 0;
            write_unit_with_extras(
                &root,
                &contest,
                contest_index,
                None,
                contest_index as u64,
                extras,
            );
            let mut area_indices = contest_areas(shape, contest_index);
            area_indices.sort();
            area_indices.dedup();
            let area_list = area_indices
                .into_iter()
                .map(|area_index| {
                    let seed = (contest_index * 31 + area_index) as u64;
                    write_unit_with_extras(
                        &root,
                        &contest,
                        contest_index,
                        Some(area_index),
                        seed,
                        extras,
                    );
                    let area = area_config(area_index);
                    InputAreaConfig {
                        id: area.id,
                        election_id: election_id(),
                        contest_id: contest_id(contest_index),
                        census: area.census,
                        auditable_votes: 0,
                        path: PathBuf::new(),
                        area,
                    }
                })
                .collect();
            InputContestConfig {
                id: contest_id(contest_index),
                election_id: election_id(),
                contest,
                area_list,
                path: PathBuf::new(),
            }
        })
        .collect();

    let areas = (0..shape.areas)
        .map(|area_index| TreeNodeArea {
            id: area_id(area_index).to_string(),
            tenant_id: tenant_id().to_string(),
            annotations: (area_index == 1).then(|| json!({"registered_voters": "42"})),
            election_event_id: election_event_id().to_string(),
            parent_id: None,
        })
        .collect();

    let election = InputElectionConfig {
        id: election_id(),
        name: "Election".to_string(),
        alias: "Election alias".to_string(),
        description: "Election description".to_string(),
        dates: None,
        annotations: HashMap::new(),
        election_event_annotations: HashMap::new(),
        ballot_styles: Default::default(),
        contest_list,
        path: PathBuf::new(),
        census: 5000,
        total_votes: 20,
        areas,
        presentation: Some(ElectionPresentation {
            consolidated_report_policy: Some(ConsolidatedReportPolicy::GENERATE),
            ..Default::default()
        }),
    };

    let mut config = json!({
        "enable_pdfs": false,
        "report_content_template": null,
        "pdf_options": null,
        "execution_annotations": {"date_printed": "2026-01-01 00:00"},
        "system_template": SYSTEM_TEMPLATE,
        "extra_data": {"file_qrcode_lib": "https://assets.example/qrcode.js"},
        "tally_type": "ELECTORAL_RESULTS",
        "tally_session_configuration": null,
    });
    if let (Some(config), serde_json::Value::Object(overrides)) =
        (config.as_object_mut(), config_overrides)
    {
        config.extend(overrides);
    }

    let pipe = GenerateReports::new(PipeInputs {
        cli: CliRun {
            stage: "main".to_string(),
            pipe_id: "gen-report".to_string(),
            config: PathBuf::new(),
            input_dir: PathBuf::new(),
            output_dir: root,
        },
        root_path_config: PathBuf::new(),
        root_path_ballots: PathBuf::new(),
        root_path_tally_sheets: PathBuf::new(),
        root_path_database: PathBuf::new(),
        stage: Stage {
            name: "main".to_string(),
            pipeline: vec![PipeConfig {
                id: "gen-report".to_string(),
                pipe: PipeName::GenerateReports,
                config: Some(config),
            }],
            current_pipe: Some(PipeName::GenerateReports),
            previous_pipe: None,
        },
        election_list: vec![election],
    });

    SyntheticTally { dir, pipe }
}

/// Every file below `dir`, by path relative to `dir`, with its hash.
pub(super) fn manifest(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = WalkDir::new(dir)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            let relative = entry
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let bytes = fs::read(entry.path()).unwrap();
            (relative, hash_b64(&bytes).unwrap())
        })
        .collect();
    files.sort();
    files
}

pub(super) fn manifest_digest(manifest: &[(String, String)]) -> String {
    let text = manifest
        .iter()
        .map(|(path, hash)| format!("{path} {hash}\n"))
        .collect::<String>();
    hash_b64(text.as_bytes()).unwrap()
}

fn small_shape() -> Shape {
    Shape {
        contests: 6,
        areas: 5,
        areas_per_contest: 3,
        extras: true,
    }
}

/// Whether serde_json keeps map keys in insertion order, as it does when a
/// crate in the build (windmill's dependencies do) enables its
/// `preserve_order` feature. Report JSON then lists keys in another order.
pub(super) fn maps_preserve_order() -> bool {
    let mut map = Map::new();
    map.insert("b".to_string(), json!(1));
    map.insert("a".to_string(), json!(2));
    serde_json::to_string(&map).unwrap() == r#"{"b":1,"a":2}"#
}

/// Digest of every report the generate-reports pipe wrote for
/// `small_shape()` before its rendering overhead was removed, for each order
/// of map keys. The pipe must keep writing exactly these bytes. If a template
/// or the report data changes on purpose, the test prints the new manifest
/// and digest; it has to run with and without `serde_json/preserve_order`.
fn reference_digest() -> &'static str {
    if maps_preserve_order() {
        "lGcAs2xVJZktr2ULTeZIABF52z9ypHKy2hHWGas8EHQUk1Cfi8p5DtFHGnenUG3KRDEYsAtPd2TDE8hXCe4NNg"
    } else {
        "VYl2EB/LvCrxUp+ScpMrFg90NbL6yG/tccuIFVVjxl888Nz0Mqc8wio4LIdYXaJqPQ9C/8IbcFd2EgPHL/Isbw"
    }
}
const REFERENCE_FILE_COUNT: usize = 74;

#[test]
fn reports_are_byte_identical_to_the_reference() {
    let tally = synthetic_tally(small_shape(), json!({}));
    tally.pipe.exec().unwrap();
    let manifest = manifest(&tally.reports_dir());
    let digest = manifest_digest(&manifest);
    let listing = manifest
        .iter()
        .map(|(path, hash)| format!("{path} {hash}"))
        .collect::<Vec<_>>()
        .join("\n");

    assert_eq!(
        (manifest.len(), digest.as_str()),
        (REFERENCE_FILE_COUNT, reference_digest()),
        "report files changed:\n{listing}"
    );
}

#[test]
fn reports_are_the_same_bytes_on_every_run() {
    let first = synthetic_tally(small_shape(), json!({}));
    first.pipe.exec().unwrap();
    let second = synthetic_tally(small_shape(), json!({}));
    second.pipe.exec().unwrap();

    assert_eq!(
        manifest(&first.reports_dir()),
        manifest(&second.reports_dir())
    );
}

/// Renders one report per area-contest, area and contest of an election
/// with many contests. Each render used to re-read the pipe config, build a
/// new template registry, compile every template and index the whole
/// contest list, and each area-contest's results were read twice.
#[test]
fn rendering_many_reports_stays_fast() {
    let shape = Shape {
        contests: 600,
        areas: 600,
        areas_per_contest: 4,
        extras: false,
    };
    let tally = synthetic_tally(shape, json!({}));

    let started = Instant::now();
    tally.pipe.exec().unwrap();
    let elapsed = started.elapsed();

    let reports = manifest(&tally.reports_dir()).len() / 2;
    println!(
        "rendered {reports} reports in {elapsed:?} ({:?} per report)",
        elapsed / reports as u32
    );
    assert!(
        elapsed < Duration::from_secs(120),
        "rendering {reports} reports took {elapsed:?}"
    );
}

fn is_area_report(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment.starts_with(PREFIX_AREA) || segment == PREFIX_ALL_AREAS)
}

#[test]
fn without_area_reports_only_the_contest_and_election_reports_are_rendered() {
    let all = synthetic_tally(small_shape(), json!({ "tally_reports_policy": "all" }));
    all.pipe.exec().unwrap();
    let without_areas = synthetic_tally(
        small_shape(),
        json!({ "tally_reports_policy": "no-area-reports" }),
    );
    without_areas.pipe.exec().unwrap();

    let all = manifest(&all.reports_dir());
    let without_areas = manifest(&without_areas.reports_dir());
    let expected: Vec<(String, String)> = all
        .iter()
        .filter(|(path, _)| !is_area_report(path))
        .cloned()
        .collect();

    assert_eq!(all.len(), REFERENCE_FILE_COUNT);
    assert_eq!(manifest_digest(&all), reference_digest());
    assert_eq!(without_areas, expected);
    assert_eq!(
        without_areas.len(),
        2 * (small_shape().contests as usize + 1)
    );
}

#[test]
fn without_area_reports_no_area_folder_is_created() {
    let tally = synthetic_tally(
        small_shape(),
        json!({ "tally_reports_policy": "no-area-reports" }),
    );
    tally.pipe.exec().unwrap();

    let area_paths: Vec<String> = WalkDir::new(tally.reports_dir())
        .into_iter()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().to_string_lossy().into_owned())
        .filter(|path| is_area_report(path))
        .collect();
    assert_eq!(area_paths, Vec::<String>::new());
}
