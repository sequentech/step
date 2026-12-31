// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Equivalence and scaling tests for the per-election lookups (area tree,
//! ballot styles) used by DecodeMCBallots, DoTally and MarkWinners.
//!
//! The equivalence test runs those pipes on a synthetic election: an area tree
//! four levels deep where parents and leaves both have contests, some inherited
//! down the tree and some not, ballot styles duplicated per area with weights
//! and tally operations that differ between the duplicates, and a handful of
//! ballots. It compares a digest of every output file with a manifest written
//! by the code from before the lookups were indexed, so the outputs are proven
//! byte for byte identical. Set `VELVET_WRITE_LOOKUP_MANIFEST=1` to rewrite the
//! manifest (only when an output change is intended).

use crate::cli::state::State;
use crate::cli::CliRun;
use crate::config::{self, Config};
use crate::fixtures::contests::get_contest_1;
use crate::pipes::decode_ballots::decode_mcballots;
use crate::pipes::pipe_inputs::{AreaConfig, ElectionConfig, BALLOTS_FILE};
use crate::pipes::pipe_name::{PipeName, PipeNameOutputDir};
use anyhow::Result;
use sequent_core::ballot::{
    AreaAnnotations, BallotStyle, Contest, ElectionPresentation, PublicKeyConfig,
};
use sequent_core::ballot_codec::multi_ballot::{BallotChoices, ContestChoice, ContestChoices};
use sequent_core::services::area_tree::TreeNodeArea;
use sequent_core::types::ceremonies::CountingAlgType;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;
use walkdir::WalkDir;

const KIND_TENANT: u64 = 1;
const KIND_EVENT: u64 = 2;
const KIND_ELECTION: u64 = 3;
const KIND_AREA: u64 = 4;
const KIND_CONTEST: u64 = 5;
const KIND_STYLE: u64 = 6;

const MANIFEST_PATH: &str = "src/pipes/do_tally/test_data/lookup_equivalence_manifest.txt";

fn fixed_uuid(kind: u64, election: u64, n: u64) -> Uuid {
    Uuid::from_u64_pair(kind << 32 | election, n)
}

struct SyntheticArea {
    id: Uuid,
    parent: Option<usize>,
    level: usize,
}

/// How a contest is linked to areas: at `areas`, and, when `inherited`, at
/// every descendant of them too.
struct ContestLink {
    areas: Vec<usize>,
    inherited: bool,
}

struct SyntheticElection {
    number: u64,
    /// Number of children of each node, per level; the first entry is the
    /// number of roots.
    fanout: Vec<usize>,
    contests: Box<dyn Fn(&[SyntheticArea]) -> Vec<ContestLink>>,
    /// Ballots cast in the area with this index.
    ballots_per_area: Box<dyn Fn(usize) -> usize>,
    /// Ballot styles written per area-contest (duplicates per area) or one per
    /// area.
    style_per_area_contest: bool,
    with_annotations: bool,
}

fn build_tree(fanout: &[usize], election: u64) -> Vec<SyntheticArea> {
    let mut areas: Vec<SyntheticArea> = vec![];
    let mut previous_level: Vec<Option<usize>> = vec![None];
    for (level, children) in fanout.iter().enumerate() {
        let mut this_level = vec![];
        for parent in &previous_level {
            for _ in 0..*children {
                let index = areas.len();
                areas.push(SyntheticArea {
                    id: fixed_uuid(KIND_AREA, election, index as u64),
                    parent: *parent,
                    level,
                });
                this_level.push(Some(index));
            }
        }
        previous_level = this_level;
    }
    areas
}

fn descendants_inclusive(areas: &[SyntheticArea], root: usize) -> Vec<usize> {
    let mut children: Vec<Vec<usize>> = vec![vec![]; areas.len()];
    for (index, area) in areas.iter().enumerate() {
        if let Some(parent) = area.parent {
            children[parent].push(index);
        }
    }
    let mut result = vec![root];
    let mut cursor = 0;
    while cursor < result.len() {
        let current = result[cursor];
        result.extend(children[current].iter().copied());
        cursor += 1;
    }
    result
}

