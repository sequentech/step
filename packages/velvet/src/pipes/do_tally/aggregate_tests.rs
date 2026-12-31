// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Equivalence and read-count tests for the aggregates of parent areas and of
//! contests.
//!
//! The reference below counts a parent area's aggregate from the ballots of
//! every area below it, reading each area again for each of its ancestors. The
//! tests compare it with what DoTally writes for every parent area of a
//! synthetic election: three levels of areas, weighted areas, blank, invalid
//! and declined ballots, votes by channel in every area or in all but one,
//! tally sheets, tally operations set per area, an area with ballots that is
//! not part of the contest, and both counting algorithms.

use super::*;
use crate::cli::state::Stage;
use crate::cli::CliRun;
use crate::config::PipeConfig;
use crate::pipes::do_tally::tally::read_log;
use crate::pipes::pipe_inputs::{InputContestConfig, InputElectionConfig};
use crate::pipes::pipe_name::PipeName;
use sequent_core::ballot::{AreaAnnotations, CandidatePresentation, VotingStatusChannel};
use sequent_core::plaintext::{
    DecodedVoteChoice, DecodedVoteContest, InvalidPlaintextError, InvalidPlaintextErrorType,
};
use sequent_core::services::area_tree::TreeNodeArea;
use sequent_core::types::ceremonies::CountingAlgType;
use sequent_core::types::hasura::core::TallySheet;
use sequent_core::types::participation::{ParticipationChannel, VotesByChannel};
use sequent_core::types::tally_sheets::{
    AreaContestResults, CandidateResults, InvalidVotes as SheetInvalidVotes, TallySheetStatus,
};
use std::collections::BTreeMap;
use tempfile::TempDir;

const KIND_ELECTION: u64 = 1;
const KIND_AREA: u64 = 2;
const KIND_CONTEST: u64 = 3;
const KIND_CANDIDATE: u64 = 4;

fn fixed_uuid(kind: u64, n: u64) -> Uuid {
    Uuid::from_u64_pair(kind << 32 | 7, n)
}

/// Areas of a tree, each with its parent, in creation order (parents first).
fn build_tree(fanout: &[usize]) -> Vec<(Uuid, Option<usize>)> {
    let mut areas: Vec<(Uuid, Option<usize>)> = vec![];
    let mut previous: Vec<Option<usize>> = vec![None];
    for children in fanout {
        let mut current = vec![];
        for parent in &previous {
            for _ in 0..*children {
                let index = areas.len();
                areas.push((fixed_uuid(KIND_AREA, index as u64), *parent));
                current.push(Some(index));
            }
        }
        previous = current;
    }
    areas
}

fn level_of(areas: &[(Uuid, Option<usize>)], index: usize) -> usize {
    let mut level = 0;
    let mut current = areas[index].1;
    while let Some(parent) = current {
        level += 1;
        current = areas[parent].1;
    }
    level
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plurality,
    PluralityTwoMarksWithBlank,
    InstantRunoff,
    Acclaimed,
}

/// The areas of a contest that count their ballots by channel.
#[derive(Clone, Copy)]
enum ChannelCounts {
    None,
    EveryArea,
    /// Every area but the one with this index.
    EveryAreaBut(usize),
}

impl ChannelCounts {
    /// An area's votes by channel, which add up to `participation`.
    fn of_area(self, area: usize, participation: u64) -> Option<VotesByChannel> {
        match self {
            ChannelCounts::None => None,
            ChannelCounts::EveryAreaBut(missing) if missing == area => None,
            ChannelCounts::EveryArea | ChannelCounts::EveryAreaBut(_) => {
                let kiosk = participation / (2 + area as u64 % 2);
                Some(VotesByChannel::from([
                    (
                        ParticipationChannel::CastVote(VotingStatusChannel::ONLINE),
                        participation - kiosk,
                    ),
                    (
                        ParticipationChannel::CastVote(VotingStatusChannel::KIOSK),
                        kiosk,
                    ),
                ]))
            }
        }
    }
}

