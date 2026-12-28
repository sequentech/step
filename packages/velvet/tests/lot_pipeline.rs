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
        self.configure_tally(tally_config);
    }

    /// do-tally with `tally_config` and mark-winners only.
    fn configure_tally(&self, tally_config: Value) {
        let config = json!({"version": "0.0.0", "stages": {"order": ["main"], "main": {"pipeline": [
            {"id": "do-tally", "pipe": "DoTally", "config": tally_config},
            {"id": "mark-winners", "pipe": "MarkWinners", "config": null},
        ]}}});
        fs::write(&self.cli.config, serde_json::to_vec(&config).unwrap()).unwrap();
    }

    /// Counts the ballots into `output`, drawing lots from `lot_seed`.
    fn count(&self, lot_seed: Option<&str>, output: &Path) {
        self.configure(lot_seed);
        self.run(output);
    }

    /// Counts the ballots into `output` with the do-tally config
    /// `tally_config`.
    fn count_with(&self, tally_config: Value, output: &Path) {
        self.configure_tally(tally_config);
        self.run(output);
    }

    /// The `lot.json` of the count in `output`.
    fn lot_file(&self, output: &Path) -> Value {
        read(
            &output
                .join(PipeNameOutputDir::DoTally.as_ref())
                .join(OUTPUT_LOT_FILE),
        )
    }

    /// Replaces the area's ballots with `ballots`.
    fn cast(&self, ballots: Vec<DecodedVoteContest>) {
        let ballots: Vec<DecodedVoteContest> = ballots
            .into_iter()
            .map(|mut ballot| {
                ballot.contest_id = self.contest_id.clone();
                ballot
            })
            .collect();
        let decoded = self
            .cli
            .output_dir
            .join(PipeNameOutputDir::DecodeBallots.as_ref())
            .join(format!("election__{}", self.election_id))
            .join(format!("contest__{}", self.contest_id))
            .join(format!("area__{}", self.area_id));
        fs::write(
            decoded.join(OUTPUT_DECODED_BALLOTS_FILE),
            serde_json::to_vec(&ballots).unwrap(),
        )
        .unwrap();
    }

    fn run(&self, output: &Path) {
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

/// `value` with its candidate results sorted by candidate: velvet lists the
/// counts of a plurality result in hash map order, which differs from one
/// run to the next.
fn sorted(mut value: Value) -> Value {
    if let Some(candidates) = value
        .get_mut("candidate_result")
        .and_then(Value::as_array_mut)
    {
        candidates.sort_by_key(|candidate| candidate["candidate"]["id"].to_string());
    }
    value
}

/// Asserts every result and winners file of the counts in `first` and
/// `second` is the same, and returns how many there are.
fn assert_same_outputs(first: &Path, second: &Path) -> usize {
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
                sorted(read(entry.path())),
                sorted(read(&second.join(pipe.as_ref()).join(relative))),
                "{} differs",
                relative.display()
            );
            compared += 1;
        }
    }
    compared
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
    let compared = assert_same_outputs(&first, &replay);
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

/// The lot record of the contest result `result`: its instant-runoff
/// rounds' or its tie for the last seats'.
fn contest_lot(result: &Value) -> LotRecord {
    let runoff = &result["process_results"]["lot"];
    lot_of(if runoff.is_null() {
        &result["tie_break"]["lot"]
    } else {
        runoff
    })
}

fn tie_cases() -> Vec<(CountingAlgType, Vec<DecodedVoteContest>)> {
    vec![
        (CountingAlgType::InstantRunoff, full_tie()),
        (
            CountingAlgType::PluralityAtLarge,
            vec![marks("1"), marks("0"), marks("2")],
        ),
    ]
}