/// The order areas are listed in the election config: a fixed permutation, so
/// that children are not listed in creation order.
fn scrambled_order(len: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by_key(|index| {
        (
            (*index as u64).wrapping_mul(2_654_435_761) % 1_000_003,
            *index,
        )
    });
    order
}

fn annotations_for(area_index: usize, duplicate: usize) -> Option<AreaAnnotations> {
    if area_index % 5 == 0 {
        return None;
    }
    let operation = match (area_index + duplicate) % 4 {
        0 => None,
        1 => Some("process-ballots-all"),
        2 => Some("skip-candidate-results"),
        _ => Some("process-ballots-all"),
    };
    let mut value = serde_json::json!({});
    if (area_index + duplicate) % 3 != 0 {
        value["weight"] = serde_json::json!(1 + (area_index + 7 * duplicate) % 4);
    }
    if let Some(operation) = operation {
        value["tally_operation"] = serde_json::json!(operation);
    }
    Some(serde_json::from_value(value).expect("area annotations"))
}

fn contest_for(
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    election: u64,
    number: u64,
) -> Contest {
    let mut contest = get_contest_1(tenant_id, election_event_id, election_id);
    contest.id = fixed_uuid(KIND_CONTEST, election, number).to_string();
    contest.name = Some(format!("Contest {election}-{number}"));
    if number % 2 == 1 {
        contest.winning_candidates_num = 2;
        contest.max_votes = 2;
    }
    for candidate in contest.candidates.iter_mut() {
        candidate.contest_id = contest.id.clone();
    }
    contest
}

fn ballot_style(
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    style_number: u64,
    election: u64,
    area_id: &Uuid,
    contests: Vec<Contest>,
    area_annotations: Option<AreaAnnotations>,
) -> BallotStyle {
    BallotStyle {
        id: fixed_uuid(KIND_STYLE, election, style_number).to_string(),
        tenant_id: tenant_id.to_string(),
        election_event_id: election_event_id.to_string(),
        election_id: election_id.to_string(),
        num_allowed_revotes: Some(1),
        description: None,
        public_key: Some(PublicKeyConfig {
            public_key: "ajR/I9RqyOwbpsVRucSNOgXVLCvLpfQxCgPoXGQ2RF4".into(),
            is_demo: false,
        }),
        area_id: area_id.to_string(),
        area_presentation: None,
        contests,
        election_event_annotations: Default::default(),
        election_annotations: Default::default(),
        election_event_presentation: None,
        election_presentation: None,
        election_dates: None,
        area_annotations,
        multi_contest_encoding_mode: None,
    }
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string(value)?)?;
    Ok(())
}

