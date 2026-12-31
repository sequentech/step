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
use crate::pipes::do_tally::{ExtendedMetricsContest, OUTPUT_BREAKDOWNS_FOLDER};
use crate::pipes::pipe_inputs::{
    InputElectionConfig, PREFIX_ALL_AREAS, PREFIX_AREA, PREFIX_TALLY_SHEET,
};
use crate::pipes::pipe_name::PipeName;
use sequent_core::ballot::{ElectionPresentation, VotingStatusChannel};
use sequent_core::election_config::manifest::REPORT_MANIFEST_NAME;
use sequent_core::types::participation::VotesByChannel;
use sequent_core::types::tally_sheets::VotingChannel;
use serde_json::json;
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
    /// Add tally sheets, aggregates, breakdowns and votes by channel to the
    /// first contest.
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

pub(super) fn election_id(index: u128) -> Uuid {
    id(3, index)
}

/// The id of a contest, which no two elections share.
fn contest_id(election: u128, index: u128) -> Uuid {
    id(4, (election << 32) | index)
}

fn area_id(index: u128) -> Uuid {
    id(5, index)
}

fn contest(election: u128, index: u128) -> Contest {
    let mut contest = get_contest_1(&tenant_id(), &election_event_id(), &election_id(election));
    contest.id = contest_id(election, index).to_string();
    contest.name = Some(format!("Contest {index:04}"));
    for candidate in &mut contest.candidates {
        candidate.contest_id = contest.id.clone();
    }
    contest
}

fn area_config(election: u128, index: u128) -> AreaConfig {
    AreaConfig {
        id: area_id(index),
        name: format!("Area {index:04}"),
        tenant_id: tenant_id(),
        election_event_id: election_event_id(),
        election_id: election_id(election),
        census: 100 + index as u64,
        parent_id: None,
        auditable_votes: 0,
        votes_by_channel: None,
    }
}

fn votes_by_channel(seed: u64) -> VotesByChannel {
    VotesByChannel::from([
        (
            ParticipationChannel::TallySheet(VotingChannel::PAPER),
            seed % 3,
        ),
        (
            ParticipationChannel::CastVote(VotingStatusChannel::KIOSK),
            2 + seed % 5,
        ),
        (
            ParticipationChannel::CastVote(VotingStatusChannel::ONLINE),
            10,
        ),
    ])
}