struct ContestSpec {
    kind: Kind,
    /// Indexes of the areas the contest is linked to.
    areas: Vec<usize>,
    channels: ChannelCounts,
}

fn contest(number: u64, kind: Kind, election_id: &Uuid) -> Contest {
    let id = fixed_uuid(KIND_CONTEST, number);
    let mut candidates: Vec<Candidate> = (0..4)
        .map(|candidate| Candidate {
            id: fixed_uuid(KIND_CANDIDATE, number * 100 + candidate).to_string(),
            contest_id: id.to_string(),
            election_id: election_id.to_string(),
            // Two candidates share a name, as tied candidates may.
            name: Some(format!("Candidate {}", candidate.min(2))),
            ..Candidate::default()
        })
        .collect();
    if kind == Kind::PluralityTwoMarksWithBlank {
        candidates.push(Candidate {
            id: fixed_uuid(KIND_CANDIDATE, number * 100 + 99).to_string(),
            contest_id: id.to_string(),
            election_id: election_id.to_string(),
            name: Some("Blank".to_string()),
            presentation: Some(CandidatePresentation {
                is_explicit_blank: Some(true),
                ..CandidatePresentation::default()
            }),
            ..Candidate::default()
        });
    }
    Contest {
        id: id.to_string(),
        election_id: election_id.to_string(),
        name: Some(format!("Contest {number}")),
        max_votes: if kind == Kind::PluralityTwoMarksWithBlank {
            2
        } else {
            3
        },
        min_votes: 0,
        winning_candidates_num: 2,
        counting_algorithm: Some(match kind {
            Kind::InstantRunoff => CountingAlgType::InstantRunoff,
            _ => CountingAlgType::PluralityAtLarge,
        }),
        is_acclaimed: (kind == Kind::Acclaimed).then_some(true),
        candidates,
        ..Contest::default()
    }
}

fn choice(id: &str, selected: i64) -> DecodedVoteChoice {
    DecodedVoteChoice {
        id: id.to_string(),
        selected,
        write_in_text: None,
    }
}

/// A mix of valid, blank, invalid and declined ballots, different per area.
fn ballots(contest: &Contest, kind: Kind, area: usize, count: usize) -> Vec<DecodedVoteContest> {
    let regular: Vec<&Candidate> = contest
        .candidates
        .iter()
        .filter(|candidate| !candidate.is_explicit_blank())
        .collect();
    let blank_candidate = contest
        .candidates
        .iter()
        .find(|candidate| candidate.is_explicit_blank());
    (0..count)
        .map(|ballot| {
            let mut vote = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                is_decline_to_vote: false,
                is_blank_ballot: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: contest
                    .candidates
                    .iter()
                    .map(|candidate| choice(&candidate.id, -1))
                    .collect(),
            };
            let select = |vote: &mut DecodedVoteContest, id: &str, selected: i64| {
                for choice in vote.choices.iter_mut() {
                    if choice.id == id {
                        choice.selected = selected;
                    }
                }
            };
            match (area * 7 + ballot) % 10 {
                0..=4 => {
                    let first = (area + ballot) % regular.len();
                    match kind {
                        Kind::InstantRunoff => {
                            // Ranks of one to three candidates.
                            for rank in 0..=(ballot % 3) {
                                let candidate =
                                    regular[(first + rank * (1 + area % 3)) % regular.len()];
                                if vote
                                    .choices
                                    .iter()
                                    .any(|c| c.id == candidate.id && c.selected >= 0)
                                {
                                    break;
                                }
                                select(&mut vote, &candidate.id, rank as i64);
                            }
                        }
                        _ => {
                            select(&mut vote, &regular[first].id, 0);
                            if kind == Kind::PluralityTwoMarksWithBlank && ballot % 2 == 1 {
                                select(&mut vote, &regular[(first + 1) % regular.len()].id, 0);
                            }
                        }
                    }
                }
                5 => {}
                6 => vote.is_explicit_invalid = true,
                7 => {
                    vote.invalid_errors = vec![InvalidPlaintextError {
                        error_type: InvalidPlaintextErrorType::Implicit,
                        candidate_id: None,
                        message: Some("errors.implicit.overVote".to_string()),
                        message_map: HashMap::new(),
                    }];
                    select(&mut vote, &regular[0].id, 0);
                }
                8 => vote.is_decline_to_vote = true,
                _ => match blank_candidate {
                    Some(blank) => select(&mut vote, &blank.id, 0),
                    None => vote.is_blank_ballot = true,
                },
            }
            vote
        })
        .collect()
}