/// Writes the configs and ballots of `elections` under `input_dir`.
fn write_input(input_dir: &Path, elections: &[SyntheticElection]) -> Result<()> {
    let configs_dir = input_dir.join("default").join("configs");
    let ballots_dir = input_dir.join("default").join("ballots");
    let tenant_id = fixed_uuid(KIND_TENANT, 0, 0);
    let election_event_id = fixed_uuid(KIND_EVENT, 0, 0);

    for spec in elections {
        let election_id = fixed_uuid(KIND_ELECTION, spec.number, 0);
        let areas = build_tree(&spec.fanout, spec.number);
        let links = (spec.contests)(&areas);
        let contests: Vec<Contest> = (0..links.len())
            .map(|number| {
                contest_for(
                    &tenant_id,
                    &election_event_id,
                    &election_id,
                    spec.number,
                    number as u64,
                )
            })
            .collect();

        // contests of each area, in contest order
        let mut area_contests: Vec<Vec<usize>> = vec![vec![]; areas.len()];
        for (contest_index, link) in links.iter().enumerate() {
            let mut members = BTreeSet::new();
            for area in &link.areas {
                if link.inherited {
                    members.extend(descendants_inclusive(&areas, *area));
                } else {
                    members.insert(*area);
                }
            }
            for member in members {
                area_contests[member].push(contest_index);
            }
        }

        let election_dir = configs_dir.join(format!("election__{election_id}"));
        let mut ballot_styles = vec![];
        let mut style_number = 0u64;
        for (area_index, contest_indexes) in area_contests.iter().enumerate() {
            let area = &areas[area_index];
            let duplicates = if spec.style_per_area_contest {
                contest_indexes.len()
            } else {
                contest_indexes.len().min(1)
            };
            let mut area_contest_list: Vec<Contest> = contest_indexes
                .iter()
                .map(|index| contests[*index].clone())
                .collect();
            area_contest_list.sort_by_key(|contest| contest.id.clone());
            for duplicate in 0..duplicates {
                let style_contests = if spec.style_per_area_contest {
                    vec![contests[contest_indexes[duplicate]].clone()]
                } else {
                    vec![]
                };
                ballot_styles.push(ballot_style(
                    &tenant_id,
                    &election_event_id,
                    &election_id,
                    style_number,
                    spec.number,
                    &area.id,
                    style_contests,
                    if spec.with_annotations {
                        annotations_for(area_index, duplicate)
                    } else {
                        None
                    },
                ));
                style_number += 1;
            }

            for contest_index in contest_indexes {
                let contest = &contests[*contest_index];
                let area_config = AreaConfig {
                    id: area.id,
                    name: format!("Area {area_index}"),
                    tenant_id,
                    election_event_id,
                    election_id,
                    census: 10 + area_index as u64,
                    parent_id: area.parent.map(|parent| areas[parent].id),
                    auditable_votes: (area_index % 2) as u64,
                    votes_by_channel: None,
                };
                write_json(
                    &election_dir
                        .join(format!("contest__{}", contest.id))
                        .join(format!("area__{}", area.id))
                        .join("area-config.json"),
                    &area_config,
                )?;
            }

            let ballots = (spec.ballots_per_area)(area_index);
            if ballots == 0 || contest_indexes.is_empty() {
                continue;
            }
            let style = ballot_style(
                &tenant_id,
                &election_event_id,
                &election_id,
                u64::MAX,
                spec.number,
                &area.id,
                area_contest_list.clone(),
                None,
            );
            let mut lines = vec![];
            for ballot in 0..ballots {
                let choices = area_contest_list
                    .iter()
                    .enumerate()
                    .map(|(position, contest)| {
                        let selected = if (ballot + position) % 5 == 3 {
                            vec![]
                        } else {
                            let candidate = (ballot * 3 + area_index + position) % 5;
                            vec![ContestChoice::new(
                                contest.candidates[candidate].id.clone(),
                                0,
                            )]
                        };
                        ContestChoices::new(
                            contest.id.clone(),
                            selected,
                            (ballot + area_index) % 7 == 6,
                        )
                    })
                    .collect();
                let encoded =
                    BallotChoices::new(false, false, choices, CountingAlgType::PluralityAtLarge)
                        .encode_to_bigint(&style)
                        .map_err(|error| anyhow::anyhow!("encode ballot: {error}"))?;
                lines.push(encoded.to_string());
            }
            let area_ballots_dir = ballots_dir
                .join(format!("election__{election_id}"))
                .join(format!("area__{}", area.id));
            fs::create_dir_all(&area_ballots_dir)?;
            fs::write(area_ballots_dir.join(BALLOTS_FILE), lines.join("\n") + "\n")?;
        }

        for contest in &contests {
            write_json(
                &election_dir
                    .join(format!("contest__{}", contest.id))
                    .join("contest-config.json"),
                contest,
            )?;
        }

        let order = scrambled_order(areas.len());
        let election = ElectionConfig {
            id: election_id,
            name: format!("Election {}", spec.number),
            alias: format!("Election {}", spec.number),
            description: "".into(),
            annotations: Default::default(),
            election_event_annotations: Default::default(),
            tenant_id,
            election_event_id,
            census: 0,
            total_votes: 0,
            ballot_styles: ballot_styles.into(),
            areas: order
                .iter()
                .map(|index| {
                    let area = &areas[*index];
                    TreeNodeArea {
                        id: area.id.to_string(),
                        tenant_id: tenant_id.to_string(),
                        annotations: None,
                        election_event_id: election_event_id.to_string(),
                        parent_id: area.parent.map(|parent| areas[parent].id.to_string()),
                    }
                })
                .collect(),
            dates: None,
            presentation: Some(ElectionPresentation::default()),
        };
        write_json(&election_dir.join("election-config.json"), &election)?;
    }
    Ok(())
}

