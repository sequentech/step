// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Ties end the way the counting decided: the candidate a recorded lot drew
//! wins, a tie left to an external procedure elects nobody yet, and a tally
//! replayed with its recorded seed draws the same lots and elects the same
//! candidates. Runs do-tally and mark-winners on decoded ballots.

use sequent_core::ballot::TieBreakingPolicy;
use sequent_core::plaintext::{DecodedVoteChoice, DecodedVoteContest};
use sequent_core::types::ceremonies::CountingAlgType;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use velvet::cli::{state::State, test_all::generate_ballots, CliRun};
use velvet::config::Config;
use velvet::fixtures::TestFixture;
use velvet::pipes::decode_ballots::OUTPUT_DECODED_BALLOTS_FILE;
use velvet::pipes::do_tally::lot::{replays, LotRecord, LotSeed, OUTPUT_LOT_FILE};
use velvet::pipes::do_tally::OUTPUT_CONTEST_RESULT_FILE;
use velvet::pipes::mark_winners::OUTPUT_WINNERS;
use velvet::pipes::pipe_inputs::{PipeInputs, CONTEST_CONFIG_FILE};
use velvet::pipes::pipe_name::PipeNameOutputDir;
use walkdir::WalkDir;

/// The fixture's candidates kept in the contest: "0" José Rabano Pimiento,
/// "1" Miguel Pimentel Inventado and "2" Juan Iglesias Torquemada. By name
/// "0" comes first, the candidate mark-winners used to elect in any tie.
const IDS: [&str; 3] = ["0", "1", "2"];
const ALPHABETICALLY_FIRST: &str = "0";

struct Election {
    _fixture: TestFixture,
    cli: CliRun,
    election_id: String,
    contest_id: String,
    area_id: String,
}

fn ranked(order: &[&str]) -> DecodedVoteContest {
    DecodedVoteContest {
        contest_id: String::new(),
        is_explicit_invalid: false,
        is_decline_to_vote: false,
        is_blank_ballot: false,
        invalid_errors: vec![],
        invalid_alerts: vec![],
        choices: IDS
            .iter()
            .map(|id| DecodedVoteChoice {
                id: id.to_string(),
                selected: order
                    .iter()
                    .position(|chosen| chosen == id)
                    .map_or(-1, |position| position as i64),
                write_in_text: None,
            })
            .collect(),
    }
}

/// One first preference each: a full tie of all three candidates.
fn full_tie() -> Vec<DecodedVoteContest> {
    vec![
        ranked(&["0", "1", "2"]),
        ranked(&["1", "2", "0"]),
        ranked(&["2", "0", "1"]),
    ]
}

impl Election {
    /// A one-area election of one contest of candidates "0", "1" and "2"
    /// counted by `algorithm` with `policy` and `seats`, whose area cast
    /// `ballots`.
    fn new(
        algorithm: CountingAlgType,
        policy: TieBreakingPolicy,
        seats: i64,
        ballots: Vec<DecodedVoteContest>,
    ) -> Self {
        let fixture = TestFixture::new().unwrap();
        generate_ballots(&fixture, 1, 1, 1, 0).unwrap();
        let cli = CliRun {
            stage: "main".into(),
            pipe_id: "do-tally".into(),
            config: fixture.root_dir.join("lot-config.json"),
            input_dir: fixture.root_dir.join("tests/input-dir"),
            output_dir: fixture.root_dir.join("tests/output-dir"),
        };
        let election = Self {
            _fixture: fixture,
            cli,
            election_id: String::new(),
            contest_id: String::new(),
            area_id: String::new(),
        };
        election.configure(None);
        let config = election.cli.validate().unwrap();
        let state = State::new(&election.cli, &config).unwrap();
        let inputs = PipeInputs::new(election.cli.clone(), state.stages[0].clone()).unwrap();
        let input = &inputs.election_list[0];
        let contest = &input.contest_list[0];
        let area = &contest.area_list[0];
        let mut contest_config = contest.contest.clone();
        contest_config.counting_algorithm = Some(algorithm);
        contest_config.tie_breaking_policy = Some(policy);
        contest_config.winning_candidates_num = seats;
        contest_config.min_votes = 0;
        contest_config.max_votes = match algorithm {
            CountingAlgType::InstantRunoff => 3,
            _ => 1,
        };
        contest_config
            .candidates
            .retain(|c| IDS.contains(&c.id.as_str()));
        fs::write(
            contest.path.join(CONTEST_CONFIG_FILE),
            serde_json::to_vec(&contest_config).unwrap(),
        )
        .unwrap();
        let contest_id = contest.id.to_string();
        let ballots: Vec<DecodedVoteContest> = ballots
            .into_iter()
            .map(|mut ballot| {
                ballot.contest_id = contest_id.clone();
                ballot
            })
            .collect();
        let decoded = PipeInputs::build_path(
            &election
                .cli
                .output_dir
                .join(PipeNameOutputDir::DecodeBallots.as_ref()),
            &input.id,
            Some(&contest.id),
            Some(&area.id),
        );
        fs::create_dir_all(&decoded).unwrap();
        fs::write(
            decoded.join(OUTPUT_DECODED_BALLOTS_FILE),
            serde_json::to_vec(&ballots).unwrap(),
        )
        .unwrap();
        Self {
            election_id: input.id.to_string(),
            contest_id,
            area_id: area.id.to_string(),
            ..election
        }
    }

