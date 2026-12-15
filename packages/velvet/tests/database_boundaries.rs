// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Exercise the real SQLite writer and its transaction boundary: a count the
//! results database cannot store must fail the export without committing a
//! partial results event.

use rusqlite::Connection;
use tempfile::tempdir;
use velvet::pipes::generate_db::{populate_results_tables, PipeConfigGenerateDatabase};
use velvet::pipes::generate_reports::ElectionReportDataComputed;

const DATABASE_FILENAME: &str = "results.db";

#[test]
fn a_count_beyond_the_results_database_rolls_back_the_results_event() {
    let input = tempdir().expect("input directory");
    let output = tempdir().expect("output directory");
    let config = PipeConfigGenerateDatabase {
        include_decoded_ballots: false,
        tenant_id: "test-tenant".into(),
        election_event_id: "test-event".into(),
        database_filename: DATABASE_FILENAME.into(),
    };
    // The census fits u64 but not the database's i64 column.
    let election = ElectionReportDataComputed {
        election_id: "council".into(),
        area: None,
        census: u64::MAX,
        total_votes: 10,
        blank_ballots: None,
        reports: vec![],
    };

    let error = populate_results_tables(input.path(), output.path(), vec![election], &config)
        .expect_err("a census beyond i64 must fail the export");
    assert!(error.to_string().contains("census"), "{error}");

    // The results event is written before the election row, so only a
    // rollback keeps it out of the database.
    let database =
        Connection::open(output.path().join(DATABASE_FILENAME)).expect("results database");
    let event_tables: i64 = database
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'results_event'",
            [],
            |row| row.get(0),
        )
        .expect("schema query");
    assert_eq!(event_tables, 0, "the failed export must commit nothing");
}