fn pipeline_config() -> Config {
    let pipe = |id: &str, pipe: PipeName| config::PipeConfig {
        id: id.to_string(),
        pipe,
        config: Some(serde_json::Value::Null),
    };
    let mut stages_def = HashMap::new();
    stages_def.insert(
        "main".to_string(),
        config::Stage {
            pipeline: vec![
                pipe("decode-multi-ballots", PipeName::DecodeMCBallots),
                pipe("do-tally", PipeName::DoTally),
                pipe("mark-winners", PipeName::MarkWinners),
            ],
        },
    );
    Config {
        version: "0.0.0".to_string(),
        stages: config::Stages {
            order: vec!["main".to_string()],
            stages_def,
        },
    }
}

/// Runs DecodeMCBallots, DoTally and MarkWinners and returns how long each
/// took.
fn run_pipeline(root: &Path) -> Result<Vec<(&'static str, Duration)>> {
    let config_path = root.join("velvet-config.json");
    write_json(&config_path, &pipeline_config())?;
    let cli = CliRun {
        stage: "main".to_string(),
        pipe_id: "decode-multi-ballots".to_string(),
        config: config_path,
        input_dir: root.join("input-dir"),
        output_dir: root.join("output-dir"),
    };
    let config = cli.validate()?;
    let mut state = State::new(&cli, &config)?;
    let mut timings = vec![];
    for name in ["DecodeMCBallots", "DoTally", "MarkWinners"] {
        let start = Instant::now();
        state.exec_next()?;
        timings.push((name, start.elapsed()));
    }
    Ok(timings)
}

/// 64-bit FNV-1a: a stable digest, enough to tell two outputs apart.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ *byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The bytes of an output file as compared with the manifest.
///
/// Decoded ballots, of one or several contests, hold invalid-vote messages
/// whose parameters are a hash map, so they are compared with their keys
/// sorted; every other file byte for byte.
fn comparable_bytes(path: &Path) -> Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let mc_ballots_stem = decode_mcballots::OUTPUT_DECODED_BALLOTS_FILE.trim_end_matches(".json");
    let contest_ballots_stem =
        decode_mcballots::OUTPUT_DECODED_CONTEST_BALLOTS_FILE.trim_end_matches(".json");

    if name.starts_with(mc_ballots_stem) || name.starts_with(contest_ballots_stem) {
        let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
        value.sort_all_objects();
        Ok(serde_json::to_vec(&value)?)
    } else {
        Ok(bytes)
    }
}

/// One line per output file: its path, size and digest.
fn output_manifest(output_dir: &Path) -> Result<Vec<String>> {
    let mut lines = vec![];
    for entry in WalkDir::new(output_dir).sort_by_file_name() {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let bytes = comparable_bytes(entry.path())?;
        let relative = entry.path().strip_prefix(output_dir)?;
        lines.push(format!(
            "{} {} {:016x}",
            relative.display(),
            bytes.len(),
            fnv1a(&bytes)
        ));
    }
    Ok(lines)
}