    /// do-tally (with `lot_seed`, if any) and mark-winners only.
    fn configure(&self, lot_seed: Option<&str>) {
        let tally_config = match lot_seed {
            Some(seed) => json!({ "lot_seed": seed }),
            None => Value::Null,
        };
        let config = json!({"version": "0.0.0", "stages": {"order": ["main"], "main": {"pipeline": [
            {"id": "do-tally", "pipe": "DoTally", "config": tally_config},
            {"id": "mark-winners", "pipe": "MarkWinners", "config": null},
        ]}}});
        fs::write(&self.cli.config, serde_json::to_vec(&config).unwrap()).unwrap();
    }

    /// Counts the ballots into `output`, drawing lots from `lot_seed`.
    fn count(&self, lot_seed: Option<&str>, output: &Path) {
        self.configure(lot_seed);
        let cli = CliRun {
            output_dir: output.to_path_buf(),
            ..self.cli.clone()
        };
        if output != self.cli.output_dir {
            copy_tree(
                &self
                    .cli
                    .output_dir
                    .join(PipeNameOutputDir::DecodeBallots.as_ref()),
                &output.join(PipeNameOutputDir::DecodeBallots.as_ref()),
            );
        }
        let config: Config = cli.validate().unwrap();
        let mut state = State::new(&cli, &config).unwrap();
        while state.get_next().is_some() {
            state.exec_next().unwrap();
        }
    }

    fn contest_dir(&self, output: &Path, pipe: PipeNameOutputDir) -> PathBuf {
        output
            .join(pipe.as_ref())
            .join(format!("election__{}", self.election_id))
            .join(format!("contest__{}", self.contest_id))
    }

    fn result(&self, output: &Path) -> Value {
        read(
            &self
                .contest_dir(output, PipeNameOutputDir::DoTally)
                .join(OUTPUT_CONTEST_RESULT_FILE),
        )
    }

    fn area_result(&self, output: &Path) -> Value {
        read(
            &self
                .contest_dir(output, PipeNameOutputDir::DoTally)
                .join(format!("area__{}", self.area_id))
                .join(OUTPUT_CONTEST_RESULT_FILE),
        )
    }

    fn winners(&self, output: &Path) -> Vec<String> {
        winner_ids(&self.contest_dir(output, PipeNameOutputDir::MarkWinners))
    }

    fn area_winners(&self, output: &Path) -> Vec<String> {
        winner_ids(
            &self
                .contest_dir(output, PipeNameOutputDir::MarkWinners)
                .join(format!("area__{}", self.area_id)),
        )
    }

