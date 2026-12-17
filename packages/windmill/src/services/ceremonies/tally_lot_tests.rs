// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The lots of the runs of one tally session, through windmill's own
//! plumbing around velvet's do-tally: the lots a results event records
//! (`read_tally_lot`, stored under [`RESULTS_EVENT_LOT`]), the ties the next
//! run carries from them (`lot_ties_of`), the do-tally config it runs with
//! (`do_tally_pipe_config`), and the pause on a tie left to an external
//! procedure (`contest_result_annotations`, `pending_tie_of`).

use super::{lot_ties_of, pending_tie_of};
use crate::postgres::results_event::RESULTS_EVENT_LOT;
use crate::services::ceremonies::results::contest_result_annotations;
use crate::services::ceremonies::velvet_tally::{do_tally_pipe_config, read_tally_lot};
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
use velvet::pipes::do_tally::lot::{replays, LotRecord, LotTie};
use velvet::pipes::do_tally::{ContestResult, PipeConfigDoTally, OUTPUT_CONTEST_RESULT_FILE};
use velvet::pipes::mark_winners::OUTPUT_WINNERS;
use velvet::pipes::pipe_inputs::{PipeInputs, CONTEST_CONFIG_FILE};
use velvet::pipes::pipe_name::PipeNameOutputDir;

/// The fixture's candidates kept in the contest.
const IDS: [&str; 3] = ["0", "1", "2"];

/// A one-area, one-contest election of candidates "0", "1" and "2", for one
/// seat, whose decoded ballots each run counts.
struct Election {
    fixture: TestFixture,
    election_id: String,
    contest_id: String,
    area_id: String,
}