fn tally_sheet(contest: &Contest, area_id: &Uuid, number: u64) -> TallySheet {
    let regular: Vec<&Candidate> = contest
        .candidates
        .iter()
        .filter(|candidate| !candidate.is_explicit_blank())
        .collect();
    let candidate_results: HashMap<String, CandidateResults> = regular
        .iter()
        .take(2)
        .enumerate()
        .map(|(index, candidate)| {
            (
                candidate.id.clone(),
                CandidateResults {
                    candidate_id: candidate.id.clone(),
                    total_votes: Some(3 - 2 * index as u64 + number),
                },
            )
        })
        .collect();
    let valid = 4 + number + 1;
    TallySheet {
        id: format!("sheet-{number}"),
        tenant_id: "tenant".to_string(),
        election_event_id: "event".to_string(),
        election_id: contest.election_id.clone(),
        contest_id: contest.id.clone(),
        area_id: area_id.to_string(),
        created_at: None,
        last_updated_at: None,
        labels: None,
        annotations: None,
        reviewed_at: None,
        reviewed_by_user_id: None,
        content: Some(AreaContestResults {
            area_id: area_id.to_string(),
            contest_id: contest.id.clone(),
            total_votes: Some(valid + 1),
            total_valid_votes: Some(valid),
            invalid_votes: Some(SheetInvalidVotes {
                total_invalid: Some(1),
                implicit_invalid: Some(1),
                explicit_invalid: Some(0),
            }),
            total_blank_votes: Some(1),
            blank_ballots: None,
            census: Some(20),
            candidate_results,
            annotations: None,
        }),
        channel: None,
        deleted_at: None,
        created_by_user_id: "user".to_string(),
        status: TallySheetStatus::APPROVED,
        version: 1,
        import_id: None,
    }
}

fn write_value<T: serde::Serialize>(path: &Path, value: &T) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create dir");
    fs::write(path, serde_json::to_vec(value).expect("serialize")).expect("write");
}

struct Fixture {
    _root: TempDir,
    do_tally: DoTally,
    /// Every decoded ballots file written.
    ballot_files: Vec<PathBuf>,
}

impl Fixture {
    fn tally_dir(&self) -> PathBuf {
        self.do_tally
            .pipe_inputs
            .cli
            .output_dir
            .join(PipeNameOutputDir::DoTally.as_ref())
    }
}

