// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Exercise the real SQLite writer, including its transaction boundary. A
//! reported failure must not leave a newly committed partial results event.

mod support;

use rusqlite::{params, Connection};
use sequent_core::ballot::{BlankBallotsPolicy, ContestEncryptionPolicy, ElectionPresentation};
use sequent_core::types::hasura::core::TallySessionConfiguration;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use uuid::Uuid;
use velvet::cli::{state::Stage, CliRun};
use velvet::config::generate_reports::PipeConfigGenerateReports;
use velvet::config::PipeConfig;
use velvet::pipes::do_tally::{ContestResult, ExtendedMetricsContest, OUTPUT_CONTEST_RESULT_FILE};
use velvet::pipes::generate_db::{
    populate_results_tables, process_decoded_ballots, PipeConfigGenerateDatabase,
};
use velvet::pipes::generate_reports::GenerateReports;
use velvet::pipes::mark_winners::OUTPUT_WINNERS;
use velvet::pipes::pipe_inputs::{InputContestConfig, InputElectionConfig, PipeInputs};
use velvet::pipes::pipe_name::{PipeName, PipeNameOutputDir};

// The configured results database and the file each test opens must match.
const DATABASE_FILENAME: &str = "results.db";
// The file name the decoded-ballots import walks the input tree for.
const DECODED_BALLOTS_FILENAME: &str = "decoded_ballots.json";
const ELECTION_ID: Uuid = Uuid::from_u128(1);
const CONTEST_ID: Uuid = Uuid::from_u128(2);
const CENSUS: u64 = 20;

#[derive(Debug, PartialEq)]
struct StoredElection {
    tenant: String,
    event: String,
    election: String,
    census: i64,
    voters: i64,
    participation: f64,
    blank_ballots: i64,
    blank_fraction: f64,
}

fn config() -> PipeConfigGenerateDatabase {
    PipeConfigGenerateDatabase {
        include_decoded_ballots: false,
        tenant_id: "test-tenant".into(),
        election_event_id: "test-event".into(),
        database_filename: DATABASE_FILENAME.into(),
    }
}

/// Writes the result and the winners of the election's only contest, with
/// two blank ballots, where the earlier pipes leave them.
fn write_tally(output_dir: &Path) {
    let result = ContestResult {
        contest: support::contest(),
        extended_metrics: Some(ExtendedMetricsContest {
            total_blank_ballots: 2,
            ..Default::default()
        }),
        ..Default::default()
    };
    for (pipe, name, content) in [
        (
            PipeNameOutputDir::DoTally,
            OUTPUT_CONTEST_RESULT_FILE,
            serde_json::to_vec(&result).unwrap(),
        ),
        (
            PipeNameOutputDir::MarkWinners,
            OUTPUT_WINNERS,
            b"[]".to_vec(),
        ),
    ] {
        let folder = PipeInputs::build_path(
            &output_dir.join(pipe.as_ref()),
            &ELECTION_ID,
            Some(&CONTEST_ID),
            None,
        );
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), content).unwrap();
    }
}

/// The reports pipe of an election with `census` voters and ten ballots, for
/// the tally in `output_dir`.
fn reports_pipe(output_dir: &Path, census: u64) -> GenerateReports {
    let config = PipeConfigGenerateReports {
        tally_session_configuration: Some(TallySessionConfiguration {
            contest_encryption_policy: Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS),
            ..Default::default()
        }),
        ..Default::default()
    };
    GenerateReports::new(PipeInputs {
        cli: CliRun {
            stage: "main".into(),
            pipe_id: "reports".into(),
            config: PathBuf::new(),
            input_dir: PathBuf::new(),
            output_dir: output_dir.to_path_buf(),
        },
        root_path_config: PathBuf::new(),
        root_path_ballots: PathBuf::new(),
        root_path_tally_sheets: PathBuf::new(),
        root_path_database: PathBuf::new(),
        stage: Stage {
            name: "main".into(),
            current_pipe: Some(PipeName::GenerateReports),
            previous_pipe: None,
            pipeline: vec![PipeConfig {
                id: "reports".into(),
                pipe: PipeName::GenerateReports,
                config: Some(serde_json::to_value(config).unwrap()),
            }],
        },
        election_list: vec![InputElectionConfig {
            id: ELECTION_ID,
            name: "Council".into(),
            alias: String::new(),
            description: String::new(),
            dates: None,
            annotations: Default::default(),
            election_event_annotations: Default::default(),
            ballot_styles: Default::default(),
            contest_list: vec![InputContestConfig {
                id: CONTEST_ID,
                election_id: ELECTION_ID,
                contest: support::contest(),
                area_list: vec![],
                path: PathBuf::new(),
            }],
            path: PathBuf::new(),
            census,
            total_votes: 10,
            areas: vec![],
            presentation: Some(ElectionPresentation {
                blank_ballots_policy: Some(BlankBallotsPolicy::ENABLED),
                ..Default::default()
            }),
        }],
    })
}

/// Exports the results of an election with `census` voters.
fn export_results(input: &Path, output: &Path, census: u64) -> velvet::pipes::error::Result<()> {
    let tally = tempdir().unwrap();
    write_tally(tally.path());
    let pipe = reports_pipe(tally.path(), census);
    populate_results_tables(input, output, &pipe.election_results().unwrap(), &config())
}