fn equivalence_elections() -> Vec<SyntheticElection> {
    vec![
        SyntheticElection {
            number: 1,
            // 2 roots, 4 districts, 8 sections, 24 leaves
            fanout: vec![2, 2, 2, 3],
            contests: Box::new(|areas| {
                let level = |wanted: usize| -> Vec<usize> {
                    areas
                        .iter()
                        .enumerate()
                        .filter(|(_, area)| area.level == wanted)
                        .map(|(index, _)| index)
                        .collect()
                };
                let roots = level(0);
                let leaves = level(3);
                vec![
                    // linked at a root, inherited by its whole subtree
                    ContestLink {
                        areas: vec![roots[0]],
                        inherited: true,
                    },
                    // linked at every district, inherited
                    ContestLink {
                        areas: level(1),
                        inherited: true,
                    },
                    // linked at the other root and its sections only: the
                    // root's districts and leaves are not part of it
                    ContestLink {
                        areas: std::iter::once(roots[1])
                            .chain(level(2).into_iter().filter(|index| {
                                descendants_inclusive(areas, roots[1]).contains(index)
                            }))
                            .collect(),
                        inherited: false,
                    },
                    // every other leaf
                    ContestLink {
                        areas: leaves.iter().step_by(2).copied().collect(),
                        inherited: false,
                    },
                    // a section and its leaves
                    ContestLink {
                        areas: vec![level(2)[1]],
                        inherited: true,
                    },
                ]
            }),
            ballots_per_area: Box::new(|area| if area % 3 == 2 { 0 } else { 2 + area % 4 }),
            style_per_area_contest: true,
            with_annotations: true,
        },
        SyntheticElection {
            number: 2,
            fanout: vec![1, 2, 3],
            contests: Box::new(|_| {
                vec![ContestLink {
                    areas: vec![0],
                    inherited: true,
                }]
            }),
            ballots_per_area: Box::new(|area| 1 + area % 3),
            style_per_area_contest: false,
            with_annotations: true,
        },
    ]
}

#[test]
fn indexed_lookups_keep_every_output_file_identical() -> Result<()> {
    let root = tempfile::tempdir()?;
    write_input(&root.path().join("input-dir"), &equivalence_elections())?;
    run_pipeline(root.path())?;
    let manifest = output_manifest(&root.path().join("output-dir"))?;
    assert!(
        manifest.iter().any(|line| line.contains("/aggregate/")),
        "the synthetic election must produce parent aggregates"
    );

    let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(MANIFEST_PATH);
    if std::env::var("VELVET_WRITE_LOOKUP_MANIFEST").as_deref() == Ok("1") {
        fs::create_dir_all(manifest_path.parent().unwrap())?;
        fs::write(&manifest_path, manifest.join("\n") + "\n")?;
        return Ok(());
    }

    let expected: Vec<String> = fs::read_to_string(&manifest_path)?
        .lines()
        .map(str::to_string)
        .collect();
    let differing: Vec<String> = expected
        .iter()
        .filter(|line| !manifest.contains(line))
        .map(|line| format!("expected: {line}"))
        .chain(
            manifest
                .iter()
                .filter(|line| !expected.contains(line))
                .map(|line| format!("actual:   {line}")),
        )
        .collect();
    assert!(
        differing.is_empty(),
        "{} output files differ from the manifest:\n{}",
        differing.len(),
        differing.join("\n")
    );
    Ok(())
}

/// The files under `dir`, by path relative to it.
fn files_under(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = vec![];
    for entry in WalkDir::new(dir).sort_by_file_name() {
        let entry = entry?;
        if entry.file_type().is_file() {
            files.push((
                entry.path().strip_prefix(dir)?.to_path_buf(),
                fs::read(entry.path())?,
            ));
        }
    }
    Ok(files)
}