/// An election over the tree `fanout` with the contests `specs`. Areas hold
/// `ballots_per_area(area)` ballots; `annotations(area)` sets an area's
/// weight and tally operation; `extra` writes anything else.
fn build_fixture(
    fanout: &[usize],
    specs: &[ContestSpec],
    ballots_per_area: impl Fn(usize) -> usize,
    annotations: impl Fn(usize) -> Option<serde_json::Value>,
    extra: impl Fn(&Path, &Path, &Uuid, &[Contest], &[(Uuid, Option<usize>)]) -> Vec<PathBuf>,
) -> Fixture {
    let root = tempfile::tempdir().expect("temporary directory");
    let input_dir = root.path().join("input");
    let output_dir = root.path().join("output");
    let election_id = fixed_uuid(KIND_ELECTION, 0);
    let areas = build_tree(fanout);
    let contests: Vec<Contest> = specs
        .iter()
        .enumerate()
        .map(|(number, spec)| contest(number as u64, spec.kind, &election_id))
        .collect();
    let decoded_root = output_dir.join(PipeNameOutputDir::DecodeBallots.as_ref());
    let sheets_root = input_dir.join(crate::pipes::pipe_inputs::DEFAULT_DIR_TALLY_SHEETS);

    let mut ballot_files = vec![];
    let mut contest_list = vec![];
    for (spec, contest) in specs.iter().zip(&contests) {
        let contest_id = Uuid::parse_str(&contest.id).expect("contest id");
        let mut area_list = vec![];
        for area in &spec.areas {
            let (area_id, parent) = areas[*area];
            let count = ballots_per_area(*area);
            let auditable_votes = (*area % 3) as u64;
            let area_config = crate::pipes::pipe_inputs::AreaConfig {
                id: area_id,
                name: format!("Area {area}"),
                tenant_id: Uuid::nil(),
                election_event_id: Uuid::nil(),
                election_id,
                census: 40 + *area as u64,
                parent_id: parent.map(|parent| areas[parent].0),
                auditable_votes,
                votes_by_channel: spec.channels.of_area(*area, count as u64 + auditable_votes),
            };
            area_list.push(InputAreaConfig {
                id: area_id,
                election_id,
                contest_id,
                census: area_config.census,
                auditable_votes: area_config.auditable_votes,
                path: PathBuf::new(),
                area: area_config,
            });
            if count > 0 && spec.kind != Kind::Acclaimed {
                let path = PipeInputs::build_path(
                    &decoded_root,
                    &election_id,
                    Some(&contest_id),
                    Some(&area_id),
                )
                .join(OUTPUT_DECODED_BALLOTS_FILE);
                write_value(&path, &ballots(contest, spec.kind, *area, count));
                ballot_files.push(path);
            }
        }
        contest_list.push(InputContestConfig {
            id: contest_id,
            election_id,
            contest: contest.clone(),
            area_list,
            path: PathBuf::new(),
        });
    }
    ballot_files.extend(extra(
        &decoded_root,
        &sheets_root,
        &election_id,
        &contests,
        &areas,
    ));

    let ballot_styles = areas
        .iter()
        .enumerate()
        .map(|(index, (area_id, _))| {
            let area_annotations: Option<AreaAnnotations> = annotations(index)
                .map(|value| serde_json::from_value(value).expect("area annotations"));
            serde_json::from_value::<BallotStyle>(serde_json::json!({
                "id": Uuid::from_u64_pair(99, index as u64).to_string(),
                "tenant_id": Uuid::nil().to_string(),
                "election_event_id": Uuid::nil().to_string(),
                "election_id": election_id.to_string(),
                "area_id": area_id.to_string(),
                "contests": [],
                "election_event_annotations": {},
                "election_annotations": {},
            }))
            .map(|mut style| {
                style.area_annotations = area_annotations;
                style
            })
            .expect("ballot style")
        })
        .collect();

    let election = InputElectionConfig {
        id: election_id,
        name: "Election".to_string(),
        alias: "Election".to_string(),
        description: String::new(),
        dates: None,
        annotations: HashMap::new(),
        election_event_annotations: HashMap::new(),
        ballot_styles,
        contest_list,
        path: PathBuf::new(),
        census: 0,
        total_votes: 0,
        areas: areas
            .iter()
            .map(|(id, parent)| TreeNodeArea {
                id: id.to_string(),
                tenant_id: Uuid::nil().to_string(),
                annotations: None,
                election_event_id: Uuid::nil().to_string(),
                parent_id: parent.map(|parent| areas[parent].0.to_string()),
            })
            .collect(),
        presentation: None,
    };

    let pipe_inputs = PipeInputs {
        cli: CliRun {
            stage: "main".to_string(),
            pipe_id: "do-tally".to_string(),
            config: PathBuf::new(),
            input_dir: input_dir.clone(),
            output_dir,
        },
        root_path_config: PathBuf::new(),
        root_path_ballots: PathBuf::new(),
        root_path_tally_sheets: sheets_root,
        root_path_database: PathBuf::new(),
        stage: Stage {
            name: "main".to_string(),
            pipeline: vec![PipeConfig {
                id: "do-tally".to_string(),
                pipe: PipeName::DoTally,
                config: None,
            }],
            current_pipe: Some(PipeName::DoTally),
            previous_pipe: None,
        },
        election_list: vec![election],
    };
    Fixture {
        _root: root,
        do_tally: DoTally::new(pipe_inputs),
        ballot_files,
    }
}