#[test]
fn a_new_results_database_persists_the_event_election_and_correct_denominators() {
    let input = tempdir().unwrap();
    let output = tempdir().unwrap();
    export_results(input.path(), output.path(), CENSUS).unwrap();

    let database = Connection::open(output.path().join(DATABASE_FILENAME)).unwrap();
    let stored = database
        .query_row(
            "SELECT tenant_id, election_event_id, election_id, elegible_census,
                total_voters, total_voters_percent, blank_ballots, blank_ballots_percent
         FROM results_election",
            [],
            |row| {
                Ok(StoredElection {
                    tenant: row.get("tenant_id")?,
                    event: row.get("election_event_id")?,
                    election: row.get("election_id")?,
                    census: row.get("elegible_census")?,
                    voters: row.get("total_voters")?,
                    participation: row.get("total_voters_percent")?,
                    blank_ballots: row.get("blank_ballots")?,
                    blank_fraction: row.get("blank_ballots_percent")?,
                })
            },
        )
        .unwrap();
    assert_eq!(
        stored,
        StoredElection {
            tenant: "test-tenant".into(),
            event: "test-event".into(),
            election: ELECTION_ID.to_string(),
            census: 20,
            voters: 10,
            participation: 0.5,
            blank_ballots: 2,
            blank_fraction: 0.2,
        }
    );

    // Result rows must reference the event committed in the same transaction.
    let joined: i64 = database.query_row(
        "SELECT count(*) FROM results_election AS election
         JOIN results_event AS event ON election.results_event_id = event.id
         WHERE election.tenant_id = event.tenant_id AND election.election_event_id = event.election_event_id",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(joined, 1);
}

#[test]
fn a_database_write_failure_rolls_back_the_partial_results_event() {
    let input = tempdir().unwrap();
    let output = tempdir().unwrap();
    let source = Connection::open(input.path().join(DATABASE_FILENAME)).unwrap();
    // An incompatible copied schema forces a real SQL error after the results
    // event has been inserted. An early validation error would miss this bug.
    source
        .execute_batch(
            "CREATE TABLE results_election (unexpected TEXT);
                          INSERT INTO results_election VALUES ('keep this');",
        )
        .unwrap();
    drop(source);

    let error = export_results(input.path(), output.path(), CENSUS);
    assert!(error.is_err(), "the incompatible schema must fail");
    let output_database = Connection::open(output.path().join(DATABASE_FILENAME)).unwrap();
    let partial_event_tables: i64 = output_database
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'results_event'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        partial_event_tables, 0,
        "failure must roll back the newly created event table and its row"
    );

    let preserved: String = output_database
        .query_row("SELECT unexpected FROM results_election", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(preserved, "keep this");
    let source_database = Connection::open(input.path().join(DATABASE_FILENAME)).unwrap();
    assert_eq!(
        source_database
            .query_row::<String, _, _>("SELECT unexpected FROM results_election", [], |row| row
                .get(0))
            .unwrap(),
        "keep this"
    );
}

#[test]
fn a_count_beyond_the_results_database_rolls_back_the_results_event() {
    let input = tempdir().unwrap();
    let output = tempdir().unwrap();

    // The census fits u64 but not the database's i64 column.
    let error = export_results(input.path(), output.path(), u64::MAX)
        .expect_err("a census beyond i64 must fail the export");
    assert!(error.to_string().contains("census"), "{error}");

    // The results event is written before the election row, so only a
    // rollback keeps it out of the database.
    let database = Connection::open(output.path().join(DATABASE_FILENAME)).unwrap();
    let event_tables: i64 = database
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'results_event'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(event_tables, 0, "the failed export must commit nothing");
}

#[tokio::test]
async fn decoded_ballots_preserve_bytes_and_replace_only_the_matching_area() {
    let directory = tempdir().unwrap();
    let north = directory
        .path()
        .join("election__e1/contest__c1/area__north");
    let south = directory
        .path()
        .join("election__e1/contest__c1/area__south");
    fs::create_dir_all(&north).unwrap();
    fs::create_dir_all(&south).unwrap();
    fs::write(north.join(DECODED_BALLOTS_FILENAME), b"[ 1, 2 ]\n").unwrap();
    fs::write(south.join(DECODED_BALLOTS_FILENAME), b"[]").unwrap();
    fs::write(south.join("unrelated.txt"), b"not a ballot file").unwrap();

    let mut database = Connection::open_in_memory().unwrap();
    let transaction = database.transaction().unwrap();
    process_decoded_ballots(&transaction, directory.path())
        .await
        .unwrap();
    transaction.commit().unwrap();
    let read = |database: &Connection, area: &str| {
        database.query_row::<Vec<u8>, _, _>(
        "SELECT decoded_ballot_json FROM ballot WHERE election_id = ?1 AND contest_id = ?2 AND area_id = ?3",
        params!["e1", "c1", area], |row| row.get(0),
    ).unwrap()
    };
    assert_eq!(read(&database, "north"), b"[ 1, 2 ]\n");
    assert_eq!(read(&database, "south"), b"[]");

    fs::write(north.join(DECODED_BALLOTS_FILENAME), b"[3]").unwrap();
    let transaction = database.transaction().unwrap();
    process_decoded_ballots(&transaction, directory.path())
        .await
        .unwrap();
    transaction.commit().unwrap();
    assert_eq!(read(&database, "north"), b"[3]");
    assert_eq!(read(&database, "south"), b"[]");
    assert_eq!(
        database
            .query_row::<i64, _, _>("SELECT count(*) FROM ballot", [], |row| row.get(0))
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn decoded_ballots_without_an_area_fail_and_can_be_rolled_back() {
    let directory = tempdir().unwrap();
    let incomplete = directory.path().join("election__e1/contest__c1");
    fs::create_dir_all(&incomplete).unwrap();
    fs::write(incomplete.join(DECODED_BALLOTS_FILENAME), b"[]").unwrap();
    let mut database = Connection::open_in_memory().unwrap();
    let transaction = database.transaction().unwrap();
    assert!(process_decoded_ballots(&transaction, directory.path())
        .await
        .is_err());
    transaction.rollback().unwrap();

    let tables: i64 = database
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'ballot'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0);
}