    fn output(&self) -> PathBuf {
        self.cli.output_dir.clone()
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap()
}

fn winner_ids(folder: &Path) -> Vec<String> {
    read(&folder.join(OUTPUT_WINNERS))
        .as_array()
        .unwrap()
        .iter()
        .map(|winner| winner["candidate"]["id"].as_str().unwrap().to_string())
        .collect()
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in WalkDir::new(from) {
        let entry = entry.unwrap();
        let target = to.join(entry.path().strip_prefix(from).unwrap());
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).unwrap();
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn seed(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

fn lot_of(value: &Value) -> LotRecord {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn an_instant_runoff_full_tie_elects_the_candidate_the_lot_drew() {
    let election = Election::new(
        CountingAlgType::InstantRunoff,
        TieBreakingPolicy::RANDOM,
        1,
        full_tie(),
    );
    let mut drawn = BTreeSet::new();
    for byte in 0..12u8 {
        let output = election.output();
        election.count(Some(&seed(byte)), &output);
        let result = election.result(&output);
        let process = &result["process_results"];
        let round = process["rounds"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        let winner = round["winner"]["id"].as_str().unwrap().to_string();
        let lot = lot_of(&process["lot"]);
        assert_eq!(lot.seed, seed(byte));
        assert_eq!(lot.draws.len(), 1);
        let draw = &lot.draws[0];
        assert_eq!(draw.round, Some(1));
        assert_eq!(draw.tied_candidate_ids, IDS);
        assert_eq!(draw.chosen_candidate_id, winner);
        assert!(replays(&lot).unwrap());
        let resolution = &process["tie_resolutions"][0];
        assert_eq!(resolution["method_used"], "Random");
        assert_eq!(resolution["resolved_by_candidate_id"], json!(winner));
        assert_eq!(resolution["tied_candidate_ids"], json!(IDS));
        // The published winner is the round's, not the first name among the
        // tied last-round counts.
        assert_eq!(election.winners(&output), vec![winner.clone()]);
        drawn.insert(winner);
    }
    assert!(
        drawn.iter().any(|id| id != ALPHABETICALLY_FIRST),
        "the seeds must draw another candidate than the first name: {drawn:?}"
    );
    assert!(drawn.len() > 1, "{drawn:?}");
}

#[test]
fn an_instant_runoff_tie_left_to_an_external_procedure_publishes_no_winner() {
    let election = Election::new(
        CountingAlgType::InstantRunoff,
        TieBreakingPolicy::EXTERNAL_PROCEDURE,
        1,
        full_tie(),
    );
    let output = election.output();
    election.count(Some(&seed(1)), &output);
    let process = &election.result(&output)["process_results"];
    let pending = &process["pending_tie_resolution"];
    assert_eq!(pending["tied_candidate_ids"], json!(IDS));
    assert_eq!(pending["round_number"], json!(1));
    assert_eq!(pending["method_used"], "ExternalProcedure");
    assert!(pending["resolved_by_candidate_id"].is_null());
    assert!(process["rounds"].as_array().unwrap().last().unwrap()["winner"].is_null());
    assert!(lot_of(&process["lot"]).draws.is_empty());
    assert!(election.winners(&output).is_empty());
}

#[test]
fn a_tally_replayed_with_its_recorded_seed_draws_the_same_lots_and_winners() {
    let election = Election::new(
        CountingAlgType::InstantRunoff,
        TieBreakingPolicy::RANDOM,
        1,
        full_tie(),
    );
    let first = election.output();
    election.count(None, &first);
    let recorded = read(
        &first
            .join(PipeNameOutputDir::DoTally.as_ref())
            .join(OUTPUT_LOT_FILE),
    );
    assert_eq!(recorded["source"], "os");
    let seed = recorded["seed"].as_str().unwrap().to_string();
    assert!(LotSeed::from_hex(&seed).is_ok());

    let replay = election.cli.output_dir.with_file_name("replay-output-dir");
    election.count(Some(&seed), &replay);
    let replayed = read(
        &replay
            .join(PipeNameOutputDir::DoTally.as_ref())
            .join(OUTPUT_LOT_FILE),
    );
    assert_eq!(replayed["source"], "config");
    assert_eq!(replayed["seed"], json!(seed));

    // Every result and winners file is the same.
    let mut compared = 0;
    for pipe in [PipeNameOutputDir::DoTally, PipeNameOutputDir::MarkWinners] {
        let base = first.join(pipe.as_ref());
        for entry in WalkDir::new(&base) {
            let entry = entry.unwrap();
            if !entry.file_type().is_file() || entry.file_name() == OUTPUT_LOT_FILE {
                continue;
            }
            let relative = entry.path().strip_prefix(&base).unwrap();
            assert_eq!(
                read(entry.path()),
                read(&replay.join(pipe.as_ref()).join(relative)),
                "{} differs on replay",
                relative.display()
            );
            compared += 1;
        }
    }
    assert!(compared >= 4, "{compared} files compared");
    let lot = lot_of(&election.result(&replay)["process_results"]["lot"]);
    assert_eq!(lot.seed, seed);
    assert_eq!(lot.draws.len(), 1);
    assert_eq!(election.winners(&replay), election.winners(&first));
    assert_eq!(
        election.winners(&first),
        vec![lot.draws[0].chosen_candidate_id.clone()]
    );
}

fn marks(id: &str) -> DecodedVoteContest {
    ranked(&[id])
}

#[test]
fn a_plurality_tie_for_the_last_seat_is_drawn_by_lot() {
    // One vote each, one seat: the whole contest is tied.
    let election = Election::new(
        CountingAlgType::PluralityAtLarge,
        TieBreakingPolicy::RANDOM,
        1,
        vec![marks("1"), marks("0"), marks("2")],
    );
    let mut drawn = BTreeSet::new();
    for byte in 0..12u8 {
        let output = election.output();
        election.count(Some(&seed(byte)), &output);
        let result = election.result(&output);
        let tie_break = &result["tie_break"];
        assert_eq!(tie_break["tied_candidate_ids"], json!(IDS));
        assert_eq!(tie_break["seats"], 1);
        assert_eq!(tie_break["vote_count"], 1);
        let lot = lot_of(&tie_break["lot"]);
        assert_eq!(lot.seed, seed(byte));
        assert!(replays(&lot).unwrap());
        let chosen = lot.draws[0].chosen_candidate_id.clone();
        assert_eq!(tie_break["elected_candidate_ids"], json!([chosen]));
        assert_eq!(election.winners(&output), vec![chosen.clone()]);
        // The area has the same tie and so the same draw.
        assert_eq!(election.area_winners(&output), vec![chosen.clone()]);
        assert_eq!(
            lot_of(&election.area_result(&output)["tie_break"]["lot"]).draws,
            lot.draws
        );
        drawn.insert(chosen);
    }
    assert!(
        drawn.iter().any(|id| id != ALPHABETICALLY_FIRST),
        "the seeds must draw another candidate than the first name: {drawn:?}"
    );
}

#[test]
fn a_plurality_tie_left_to_an_external_procedure_leaves_the_seat_empty() {
    // Two seats: "1" has two votes and wins; "0" and "2" tie for the other.
    let election = Election::new(
        CountingAlgType::PluralityAtLarge,
        TieBreakingPolicy::EXTERNAL_PROCEDURE,
        2,
        vec![marks("1"), marks("1"), marks("0"), marks("2")],
    );
    let output = election.output();
    election.count(Some(&seed(3)), &output);
    let tie_break = &election.result(&output)["tie_break"];
    let pending = &tie_break["pending_tie_resolution"];
    assert_eq!(pending["tied_candidate_ids"], json!(["0", "2"]));
    assert!(pending["round_number"].is_null());
    assert_eq!(pending["vote_count"], 1);
    assert!(tie_break["lot"].is_null());
    assert_eq!(election.winners(&output), vec!["1".to_string()]);
}

#[test]
fn a_plurality_count_without_a_tie_at_the_last_seat_records_no_tie_break() {
    let election = Election::new(
        CountingAlgType::PluralityAtLarge,
        TieBreakingPolicy::RANDOM,
        1,
        vec![marks("2"), marks("2"), marks("0"), marks("1")],
    );
    let output = election.output();
    election.count(Some(&seed(3)), &output);
    assert!(election.result(&output).get("tie_break").is_none());
    assert_eq!(election.winners(&output), vec!["2".to_string()]);
}