/// The aggregate of a parent area as DoTally computed it before parent
/// aggregates were added up from the areas' own counts: every ballot of the
/// subtree counted again, then the subtree's tally sheets added.
fn reference_parent_aggregate(
    pipe_inputs: &PipeInputs,
    election_input: &InputElectionConfig,
    contest_input: &InputContestConfig,
    area_input: &InputAreaConfig,
) -> Result<(ContestResult, bool)> {
    let input_dir = pipe_inputs
        .cli
        .output_dir
        .join(PipeNameOutputDir::DecodeBallots.as_ref());
    let tally_sheets_dir = pipe_inputs.root_path_tally_sheets.clone();
    let areas_tree = AreaTreeIndex::from_areas(election_input.areas.clone())
        .map_err(|error| Error::UnexpectedError(format!("{error:?}")))?;
    let ballot_styles = AreaBallotStyles::new(&election_input.ballot_styles);
    let election_id = contest_input.election_id;
    let contest_id = contest_input.id;
    let contest_object = &contest_input.contest;
    let census_map: HashMap<String, u64> = contest_input
        .area_list
        .iter()
        .map(|area| (area.area.id.to_string(), area.census))
        .collect();
    let auditable_votes_map: HashMap<String, u64> = contest_input
        .area_list
        .iter()
        .map(|area| (area.area.id.to_string(), area.auditable_votes))
        .collect();
    let votes_by_channel_map: HashMap<String, Option<VotesByChannel>> = contest_input
        .area_list
        .iter()
        .map(|area| (area.area.id.to_string(), area.area.votes_by_channel.clone()))
        .collect();

    let children_areas = areas_tree
        .subtree(&area_input.id.to_string())
        .expect("area in tree");
    let area_op =
        ballot_styles.tally_operation(contest_object.get_counting_algorithm(), &area_input.id);
    let census_size: u64 = checked_count_sum(
        children_areas
            .iter()
            .filter_map(|child| census_map.get(&child.id).copied()),
        "census",
    )?;
    let auditable_votes_size: u64 = checked_count_sum(
        children_areas
            .iter()
            .filter_map(|child| auditable_votes_map.get(&child.id).copied()),
        "auditable votes",
    )?;

    let children_area_paths: Vec<(PathBuf, Weight)> = children_areas
        .iter()
        .map(|child_area| {
            let child_area_id = Uuid::parse_str(&child_area.id).expect("uuid");
            (
                PipeInputs::build_path(
                    &input_dir,
                    &election_id,
                    Some(&contest_id),
                    Some(&child_area_id),
                )
                .join(OUTPUT_DECODED_BALLOTS_FILE),
                ballot_styles.weight(&child_area_id),
            )
        })
        .collect();
    let mut aggregate_result: ContestResult = tally::create_tally(
        contest_object,
        ScopeOperation::Area(area_op),
        children_area_paths,
        census_size,
        auditable_votes_size,
        vec![],
        vec![],
    )
    .map_err(|e| Error::UnexpectedError(e.to_string()))?
    .tally()
    .map_err(|e| Error::UnexpectedError(e.to_string()))?;

    let (electronic_channel_counts, all_channel_inputs_present) = aggregate_area_votes_by_channel(
        children_areas.iter().map(|area| area.id.as_str()),
        &votes_by_channel_map,
    )?;
    set_votes_by_channel(&mut aggregate_result, electronic_channel_counts);
    let has_complete_electronic_channels = if all_channel_inputs_present {
        validate_complete_votes_by_channel(&aggregate_result)?;
        true
    } else {
        participation_total(&aggregate_result)? == 0
    };

    let mut aggregate_tally_sheet_results = vec![];
    for child_area in children_areas {
        let child_area_id = Uuid::parse_str(&child_area.id).expect("uuid");
        aggregate_tally_sheet_results.extend(load_tally_sheet_results(
            &PipeInputs::build_path(
                &tally_sheets_dir,
                &election_id,
                Some(&contest_id),
                Some(&child_area_id),
            ),
            contest_object,
        )?);
    }
    let has_sheets = !aggregate_tally_sheet_results.is_empty();
    aggregate_result = aggregate_tally_sheet_results
        .iter()
        .try_fold(aggregate_result, |result, (tally_sheet_result, _)| {
            result.aggregate_checked_channels(tally_sheet_result, false)
        })
        .map_err(|error| Error::UnexpectedError(error.to_string()))?;
    if !has_complete_electronic_channels {
        set_votes_by_channel(&mut aggregate_result, VotesByChannel::new());
    }
    validate_votes_by_channel(&aggregate_result)?;
    Ok((aggregate_result, has_sheets))
}