fn vote(id: &str) -> DecodedVoteContest {
    DecodedVoteContest {
        contest_id: String::new(),
        is_explicit_invalid: false,
        is_decline_to_vote: false,
        is_blank_ballot: false,
        invalid_errors: vec![],
        invalid_alerts: vec![],
        choices: IDS
            .iter()
            .map(|candidate| DecodedVoteChoice {
                id: candidate.to_string(),
                selected: if *candidate == id { 0 } else { -1 },
                write_in_text: None,
            })
            .collect(),
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap()
}

impl Election {
    fn new(policy: TieBreakingPolicy) -> Self {
        let fixture = TestFixture::new().unwrap();
        generate_ballots(&fixture, 1, 1, 1, 0).unwrap();
        let cli = CliRun {
            stage: "main".into(),
            pipe_id: "do-tally".into(),
            config: fixture.root_dir.join("lot-config.json"),
            input_dir: fixture.root_dir.join("tests/input-dir"),
            output_dir: fixture.root_dir.join("setup-output"),
        };
        write_config(&cli.config, &PipeConfigDoTally::default());
        let config = cli.validate().unwrap();
        let state = State::new(&cli, &config).unwrap();
        let inputs = PipeInputs::new(cli, state.stages[0].clone()).unwrap();
        let input = &inputs.election_list[0];
        let contest = &input.contest_list[0];
        let mut contest_config = contest.contest.clone();
        contest_config.counting_algorithm = Some(CountingAlgType::PluralityAtLarge);
        contest_config.tie_breaking_policy = Some(policy);
        contest_config.winning_candidates_num = 1;
        contest_config.min_votes = 0;
        contest_config.max_votes = 1;
        contest_config
            .candidates
            .retain(|candidate| IDS.contains(&candidate.id.as_str()));
        fs::write(
            contest.path.join(CONTEST_CONFIG_FILE),
            serde_json::to_vec(&contest_config).unwrap(),
        )
        .unwrap();
        Self {
            election_id: input.id.to_string(),
            contest_id: contest.id.to_string(),
            area_id: contest.area_list[0].id.to_string(),
            fixture,
        }
    }

    /// Runs do-tally and mark-winners on `ballots` with the do-tally config
    /// `tally`, in a tally folder of its own named `run`, as windmill lays
    /// one out (`base_tally_path/output`).
    fn run(&self, run: &str, ballots: &[&str], tally: &PipeConfigDoTally) -> PathBuf {
        let base = self.fixture.root_dir.join(run);
        let cli = CliRun {
            stage: "main".into(),
            pipe_id: "do-tally".into(),
            config: base.join("velvet-config.json"),
            input_dir: self.fixture.root_dir.join("tests/input-dir"),
            output_dir: base.join("output"),
        };
        let decoded = cli
            .output_dir
            .join(PipeNameOutputDir::DecodeBallots.as_ref())
            .join(format!("election__{}", self.election_id))
            .join(format!("contest__{}", self.contest_id))
            .join(format!("area__{}", self.area_id));
        fs::create_dir_all(&decoded).unwrap();
        let ballots: Vec<DecodedVoteContest> = ballots
            .iter()
            .map(|id| DecodedVoteContest {
                contest_id: self.contest_id.clone(),
                ..vote(id)
            })
            .collect();
        fs::write(
            decoded.join(OUTPUT_DECODED_BALLOTS_FILE),
            serde_json::to_vec(&ballots).unwrap(),
        )
        .unwrap();
        write_config(&cli.config, tally);
        let config: Config = cli.validate().unwrap();
        let mut state = State::new(&cli, &config).unwrap();
        while state.get_next().is_some() {
            state.exec_next().unwrap();
        }
        base
    }

    fn contest_dir(&self, base: &Path, pipe: PipeNameOutputDir) -> PathBuf {
        base.join("output")
            .join(pipe.as_ref())
            .join(format!("election__{}", self.election_id))
            .join(format!("contest__{}", self.contest_id))
    }

    fn result(&self, base: &Path) -> ContestResult {
        serde_json::from_value(read(
            &self
                .contest_dir(base, PipeNameOutputDir::DoTally)
                .join(OUTPUT_CONTEST_RESULT_FILE),
        ))
        .unwrap()
    }

    fn winners(&self, base: &Path) -> Vec<String> {
        read(
            &self
                .contest_dir(base, PipeNameOutputDir::MarkWinners)
                .join(OUTPUT_WINNERS),
        )
        .as_array()
        .unwrap()
        .iter()
        .map(|winner| winner["candidate"]["id"].as_str().unwrap().to_string())
        .collect()
    }

    fn contest_lot(&self, base: &Path) -> LotRecord {
        self.result(base)
            .tie_break
            .and_then(|tie_break| tie_break.lot)
            .expect("a tie settled by lot")
    }
}

fn write_config(path: &Path, tally: &PipeConfigDoTally) {
    let config = json!({"version": "0.0.0", "stages": {"order": ["main"], "main": {"pipeline": [
        {"id": "do-tally", "pipe": "DoTally", "config": tally},
        {"id": "mark-winners", "pipe": "MarkWinners", "config": null},
    ]}}});
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(&config).unwrap()).unwrap();
}

/// The ties a rerun carries from the results event `results` that the run
/// in `base` produced, read back as the results event stores its lots.
fn carried_from(base: &Path, results: &str) -> (Value, Vec<LotTie>) {
    let lot = read_tally_lot(base)
        .unwrap()
        .expect("do-tally records its lots");
    let annotations = json!({ RESULTS_EVENT_LOT: lot.clone() });
    (lot, lot_ties_of(Some(&annotations), results).unwrap())
}