/// A recount of the same ballots carries the first count's ties: from a new
/// seed of its own, it elects the candidate the first count's lot drew, and
/// records the draw with the seed it came from.
#[test]
fn a_recount_of_the_same_ballots_keeps_the_candidate_the_lot_drew() {
    for (algorithm, ballots) in tie_cases() {
        let election = Election::new(algorithm, TieBreakingPolicy::RANDOM, 1, ballots);
        let first = election.output();
        election.count(None, &first);
        let earlier = election.lot_file(&first);
        let winners = election.winners(&first);
        let ties = earlier["ties"].clone();
        // The contest's tie and, for a plurality count, its area's.
        assert!(!ties.as_array().unwrap().is_empty(), "{algorithm:?}");
        assert_eq!(winners.len(), 1);
        for recount in 0..6 {
            let output = first.with_file_name(format!("recount-{recount}"));
            election.count_with(json!({ "carried_ties": ties }), &output);
            let lot = election.lot_file(&output);
            assert_eq!(lot["source"], "os");
            assert_ne!(lot["seed"], earlier["seed"], "a fresh seed");
            assert_eq!(lot["carried_ties"], ties);
            // What it settled is what it carried, from the first count.
            assert_eq!(lot["ties"], ties);
            assert_eq!(election.winners(&output), winners, "{algorithm:?}");
            assert_eq!(
                election.area_winners(&output),
                election.area_winners(&first),
                "{algorithm:?}"
            );
            let record = contest_lot(&election.result(&output));
            assert_eq!(record.seed, lot["seed"].as_str().unwrap());
            assert_eq!(record.draws.len(), 1);
            let origin = record.draws[0].carried_from.clone().expect("carried");
            assert_eq!(origin.seed, earlier["seed"].as_str().unwrap());
            assert_eq!(record.draws[0].chosen_candidate_id, winners[0]);
            assert!(replays(&record).unwrap());
        }
    }
}

/// A recount whose tie changed (here the tied candidates' votes) draws it
/// from its own seed, as if nothing were carried.
#[test]
fn a_changed_tie_is_drawn_from_the_recount_s_own_seed() {
    let election = Election::new(
        CountingAlgType::PluralityAtLarge,
        TieBreakingPolicy::RANDOM,
        1,
        vec![marks("1"), marks("0"), marks("2")],
    );
    let first = election.output();
    election.count(Some(&seed(1)), &first);
    let ties = election.lot_file(&first)["ties"].clone();
    election.cast(vec![
        marks("1"),
        marks("0"),
        marks("2"),
        marks("2"),
        marks("1"),
        marks("0"),
    ]);
    let mut drawn = BTreeSet::new();
    for byte in 2..14u8 {
        let carried = first.with_file_name(format!("carried-{byte}"));
        election.count_with(
            json!({ "lot_seed": seed(byte), "carried_ties": ties }),
            &carried,
        );
        let alone = first.with_file_name(format!("alone-{byte}"));
        election.count(Some(&seed(byte)), &alone);
        let record = contest_lot(&election.result(&carried));
        assert_eq!(record.draws[0].vote_count, 2);
        assert!(record.draws.iter().all(|draw| draw.carried_from.is_none()));
        assert_eq!(record.seed, seed(byte));
        assert!(replays(&record).unwrap());
        assert_eq!(election.winners(&carried), election.winners(&alone));
        let lot = election.lot_file(&carried);
        assert!(lot["ties"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tie| tie["origin"]["seed"] == json!(seed(byte))));
        drawn.extend(election.winners(&carried));
    }
    assert!(drawn.len() > 1, "{drawn:?}");
}