/// Reads of each ballots file below `root` since the log was taken.
fn reads_per_file(root: &Path) -> BTreeMap<PathBuf, usize> {
    let mut reads = BTreeMap::new();
    for path in read_log::reads_under(root) {
        *reads.entry(path).or_insert(0) += 1;
    }
    reads
}

const LEAF_SKIPPING_CANDIDATES: usize = 4;
const LEAF_WITHOUT_CHANNELS: usize = 8;
const DISTRICT_PROCESSING_ALL: usize = 3;

/// 1 root, 3 districts, 9 leaves.
fn equivalence_fixture() -> Fixture {
    let fanout = [1, 3, 3];
    let tree = build_tree(&fanout);
    let all: Vec<usize> = (0..tree.len()).collect();
    let root_and_leaves: Vec<usize> = all
        .iter()
        .copied()
        .filter(|area| level_of(&tree, *area) != 1)
        .collect();
    let specs = vec![
        ContestSpec {
            kind: Kind::Plurality,
            areas: all.clone(),
            channels: ChannelCounts::EveryArea,
        },
        ContestSpec {
            kind: Kind::PluralityTwoMarksWithBlank,
            areas: all.clone(),
            channels: ChannelCounts::None,
        },
        ContestSpec {
            kind: Kind::InstantRunoff,
            areas: all.clone(),
            channels: ChannelCounts::EveryAreaBut(LEAF_WITHOUT_CHANNELS),
        },
        // Districts are not part of this contest, though one has ballots.
        ContestSpec {
            kind: Kind::Plurality,
            areas: root_and_leaves,
            channels: ChannelCounts::None,
        },
        ContestSpec {
            kind: Kind::Acclaimed,
            areas: all.clone(),
            channels: ChannelCounts::EveryArea,
        },
    ];
    build_fixture(
        &fanout,
        &specs,
        |area| if area == 7 { 0 } else { 3 + area % 5 * 3 },
        |area| {
            let mut value = serde_json::json!({});
            match area % 4 {
                1 => value["weight"] = serde_json::json!(2),
                2 => value["weight"] = serde_json::json!(3),
                _ => {}
            }
            if area == LEAF_SKIPPING_CANDIDATES {
                value["tally_operation"] = serde_json::json!("skip-candidate-results");
            }
            if area == DISTRICT_PROCESSING_ALL {
                value["tally_operation"] = serde_json::json!("process-ballots-all");
            }
            Some(value)
        },
        |decoded_root, sheets_root, election_id, contests, areas| {
            let mut files = vec![];
            // Ballots in a district that is not part of contest 3.
            let contest_id = Uuid::parse_str(&contests[3].id).unwrap();
            let unlisted = PipeInputs::build_path(
                decoded_root,
                election_id,
                Some(&contest_id),
                Some(&areas[2].0),
            )
            .join(OUTPUT_DECODED_BALLOTS_FILE);
            write_value(&unlisted, &ballots(&contests[3], Kind::Plurality, 2, 6));
            files.push(unlisted);
            // Tally sheets in a leaf and a district of contests 0 and 2.
            for contest_index in [0, 2] {
                let contest = &contests[contest_index];
                let contest_id = Uuid::parse_str(&contest.id).unwrap();
                for (number, area) in [(1u64, 5usize), (2, 1)] {
                    let area_id = areas[area].0;
                    let sheet = tally_sheet(contest, &area_id, number);
                    let path = PipeInputs::build_tally_sheet_path(
                        &PipeInputs::build_path(
                            sheets_root,
                            election_id,
                            Some(&contest_id),
                            Some(&area_id),
                        ),
                        &sheet.id,
                    )
                    .join(INPUT_TALLY_SHEET_FILE);
                    write_value(&path, &sheet);
                }
            }
            files
        },
    )
}