fn contest_result(contest: &Contest, seed: u64, extras: bool) -> ContestResult {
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
        extended_metrics: extras.then(|| ExtendedMetricsContest {
            votes_by_channel: votes_by_channel(seed),
            ..Default::default()
        }),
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

/// The folder of a contest, or of one of its areas, below a pipe's output.
fn unit_path(
    root: &Path,
    pipe: PipeNameOutputDir,
    contest: &Contest,
    area_index: Option<u128>,
) -> PathBuf {
    PipeInputs::build_path(
        &root.join(pipe.as_ref()),
        &Uuid::parse_str(&contest.election_id).unwrap(),
        Some(&Uuid::parse_str(&contest.id).unwrap()),
        area_index.map(area_id).as_ref(),
    )
}

/// Writes the contest result and winners of one tally unit below `relative`
/// (a path relative to an election/contest/area folder).
fn write_unit(
    root: &Path,
    contest: &Contest,
    area_index: Option<u128>,
    relative: &Path,
    seed: u64,
    extras: bool,
) {
    let tally = unit_path(root, PipeNameOutputDir::DoTally, contest, area_index).join(relative);
    let marked =
        unit_path(root, PipeNameOutputDir::MarkWinners, contest, area_index).join(relative);
    write_json(
        &tally.join(OUTPUT_CONTEST_RESULT_FILE),
        &contest_result(contest, seed, extras),
    );
    write_json(&marked.join(OUTPUT_WINNERS), &winners(contest, seed));
}

fn write_unit_with_extras(
    root: &Path,
    contest: &Contest,
    area_index: Option<u128>,
    seed: u64,
    extras: bool,
) {
    write_unit(root, contest, area_index, Path::new(""), seed, extras);
    if !extras {
        return;
    }
    let breakdown = Path::new(OUTPUT_BREAKDOWNS_FOLDER).join("ONLINE");
    write_unit(root, contest, area_index, &breakdown, seed + 1, extras);
    if area_index.is_some() {
        let aggregate = Path::new(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        write_unit(root, contest, area_index, aggregate, seed + 2, extras);
        let sheet = PathBuf::from(format!("{PREFIX_TALLY_SHEET}sheet-1"));
        write_unit(root, contest, area_index, &sheet, seed + 3, extras);
    }
}

/// The areas of contest `index`.
fn contest_areas(shape: Shape, index: u128) -> Vec<u128> {
    (0..shape.areas_per_contest)
        .map(|offset| (index * 3 + offset) % shape.areas)
        .collect()
}

/// Writes the results of election `index` and returns its config.
fn synthetic_election(root: &Path, index: u128, shape: Shape) -> InputElectionConfig {
    let contest_list = (0..shape.contests)
        .map(|contest_index| {
            let contest = contest(index, contest_index);
            let extras = shape.extras && contest_index == 0;
            write_unit_with_extras(root, &contest, None, contest_index as u64, extras);
            let mut area_indices = contest_areas(shape, contest_index);
            area_indices.sort();
            area_indices.dedup();
            let area_list = area_indices
                .into_iter()
                .map(|area_index| {
                    let seed = (contest_index * 31 + area_index) as u64;
                    write_unit_with_extras(root, &contest, Some(area_index), seed, extras);
                    let area = area_config(index, area_index);
                    InputAreaConfig {
                        id: area.id,
                        election_id: election_id(index),
                        contest_id: contest_id(index, contest_index),
                        census: area.census,
                        auditable_votes: 0,
                        path: PathBuf::new(),
                        area,
                    }
                })
                .collect();
            InputContestConfig {
                id: contest_id(index, contest_index),
                election_id: election_id(index),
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

    InputElectionConfig {
        id: election_id(index),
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
    }
}

pub(super) fn synthetic_tally(shape: Shape, config_overrides: serde_json::Value) -> SyntheticTally {
    synthetic_event(&[shape], config_overrides)
}

/// A tally of one election per shape. The elections share the event's areas.
pub(super) fn synthetic_event(
    shapes: &[Shape],
    config_overrides: serde_json::Value,
) -> SyntheticTally {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let election_list = (0..)
        .zip(shapes)
        .map(|(index, shape)| synthetic_election(&root, index, *shape))
        .collect();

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
        election_list,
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
        "k0xOlu5OPU5gziFbS/yP3ajXCfnaDxMuCgvDLMm6EEUnNSz7SoQsbRYhL9hUHAYXcSyMZJF3ucmiujwiqsFoaw"
    } else {
        "WB6FPbr8uvarR5N6Mn++mcQRwytzp6P52UYzJdM/PPpkUoO/+5M8HY0scpsnrm1PK0dINO27s6BJ84+T78zvfg"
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

/// Renders one report per area-contest, area and contest of an election with
/// many contests, where reading the config, compiling the templates or
/// indexing the contests for each of them would take far longer.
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

/// A content template that prints what a run gives every report besides its
/// data (the zone and its texts, the copy), with the names of all of its
/// variables, and each report's participation and registered voters.
pub(super) const EVENT_CONTENT_TEMPLATE: &str = r#"{{#each this}}{{@key}} {{/each}}
{{#if execution_annotations.copy_total}}
Copy {{execution_annotations.copy_number}} of {{execution_annotations.copy_total}}
{{/if}}
{{execution_annotations.date_printed}}, event {{electionEventTimezone}}, election {{electionTimezone}}
{{datetime_zone "2026-07-01T10:30:00Z"}} | {{datetime_zone "2026-07-01T10:30:00Z" style="voter"}}
{{timezone_label electionTimezone "2026-07-01T10:30:00Z"}} | {{timezone_name electionTimezone "2026-07-01T10:30:00Z"}}
{{#each reports as |report|}}
  {{report.contest.name}} in {{report.area.name}} by {{report.channel_type}}: {{format_u64 report.contest_result.total_votes}} of {{report.area_annotations.registered_voters}}
  {{#each report.participation_by_channel}}
    {{this.label}} {{this.total}} {{format_percentage this.percentage}}
  {{/each}}
{{/each}}
"#;

/// A system template with the same zone and texts around the content.
pub(super) const EVENT_SYSTEM_TEMPLATE: &str = r#"<html>{{#each this}}<i>{{@key}}</i>{{/each}}
<p>{{datetime_zone "2026-01-01T10:30:00Z"}} {{timezone_name electionTimezone "2026-01-01T10:30:00Z"}}</p>
{{{rendered_user_template}}}</html>"#;

/// A run of an event imported from a signed configuration, whose reports are
/// printed in two copies: its first election votes in the event's zone and
/// its second in another.
pub(super) fn event_config() -> serde_json::Value {
    let second_election = election_id(1).to_string();
    json!({
        "report_content_template": EVENT_CONTENT_TEMPLATE,
        "system_template": EVENT_SYSTEM_TEMPLATE,
        "copies": 2,
        "configuration": {
            "external_id": "event",
            "revision": 3,
            "manifest_sha256": "ab".repeat(32),
            "template_sha256": "cd".repeat(32),
        },
        "template_variables": {
            "electionEventTimezone": "Europe/Madrid",
            "electionTimezone": "Europe/Madrid",
            "timezoneTexts": {
                "defaults": {
                    "timezones.dateTimeZone": "{{dateTime}} ({{zone}})",
                    "timezones.voterDateTimeZone": "{{dateTime}}, {{zoneName}}",
                    "timezones.abbr.Europe/Madrid": "CET",
                    "timezones.abbrDaylight.Europe/Madrid": "CEST",
                    "timezones.name.Europe/Madrid": "Central European Time",
                    "timezones.nameDaylight.Europe/Madrid": "Central European Summer Time",
                    "timezones.abbr.Asia/Tokyo": "JST",
                    "timezones.name.Asia/Tokyo": "Japan Standard Time",
                },
                "overrides": { "timezones.abbr.Asia/Tokyo": "Tokyo" },
            },
        },
        "election_time_zones": { second_election: "Asia/Tokyo" },
    })
}

pub(super) fn event_shapes() -> [Shape; 2] {
    [
        small_shape(),
        Shape {
            contests: 3,
            areas: 5,
            areas_per_contest: 2,
            extras: false,
        },
    ]
}

/// Digest of every report the pipe wrote for `event_config()` before its
/// rendering overhead was removed, for each order of map keys.
fn event_reference_digest() -> &'static str {
    if maps_preserve_order() {
        "NCz4cN35nWf47SSLwkGVcx3z33tiRP2IPPJk5rBZy54OMS9mVjJRkPUA1UsUrWVus3m/SVduLrEE8qVUV/GCoA"
    } else {
        "6LeWU3bfDidYPRLv9QnChoAiViMmh9lVeL0gOaC+xIqcYdEr4H10STqaSYWZUTtqM3NaeFsNqyqMv1O3pxfzeg"
    }
}
const EVENT_REFERENCE_FILE_COUNT: usize = 159;

#[test]
fn reports_with_zones_copies_and_a_signed_configuration_are_identical_to_the_reference() {
    let event = synthetic_event(&event_shapes(), event_config());
    event.pipe.exec().unwrap();
    let manifest = manifest(&event.reports_dir());

    let html = |election: u128| {
        let path = PipeInputs::build_path(&event.reports_dir(), &election_id(election), None, None);
        fs::read_to_string(path.join(OUTPUT_HTML)).unwrap()
    };
    for (election, summer, winter) in [
        (
            0,
            "July 01, 2026 12:30 (CEST) | July 01, 2026 12:30, Central European Summer Time",
            "January 01, 2026 11:30 (CET) Central European Time",
        ),
        (
            1,
            "July 01, 2026 19:30 (Tokyo) | July 01, 2026 19:30, Japan Standard Time",
            "January 01, 2026 19:30 (Tokyo) Japan Standard Time",
        ),
    ] {
        let html = html(election);
        assert_eq!(html.matches(summer).count(), 2, "{html}");
        assert_eq!(html.matches(winter).count(), 1, "{html}");
        assert!(
            html.contains("Copy 1 of 2") && html.contains("Copy 2 of 2"),
            "{html}"
        );
    }

    assert_eq!(
        (manifest.len(), manifest_digest(&manifest).as_str()),
        (EVENT_REFERENCE_FILE_COUNT, event_reference_digest()),
        "report files changed:\n{manifest:#?}"
    );
}

/// A template that can't be compiled, or can't be rendered with a report's
/// variables, fails the pipe before it writes a report: that of the report's
/// content and that of the page around it.
#[test]
fn a_broken_template_fails_the_pipe_and_leaves_no_report() {
    for template in ["{{#each reports}}", "{{> a_partial_nobody_registered}}"] {
        for name in ["report_content_template", "system_template"] {
            let tally = synthetic_tally(small_shape(), json!({ (name): template }));
            let error = tally.pipe.exec().expect_err(template).to_string();
            assert!(
                error.contains("Error during render_template_text"),
                "{name} {template}: {error}"
            );
            assert_eq!(manifest(&tally.reports_dir()), vec![], "{name} {template}");
        }
    }
}

/// The registered voters of an external registry, by area: an area's reports
/// have the area's own, a contest's those of its areas, and the election's
/// those of every area with a contest, each area once.
#[test]
fn reports_have_the_registered_voters_of_the_areas_they_cover() {
    // Contest 0 is in areas 0, 1 and 2, contest 1 in areas 0, 3 and 4, and
    // the area added below has no contest.
    let shape = Shape {
        contests: 2,
        areas: 5,
        areas_per_contest: 3,
        extras: true,
    };
    let mut tally = synthetic_tally(shape, json!({}));
    let areas = &mut tally.pipe.pipe_inputs.election_list[0].areas;
    areas.push(TreeNodeArea {
        id: area_id(5).to_string(),
        ..areas[0].clone()
    });
    for (area, voters) in areas
        .iter_mut()
        .zip(["10", "20", "30", "40", "500", "7000"])
    {
        area.annotations = Some(json!({ MIRU_AREA_REGISTERED_VOTERS_KEY: voters }));
    }
    tally.pipe.exec().unwrap();

    let registered = |path: PathBuf, file: &str| -> Vec<(String, String, String)> {
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(path.join(file)).unwrap()).unwrap();
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_string();
        report["reports"]
            .as_array()
            .unwrap()
            .iter()
            .map(|report| {
                (
                    text(&report["contest"]["name"]),
                    text(&report["area"]["name"]),
                    text(&report["area_annotations"]["registered_voters"]),
                )
            })
            .collect()
    };
    let row = |contest: &str, area: &str, voters: &str| {
        (contest.to_string(), area.to_string(), voters.to_string())
    };
    let reports_dir = tally.reports_dir();
    let election = election_id(0);

    // The first contest's reports are listed twice: in total and by channel.
    let contest_folder = |contest: u128, area: Option<u128>| {
        PipeInputs::build_path(
            &reports_dir,
            &election,
            Some(&contest_id(0, contest)),
            area.map(area_id).as_ref(),
        )
    };
    assert_eq!(
        registered(contest_folder(0, None), OUTPUT_JSON),
        vec![row("Contest 0000", "", "60"); 2]
    );
    assert_eq!(
        registered(contest_folder(1, None), OUTPUT_JSON),
        [row("Contest 0001", "", "550")]
    );
    let area_folder = contest_folder(0, Some(1));
    for (folder, sections) in [
        (area_folder.clone(), 2),
        (
            area_folder.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER),
            1,
        ),
        (area_folder.join(format!("{PREFIX_TALLY_SHEET}sheet-1")), 1),
    ] {
        assert_eq!(
            registered(folder, OUTPUT_JSON),
            vec![row("Contest 0000", "Area 0001", "20"); sections]
        );
    }

    // The election's own section comes first.
    assert_eq!(
        registered(
            PipeInputs::build_path(&reports_dir, &election, None, None),
            OUTPUT_JSON
        ),
        [
            row("", "", "600"),
            row("Contest 0000", "", "60"),
            row("Contest 0001", "", "550"),
        ]
    );
    assert_eq!(
        registered(
            PipeInputs::build_path_by_area(&reports_dir, &election, None, Some(&area_id(0))),
            OUTPUT_JSON
        ),
        [
            row("Contest 0000", "Area 0000", "10"),
            row("Contest 0001", "Area 0000", "10"),
        ]
    );
    assert_eq!(
        registered(
            PipeInputs::build_consolidated_report_path(&reports_dir, &election),
            OUTPUT_ALL_AREAS_JSON
        ),
        [
            row("", "", "600"),
            row("Contest 0000", "", "60"),
            row("Contest 0000", "Area 0000", "10"),
            row("Contest 0000", "Area 0001", "20"),
            row("Contest 0000", "Area 0002", "30"),
            row("Contest 0001", "", "550"),
            row("Contest 0001", "Area 0000", "10"),
            row("Contest 0001", "Area 0003", "40"),
            row("Contest 0001", "Area 0004", "500"),
        ]
    );

    // The reports the results tables are written from.
    let read: Vec<(String, String, String)> = tally.pipe.read_reports().unwrap()[0]
        .reports
        .iter()
        .map(|report| {
            let name = |name: Option<&String>| name.cloned().unwrap_or_default();
            (
                name(
                    report
                        .contest
                        .as_ref()
                        .and_then(|contest| contest.name.as_ref()),
                ),
                name(report.area.as_ref().map(|area| &area.name)),
                report.area_annotations["registered_voters"].clone(),
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            row("Contest 0000", "", "60"),
            row("Contest 0000", "Area 0000", "10"),
            row("Contest 0000", "Area 0001", "20"),
            row("Contest 0000", "Area 0002", "30"),
            row("Contest 0001", "", "550"),
            row("Contest 0001", "Area 0000", "10"),
            row("Contest 0001", "Area 0003", "40"),
            row("Contest 0001", "Area 0004", "500"),
        ]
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

/// Each folder's hash manifest names the reports in it, so an event with a
/// signed configuration gets one per contest and election, and none for the
/// areas, whose reports are left out.
#[test]
fn without_area_reports_no_area_manifest_is_written() {
    let run = |policy: &str| {
        let mut config = event_config();
        config["tally_reports_policy"] = json!(policy);
        let event = synthetic_event(&event_shapes(), config);
        event.pipe.exec().unwrap();
        manifest(&event.reports_dir())
    };
    let without_areas = run("no-area-reports");
    let expected: Vec<(String, String)> = run("all")
        .into_iter()
        .filter(|(path, _)| !is_area_report(path))
        .collect();
    assert_eq!(without_areas, expected);

    let report_manifests = without_areas
        .iter()
        .filter(|(path, _)| path.ends_with(REPORT_MANIFEST_NAME))
        .count();
    let contest_and_election_folders: u128 =
        event_shapes().iter().map(|shape| shape.contests + 1).sum();
    assert_eq!(report_manifests as u128, contest_and_election_folders);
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