/// A rerun of the same ballots (a recount, or the rerun after a resolution)
/// keeps the candidate the first run's lot drew, from a fresh seed of its
/// own, and its record names the seed and the results the draw came from.
/// A tie that changed is drawn from the rerun's seed. A run that carried
/// draws replays from its recorded seed and carried ties.
#[test]
fn reruns_keep_unchanged_draws_and_draw_changed_ties_from_a_fresh_seed() {
    let election = Election::new(TieBreakingPolicy::RANDOM);
    let tied = ["1", "0", "2"];
    let first = election.run("first", &tied, &do_tally_pipe_config(vec![]));
    let (first_lot, ties) = carried_from(&first, "results-1");
    assert_eq!(first_lot["source"], "os", "windmill gives velvet no seed");
    assert!(!ties.is_empty());
    assert!(ties
        .iter()
        .all(|tie| tie.origin.results.as_deref() == Some("results-1")
            && tie.origin.seed == first_lot["seed"].as_str().unwrap()));
    let winners = election.winners(&first);
    assert_eq!(winners.len(), 1);

    let mut seeds = BTreeSet::from([first_lot["seed"].to_string()]);
    let mut second = first.clone();
    for rerun in 0..5 {
        second = election.run(
            &format!("rerun-{rerun}"),
            &tied,
            &do_tally_pipe_config(ties.clone()),
        );
        assert_eq!(election.winners(&second), winners);
        let lot = read_tally_lot(&second).unwrap().unwrap();
        assert!(
            seeds.insert(lot["seed"].to_string()),
            "a fresh seed each run"
        );
        let record = election.contest_lot(&second);
        let origin = record.draws[0].carried_from.clone().expect("carried");
        assert_eq!(origin.results.as_deref(), Some("results-1"));
        assert_eq!(origin.seed, first_lot["seed"].as_str().unwrap());
        assert!(replays(&record).unwrap());
    }

    // Carried on from the second results, a draw still names the results
    // that drew it.
    let (second_lot, carried) = carried_from(&second, "results-2");
    assert!(carried
        .iter()
        .all(|tie| tie.origin.results.as_deref() == Some("results-1")));

    // A changed tie (two votes each) is drawn from the run's own seed.
    let changed = election.run(
        "changed",
        &["1", "0", "2", "2", "1", "0"],
        &do_tally_pipe_config(carried.clone()),
    );
    let record = election.contest_lot(&changed);
    assert!(record.draws.iter().all(|draw| draw.carried_from.is_none()));
    assert_ne!(record.seed, first_lot["seed"].as_str().unwrap());
    assert!(replays(&record).unwrap());
    let (_, changed_ties) = carried_from(&changed, "results-3");
    assert!(changed_ties
        .iter()
        .all(|tie| tie.origin.results.as_deref() == Some("results-3")));

    // The second run replays from its recorded seed and carried ties.
    let replay = election.run(
        "replay",
        &tied,
        &PipeConfigDoTally {
            lot_seed: Some(serde_json::from_value(second_lot["seed"].clone()).unwrap()),
            carried_ties: serde_json::from_value(second_lot["carried_ties"].clone()).unwrap(),
        },
    );
    let replayed = read_tally_lot(&replay).unwrap().unwrap();
    for field in ["seed", "carried_ties", "ties"] {
        assert_eq!(replayed[field], second_lot[field], "{field}");
    }
    assert_eq!(election.contest_lot(&replay), election.contest_lot(&second));
    assert_eq!(election.winners(&replay), winners);
}

/// A contest nobody voted in ties every candidate at zero votes: under an
/// external procedure the tally pauses on it like on any tie, and by lot it
/// elects the drawn candidate.
#[test]
fn a_contest_without_votes_pauses_on_its_tie_or_draws_it() {
    let external = Election::new(TieBreakingPolicy::EXTERNAL_PROCEDURE);
    let base = external.run("empty", &[], &do_tally_pipe_config(vec![]));
    let annotations = contest_result_annotations(&external.result(&base)).unwrap();
    let pending = pending_tie_of(&annotations)
        .unwrap()
        .expect("the tally pauses on the tie");
    assert_eq!(pending.tied_candidate_ids, IDS);
    assert_eq!(pending.vote_count, 0);
    assert_eq!(pending.round_number, None);
    assert!(external.winners(&base).is_empty());

    let random = Election::new(TieBreakingPolicy::RANDOM);
    let base = random.run("empty", &[], &do_tally_pipe_config(vec![]));
    let annotations = contest_result_annotations(&random.result(&base)).unwrap();
    assert!(pending_tie_of(&annotations).unwrap().is_none());
    let record = random.contest_lot(&base);
    assert_eq!(record.draws[0].vote_count, 0);
    assert_eq!(
        random.winners(&base),
        vec![record.draws[0].chosen_candidate_id.clone()]
    );
}