#[test]
fn parent_aggregates_match_counting_every_ballot_of_the_subtree_again() -> Result<()> {
    let fixture = equivalence_fixture();
    fixture.do_tally.exec()?;

    let pipe_inputs = &fixture.do_tally.pipe_inputs;
    let election = &pipe_inputs.election_list[0];
    let tree = AreaTreeIndex::from_areas(election.areas.clone()).unwrap();
    let mut compared = 0;
    let mut with_sheets = 0;
    let mut with_channels = vec![0; election.contest_list.len()];
    for (contest_index, contest_input) in election.contest_list.iter().enumerate() {
        for area_input in &contest_input.area_list {
            if tree.subtree(&area_input.id.to_string()).unwrap().len() < 2 {
                continue;
            }
            let (expected, has_sheets) =
                reference_parent_aggregate(pipe_inputs, election, contest_input, area_input)?;
            if expected
                .extended_metrics
                .as_ref()
                .is_some_and(|metrics| !metrics.votes_by_channel.is_empty())
            {
                with_channels[contest_index] += 1;
            }
            let path = PipeInputs::build_path(
                &fixture.tally_dir(),
                &contest_input.election_id,
                Some(&contest_input.id),
                Some(&area_input.id),
            )
            .join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER)
            .join(OUTPUT_CONTEST_RESULT_FILE);
            let actual = fs::read(&path)?;
            let expected = serde_json::to_vec_pretty(&expected).expect("serialize");
            assert_eq!(
                String::from_utf8_lossy(&actual),
                String::from_utf8_lossy(&expected),
                "{}",
                path.display()
            );
            if has_sheets {
                with_sheets += 1;
            }
            compared += 1;
        }
    }
    // The root and 3 districts in contests 0, 1, 2 and 4; the root alone in
    // contest 3.
    assert_eq!(compared, 17);
    assert!(with_sheets > 0);
    // Every parent of contest 0, and in contest 2 the two districts whose
    // leaves all count their ballots by channel.
    assert_eq!(with_channels, [4, 0, 2, 0, 0]);
    Ok(())
}

