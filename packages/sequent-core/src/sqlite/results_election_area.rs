// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::utils::{ensure_column, opt_f64};
use crate::types::results::ResultDocuments;
use anyhow::{anyhow, Result};
use ordered_float::NotNan;
use rusqlite::{params, Transaction};
use serde_json::to_string;
use tracing::instrument;

/// One results_election_area row to insert.
pub struct ResultsElectionAreaSqliteRow<'a> {
    pub tenant_id: &'a str,
    pub results_event_id: &'a str,
    pub election_event_id: &'a str,
    pub election_id: &'a str,
    pub area_id: &'a str,
    pub area_name: &'a str,
    /// None stores SQL NULL: the tally rendered no report for the area.
    pub documents: Option<&'a ResultDocuments>,
    pub blank_ballots: Option<i64>,
    pub blank_ballots_percent: Option<NotNan<f64>>,
}

#[instrument(err, skip_all)]
pub async fn create_results_election_area_sqlite(
    sqlite_transaction: &Transaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
    area_name: &str,
    documents: &ResultDocuments,
    blank_ballots: Option<i64>,
    blank_ballots_percent: Option<NotNan<f64>>,
) -> Result<()> {
    create_results_election_areas_sqlite(
        sqlite_transaction,
        &[ResultsElectionAreaSqliteRow {
            tenant_id,
            results_event_id,
            election_event_id,
            election_id,
            area_id,
            area_name,
            documents: Some(documents),
            blank_ballots,
            blank_ballots_percent,
        }],
    )
}

/// Inserts results_election_area rows, creating or migrating the table
/// once for all of them.
#[instrument(err, skip_all)]
pub fn create_results_election_areas_sqlite(
    sqlite_transaction: &Transaction<'_>,
    rows: &[ResultsElectionAreaSqliteRow<'_>],
) -> Result<()> {
    sqlite_transaction.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS results_election_area (
            id TEXT NOT NULL PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
            tenant_id TEXT NOT NULL,
            election_event_id TEXT NOT NULL,
            election_id TEXT NOT NULL,
            area_id TEXT NOT NULL,
            results_event_id TEXT NOT NULL,
            created_at TEXT DEFAULT (datetime('now')),
            last_updated_at TEXT DEFAULT (datetime('now')),
            documents TEXT,
            name TEXT,
            blank_ballots INTEGER,
            blank_ballots_percent REAL
        );",
    )?;
    // Migrate pre-existing databases (e.g. a results.db copied forward from
    // a report generated before these columns existed) that the CREATE
    // TABLE IF NOT EXISTS above won't touch.
    ensure_column(
        sqlite_transaction,
        "results_election_area",
        "blank_ballots",
        "INTEGER",
    )?;
    ensure_column(
        sqlite_transaction,
        "results_election_area",
        "blank_ballots_percent",
        "REAL",
    )?;

    let mut insert = sqlite_transaction.prepare(
        "
        INSERT OR REPLACE INTO results_election_area (
            tenant_id, election_event_id, election_id, area_id ,results_event_id,
            name, documents, blank_ballots, blank_ballots_percent
        ) VALUES (
            ?1,?2,?3,?4,?5,
            ?6,?7,?8,?9
        );",
    )?;

    for row in rows {
        let docs_json =
            row.documents.map(to_string).transpose().map_err(|e| {
                anyhow!("Failed to serialize documents to JSON: {}", e)
            })?;

        insert.execute(params![
            row.tenant_id,
            row.election_event_id,
            row.election_id,
            row.area_id,
            row.results_event_id,
            row.area_name,
            docs_json,
            row.blank_ballots,
            opt_f64(&row.blank_ballots_percent),
        ])?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[tokio::test]
    async fn migrates_pre_existing_table_missing_blank_ballots_columns() {
        let mut connection = Connection::open_in_memory().unwrap();

        // Simulate a results.db produced before blank_ballots existed: the
        // table is already there, without the new columns.
        connection
            .execute_batch(
                "
                CREATE TABLE results_election_area (
                    id TEXT NOT NULL PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))),
                    tenant_id TEXT NOT NULL,
                    election_event_id TEXT NOT NULL,
                    election_id TEXT NOT NULL,
                    area_id TEXT NOT NULL,
                    results_event_id TEXT NOT NULL,
                    created_at TEXT DEFAULT (datetime('now')),
                    last_updated_at TEXT DEFAULT (datetime('now')),
                    documents TEXT,
                    name TEXT
                );
                ",
            )
            .unwrap();

        let transaction = connection.transaction().unwrap();

        create_results_election_area_sqlite(
            &transaction,
            "tenant-1",
            "results-1",
            "event-1",
            "election-1",
            "area-1",
            "Area 1",
            &ResultDocuments::default(),
            Some(2),
            None,
        )
        .await
        .expect(
            "migration + insert against a pre-existing table should succeed",
        );

        transaction.commit().unwrap();

        let blank_ballots: Option<i64> = connection
            .query_row(
                "SELECT blank_ballots FROM results_election_area WHERE area_id = 'area-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(blank_ballots, Some(2));
    }

    #[test]
    fn an_area_without_documents_stores_null_and_one_with_documents_json() {
        let mut connection = Connection::open_in_memory().unwrap();
        let transaction = connection.transaction().unwrap();
        let empty = ResultDocuments::default();
        let row = |area_id, documents| ResultsElectionAreaSqliteRow {
            tenant_id: "tenant-1",
            results_event_id: "results-1",
            election_event_id: "event-1",
            election_id: "election-1",
            area_id,
            area_name: "Area",
            documents,
            blank_ballots: None,
            blank_ballots_percent: None,
        };
        create_results_election_areas_sqlite(
            &transaction,
            &[row("not-rendered", None), row("rendered", Some(&empty))],
        )
        .unwrap();
        transaction.commit().unwrap();

        let documents = |area_id: &str| -> Option<String> {
            connection
                .query_row(
                    "SELECT documents FROM results_election_area WHERE area_id = ?1",
                    [area_id],
                    |row| row.get(0),
                )
                .unwrap()
        };
        assert_eq!(documents("not-rendered"), None);
        // The same text as before documents could be absent.
        assert_eq!(documents("rendered"), Some(to_string(&empty).unwrap()));
    }
}