/// The serial numbers of the multi-contest ballots, by file.
fn serial_numbers(output_dir: &Path) -> Result<Vec<(PathBuf, Vec<serde_json::Value>)>> {
    let stem = decode_mcballots::OUTPUT_DECODED_BALLOTS_FILE.trim_end_matches(".json");
    files_under(&output_dir.join(PipeNameOutputDir::DecodeMCBallots.as_ref()))?
        .into_iter()
        .filter(|(path, _)| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(stem))
        })
        .map(|(path, bytes)| {
            let ballots: Vec<serde_json::Value> = serde_json::from_slice(&bytes)?;
            let serials = ballots
                .iter()
                .map(|ballot| ballot["serial_number"].clone())
                .collect();
            Ok((path, serials))
        })
        .collect()
}

#[test]
fn tallying_the_same_input_again_writes_the_same_bytes() -> Result<()> {
    let runs = (0..2)
        .map(|_| {
            let root = tempfile::tempdir()?;
            write_input(&root.path().join("input-dir"), &equivalence_elections())?;
            run_pipeline(root.path())?;
            Ok(root)
        })
        .collect::<Result<Vec<_>>>()?;
    let outputs = runs
        .iter()
        .map(|root| root.path().join("output-dir"))
        .collect::<Vec<_>>();

    for pipe in [PipeNameOutputDir::DoTally, PipeNameOutputDir::MarkWinners] {
        let first = files_under(&outputs[0].join(pipe.as_ref()))?;
        let second = files_under(&outputs[1].join(pipe.as_ref()))?;
        assert!(!first.is_empty());
        assert_eq!(
            first.iter().map(|(path, _)| path).collect::<Vec<_>>(),
            second.iter().map(|(path, _)| path).collect::<Vec<_>>()
        );
        let differing = first
            .iter()
            .zip(&second)
            .filter(|((_, left), (_, right))| left != right)
            .map(|((path, _), _)| path.display().to_string())
            .collect::<Vec<_>>();
        assert!(
            differing.is_empty(),
            "{} files differ between two runs:\n{}",
            differing.len(),
            differing.join("\n")
        );
    }
    assert_eq!(serial_numbers(&outputs[0])?, serial_numbers(&outputs[1])?);
    Ok(())
}

/// About 20,000 areas in a four-level tree, mostly three contests per area
/// (linked at the top three levels and inherited), one ballot style per
/// area-contest and no ballots.
fn scaling_election() -> SyntheticElection {
    SyntheticElection {
        number: 9,
        fanout: vec![4, 10, 10, 50],
        contests: Box::new(|areas| {
            areas
                .iter()
                .enumerate()
                .filter(|(_, area)| area.level < 3)
                .map(|(index, _)| ContestLink {
                    areas: vec![index],
                    inherited: true,
                })
                .collect()
        }),
        ballots_per_area: Box::new(|_| 0),
        style_per_area_contest: true,
        with_annotations: true,
    }
}

// Slow (about a minute and a half), so left out of the default suite. Run it
// with: cd packages/velvet && cargo test --lib tally_of_a_large_area_tree_scales -- --ignored --nocapture
#[test]
#[ignore = "slow scaling test; run with --ignored"]
fn tally_of_a_large_area_tree_scales() -> Result<()> {
    let root = tempfile::tempdir()?;
    let start = Instant::now();
    write_input(&root.path().join("input-dir"), &[scaling_election()])?;
    let setup = start.elapsed();
    let timings = run_pipeline(root.path())?;
    println!("scaling test: input written in {setup:?}, pipes {timings:?}");

    // Before the lookups were indexed DoTally walked the area tree and the
    // ballot styles once per area-contest and per descendant: many minutes
    // for this election. Indexed, it is linear and takes seconds; the bound is
    // generous so that a slow machine does not fail it.
    for (name, elapsed) in timings {
        assert!(
            elapsed < Duration::from_secs(120),
            "{name} took {elapsed:?} for about 60,000 area-contests"
        );
    }
    Ok(())
}