/// Instant runoff areas skip candidate results by default, so their parents
/// are added up from the areas' counts; a district set to process every
/// ballot runs the runoff over its subtree's ballots, which only reading them
/// again can do.
#[test]
fn instant_runoff_parents_read_ballots_only_to_run_a_runoff() -> Result<()> {
    let fixture = equivalence_fixture();
    fixture.do_tally.exec()?;

    let election = &fixture.do_tally.pipe_inputs.election_list[0];
    let contest_id = election.contest_list[2].id.to_string();
    let reads = reads_per_file(fixture._root.path());
    let tree = build_tree(&[1, 3, 3]);
    let runoff_files: Vec<&PathBuf> = fixture
        .ballot_files
        .iter()
        .filter(|path| path.to_string_lossy().contains(&contest_id))
        .collect();
    // One area has no ballots.
    assert_eq!(runoff_files.len(), tree.len() - 1);
    for path in runoff_files {
        let area = tree
            .iter()
            .position(|(id, _)| path.to_string_lossy().contains(&id.to_string()))
            .expect("the area of a ballots file");
        let in_runoff_district =
            area == DISTRICT_PROCESSING_ALL || tree[area].1 == Some(DISTRICT_PROCESSING_ALL);
        // Once for the area, once for the contest's runoff, and once more for
        // the district's runoff.
        let expected = if in_runoff_district { 3 } else { 2 };
        assert_eq!(
            reads.get(path),
            Some(&expected),
            "reads of {}",
            path.display()
        );
    }
    Ok(())
}

/// Each ballots file is read once, by its own area's tally: neither the
/// parents' aggregates nor the contest's aggregate of the areas' results read
/// it again. Counting every ballot of a subtree again for each parent read
/// each file once per level above it, and the contest's aggregate once more.
#[test]
fn every_ballots_file_is_read_once() -> Result<()> {
    // 1 root, 10 districts, 500 leaves.
    let fanout = [1, 10, 50];
    let areas = build_tree(&fanout).len();
    let fixture = build_fixture(
        &fanout,
        &[ContestSpec {
            kind: Kind::Plurality,
            areas: (0..areas).collect(),
            channels: ChannelCounts::None,
        }],
        |area| 1 + area % 3,
        |_| None,
        |_, _, _, _, _| vec![],
    );
    fixture.do_tally.exec()?;

    let reads = reads_per_file(fixture._root.path());
    let total: usize = reads.values().sum();
    println!(
        "{} ballots files, {} reads, at most {} reads of one file",
        fixture.ballot_files.len(),
        total,
        reads.values().max().copied().unwrap_or_default()
    );
    assert_eq!(reads.len(), fixture.ballot_files.len());
    assert_eq!(total, fixture.ballot_files.len());
    Ok(())
}

/// An election whose areas or counts don't add up fails the tally and says
/// why, instead of leaving an area or part of a count out of the results.
#[test]
fn areas_and_counts_that_do_not_add_up_fail_the_tally() {
    const MORE_THAN_HALF: u64 = u64::MAX / 2 + 1;
    type Change = fn(&mut InputElectionConfig);
    let cases: [(&str, Change); 5] = [
        ("Error building area tree for election", |election| {
            election.areas[4].parent_id = Some("missing".to_string());
        }),
        ("Error finding area", |election| {
            election.areas.pop();
        }),
        ("Uuid parse error", |election| {
            let mut area = election.areas[4].clone();
            area.id = "not a UUID".to_string();
            election.areas.push(area);
        }),
        ("Tally count overflow for census", |election| {
            for area in &mut election.contest_list[1].area_list[..2] {
                area.census = MORE_THAN_HALF;
            }
        }),
        ("Tally count overflow for auditable votes", |election| {
            for area in &mut election.contest_list[1].area_list[..2] {
                area.auditable_votes = MORE_THAN_HALF;
            }
        }),
    ];
    for (expected, change) in cases {
        let mut fixture = equivalence_fixture();
        change(&mut fixture.do_tally.pipe_inputs.election_list[0]);
        let error = fixture.do_tally.exec().expect_err(expected).to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}