/// A recount that carried draws replays exactly from its recorded seed and
/// the ties it carried.
#[test]
fn a_recount_with_carried_draws_replays_from_its_seed_and_carried_ties() {
    for (algorithm, ballots) in tie_cases() {
        let election = Election::new(algorithm, TieBreakingPolicy::RANDOM, 1, ballots);
        let first = election.output();
        election.count(None, &first);
        let ties = election.lot_file(&first)["ties"].clone();
        let recount = first.with_file_name("recount");
        election.count_with(json!({ "carried_ties": ties }), &recount);
        let recorded = election.lot_file(&recount);
        let replay = first.with_file_name("replay");
        election.count_with(
            json!({
                "lot_seed": recorded["seed"],
                "carried_ties": recorded["carried_ties"],
            }),
            &replay,
        );
        let replayed = election.lot_file(&replay);
        assert_eq!(replayed["source"], "config");
        for field in ["seed", "carried_ties", "ties"] {
            assert_eq!(replayed[field], recorded[field], "{algorithm:?} {field}");
        }
        assert!(assert_same_outputs(&recount, &replay) >= 4);
        // Without the carried ties the replay is a different tally, whose
        // record does not claim the carried draws.
        let bare = first.with_file_name("bare");
        election.count(Some(recorded["seed"].as_str().unwrap()), &bare);
        assert!(contest_lot(&election.result(&bare)).draws[0]
            .carried_from
            .is_none());
    }
}

/// A carried tie its origin's seed does not draw is refused: the tally
/// fails before it counts.
#[test]
fn a_forged_carried_tie_is_refused() {
    let election = Election::new(
        CountingAlgType::PluralityAtLarge,
        TieBreakingPolicy::RANDOM,
        1,
        vec![marks("1"), marks("0"), marks("2")],
    );
    let first = election.output();
    election.count(Some(&seed(5)), &first);
    let mut ties = election.lot_file(&first)["ties"].clone();
    for tie in ties.as_array_mut().unwrap() {
        let chosen = tie["chosen_candidate_ids"][0].as_str().unwrap().to_string();
        let other = IDS.iter().find(|id| **id != chosen).unwrap();
        tie["chosen_candidate_ids"] = json!([other]);
    }
    election.configure_tally(json!({ "carried_ties": ties }));
    let output = first.with_file_name("forged");
    let cli = CliRun {
        output_dir: output.clone(),
        ..election.cli.clone()
    };
    copy_tree(
        &first.join(PipeNameOutputDir::DecodeBallots.as_ref()),
        &output.join(PipeNameOutputDir::DecodeBallots.as_ref()),
    );
    let config: Config = cli.validate().unwrap();
    let mut state = State::new(&cli, &config).unwrap();
    state.get_next();
    let error = state.exec_next().unwrap_err().to_string();
    assert!(error.contains("not the ones seed"), "{error}");
}

/// A contest nobody voted in ties every candidate at zero votes, and the
/// tie is settled like any other: by lot under `random`, left empty and
/// pending under `external-procedure`.
#[test]
fn a_contest_without_ballots_settles_its_zero_vote_tie_by_its_policy() {
    for algorithm in [
        CountingAlgType::PluralityAtLarge,
        CountingAlgType::InstantRunoff,
    ] {
        let random = Election::new(algorithm, TieBreakingPolicy::RANDOM, 1, vec![]);
        let output = random.output();
        random.count(Some(&seed(9)), &output);
        let record = contest_lot(&random.result(&output));
        assert_eq!(record.draws.len(), 1, "{algorithm:?}");
        assert_eq!(record.draws[0].vote_count, 0);
        assert_eq!(record.draws[0].tied_candidate_ids, IDS);
        assert!(replays(&record).unwrap());
        assert_eq!(
            random.winners(&output),
            vec![record.draws[0].chosen_candidate_id.clone()],
            "{algorithm:?}"
        );

        let external = Election::new(algorithm, TieBreakingPolicy::EXTERNAL_PROCEDURE, 1, vec![]);
        let output = external.output();
        external.count(Some(&seed(9)), &output);
        let result = external.result(&output);
        let pending = if algorithm == CountingAlgType::InstantRunoff {
            &result["process_results"]["pending_tie_resolution"]
        } else {
            &result["tie_break"]["pending_tie_resolution"]
        };
        assert_eq!(pending["tied_candidate_ids"], json!(IDS), "{algorithm:?}");
        assert_eq!(pending["vote_count"], 0);
        assert!(external.winners(&output).is_empty(), "{algorithm:?}");
        assert!(external.lot_file(&output)["ties"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
