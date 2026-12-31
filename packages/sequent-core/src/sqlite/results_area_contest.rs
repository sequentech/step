// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::utils::{opt_f64, opt_json};
use crate::types::results::{ResultDocuments, ResultsAreaContest};
use anyhow::{anyhow, Result};
use rusqlite::{params, Transaction};
use serde_json::to_string;
use std::collections::HashMap;
use tracing::instrument;

/// Identifies a results_area_contest row within a results event: tenant,
/// election event, election, contest and area ids.
pub type AreaContestRowKey = (String, String, String, String, String);

#[instrument(err, skip_all)]
pub async fn create_results_area_contests_sqlite(
    sqlite_transaction: &Transaction<'_>,
    area_contests: Vec<ResultsAreaContest>,
) -> Result<Vec<ResultsAreaContest>> {
    sqlite_transaction.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS results_area_contest (
            id TEXT NOT NULL PRIMARY KEY,
            tenant_id TEXT NOT NULL,
            election_event_id TEXT NOT NULL,
            election_id TEXT NOT NULL,
            contest_id TEXT NOT NULL,
            area_id TEXT NOT NULL,
            results_event_id TEXT NOT NULL,
            elegible_census INTEGER,
            total_valid_votes INTEGER,
            explicit_invalid_votes INTEGER,
            implicit_invalid_votes INTEGER,
            total_blank_votes INTEGER,
            explicit_blank_votes INTEGER,
            implicit_blank_votes INTEGER,
            created_at TEXT DEFAULT (datetime('now')),
            last_updated_at TEXT DEFAULT (datetime('now')),
            labels TEXT,
            annotations TEXT,
            total_valid_votes_percent REAL,
            total_invalid_votes INTEGER,
            total_invalid_votes_percent REAL,
            explicit_invalid_votes_percent REAL,
            implicit_invalid_votes_percent REAL,
            total_blank_votes_percent REAL,
            explicit_blank_votes_percent REAL,
            implicit_blank_votes_percent REAL,
            total_votes INTEGER,
            total_votes_percent REAL,
            documents TEXT,
            total_auditable_votes INTEGER,
            total_auditable_votes_percent REAL
        );",
    )?;

    let mut insert = sqlite_transaction.prepare(
        "
        INSERT OR REPLACE INTO results_area_contest (
            id, tenant_id, election_event_id, election_id, contest_id,
            area_id, results_event_id, elegible_census, total_valid_votes,
            explicit_invalid_votes, implicit_invalid_votes, total_blank_votes,
            explicit_blank_votes, implicit_blank_votes, labels, annotations,
            total_valid_votes_percent, total_invalid_votes,
            total_invalid_votes_percent, explicit_invalid_votes_percent,
            implicit_invalid_votes_percent, total_blank_votes_percent,
            explicit_blank_votes_percent, implicit_blank_votes_percent,
            total_votes, total_votes_percent,
            total_auditable_votes, total_auditable_votes_percent
        ) VALUES (
            ?1,?2,?3,?4,?5,
            ?6,?7,?8,?9,?10,
            ?11,?12,?13,?14,?15,?16,
            ?17,?18,?19,?20,?21,?22,
            ?23,?24,?25,?26,?27,?28
        );",
    )?;

    for c in &area_contests {
        insert.execute(params![
            c.id,
            c.tenant_id,
            c.election_event_id,
            c.election_id,
            c.contest_id,
            c.area_id,
            c.results_event_id,
            c.elegible_census,
            c.total_valid_votes,
            c.explicit_invalid_votes,
            c.implicit_invalid_votes,
            c.total_blank_votes,
            c.explicit_blank_votes,
            c.implicit_blank_votes,
            opt_json(&c.labels),
            opt_json(&c.annotations),
            opt_f64(&c.total_valid_votes_percent),
            c.total_invalid_votes,
            opt_f64(&c.total_invalid_votes_percent),
            opt_f64(&c.explicit_invalid_votes_percent),
            opt_f64(&c.implicit_invalid_votes_percent),
            opt_f64(&c.total_blank_votes_percent),
            opt_f64(&c.explicit_blank_votes_percent),
            opt_f64(&c.implicit_blank_votes_percent),
            c.total_votes,
            opt_f64(&c.total_votes_percent),
            c.total_auditable_votes,
            opt_f64(&c.total_auditable_votes_percent),
        ])?;
    }

    Ok(area_contests)
}

#[instrument(err, skip_all)]
pub async fn update_results_area_contest_documents_sqlite(
    sqlite_transaction: &Transaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    election_id: &str,
    contest_id: &str,
    area_id: &str,
    documents: &ResultDocuments,
) -> Result<()> {
    let docs_json = to_string(documents)
        .map_err(|e| anyhow!("Failed to serialize documents to JSON: {}", e))?;

    let insert_count = sqlite_transaction.execute(
        "
        UPDATE results_area_contest
        SET documents = ?1
        WHERE 
            tenant_id = ?2
            AND results_event_id = ?3
            AND election_event_id = ?4
            AND election_id = ?5
            AND contest_id = ?6
            AND area_id = ?7
        ",
        params![
            docs_json,
            tenant_id,
            results_event_id,
            election_event_id,
            election_id,
            contest_id,
            area_id
        ],
    )?;

    match insert_count {
        1 => Ok(()),
        0 => Err(anyhow!("Rows not found in table results_area_contest")),
        count => Err(anyhow!(
            "Too many affected rows in table results_area_contest: {}",
            count
        )),
    }
}

/// The rowids of a results event's results_area_contest rows, by key. The
/// table has no index on these columns, so updating rows one by one through
/// them scans the whole table for each row; this reads it once.
#[instrument(err, skip_all)]
pub fn get_results_area_contest_rowids_sqlite(
    sqlite_transaction: &Transaction<'_>,
    results_event_id: &str,
) -> Result<HashMap<AreaContestRowKey, Vec<i64>>> {
    let mut statement = sqlite_transaction.prepare(
        "
        SELECT rowid, tenant_id, election_event_id, election_id, contest_id, area_id
        FROM results_area_contest
        WHERE results_event_id = ?1
        ",
    )?;
    let mut rowids: HashMap<AreaContestRowKey, Vec<i64>> = HashMap::new();
    let rows = statement.query_map(params![results_event_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            (
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ),
        ))
    })?;
    for row in rows {
        let (rowid, key) = row?;
        rowids.entry(key).or_default().push(rowid);
    }
    Ok(rowids)
}

/// Sets the documents of results_area_contest rows given by rowid.
#[instrument(err, skip_all)]
pub fn update_results_area_contest_documents_by_rowid_sqlite(
    sqlite_transaction: &Transaction<'_>,
    updates: &[(i64, &ResultDocuments)],
) -> Result<()> {
    let mut statement = sqlite_transaction.prepare_cached(
        "UPDATE results_area_contest SET documents = ?1 WHERE rowid = ?2",
    )?;
    for (rowid, documents) in updates {
        let docs_json = to_string(documents).map_err(|e| {
            anyhow!("Failed to serialize documents to JSON: {}", e)
        })?;
        let updated = statement.execute(params![docs_json, rowid])?;
        if updated != 1 {
            return Err(anyhow!(
                "Rows not found in table results_area_contest"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn area_contest(index: usize) -> ResultsAreaContest {
        ResultsAreaContest {
            id: format!("id-{index}"),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            contest_id: format!("contest-{}", index % 7),
            area_id: format!("area-{index}"),
            results_event_id: "results".to_string(),
            elegible_census: Some(index as i64),
            total_valid_votes: None,
            explicit_invalid_votes: None,
            implicit_invalid_votes: None,
            total_blank_votes: None,
            explicit_blank_votes: None,
            implicit_blank_votes: None,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            total_valid_votes_percent: None,
            total_invalid_votes: None,
            total_invalid_votes_percent: None,
            explicit_invalid_votes_percent: None,
            implicit_invalid_votes_percent: None,
            total_blank_votes_percent: None,
            explicit_blank_votes_percent: None,
            implicit_blank_votes_percent: None,
            total_votes: None,
            total_votes_percent: None,
            documents: None,
            total_auditable_votes: None,
            total_auditable_votes_percent: None,
        }
    }

    fn documents(index: usize) -> ResultDocuments {
        ResultDocuments {
            json: Some(format!("json-{index}")),
            html: Some(format!("html-{index}")),
            ..Default::default()
        }
    }

    fn table_contents(
        connection: &Connection,
    ) -> Vec<(String, Option<String>)> {
        connection
            .prepare(
                "SELECT id, documents FROM results_area_contest ORDER BY rowid",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    async fn database(count: usize) -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        let transaction = connection.transaction().unwrap();
        create_results_area_contests_sqlite(
            &transaction,
            (0..count).map(area_contest).collect(),
        )
        .await
        .unwrap();
        transaction.commit().unwrap();
        connection
    }

    async fn update_by_rowid(connection: &mut Connection, count: usize) {
        let transaction = connection.transaction().unwrap();
        let rowids =
            get_results_area_contest_rowids_sqlite(&transaction, "results")
                .unwrap();
        let all_documents: Vec<ResultDocuments> =
            (0..count).map(documents).collect();
        let updates: Vec<(i64, &ResultDocuments)> = (0..count)
            .map(|index| {
                let row = area_contest(index);
                let key = (
                    row.tenant_id,
                    row.election_event_id,
                    row.election_id,
                    row.contest_id,
                    row.area_id,
                );
                (rowids[&key][0], &all_documents[index])
            })
            .collect();
        update_results_area_contest_documents_by_rowid_sqlite(
            &transaction,
            &updates,
        )
        .unwrap();
        transaction.commit().unwrap();
    }

    #[tokio::test]
    async fn updating_by_rowid_writes_what_updating_by_key_writes() {
        let count = 50;
        let mut by_key = database(count).await;
        let transaction = by_key.transaction().unwrap();
        for index in 0..count {
            let row = area_contest(index);
            update_results_area_contest_documents_sqlite(
                &transaction,
                &row.tenant_id,
                &row.results_event_id,
                &row.election_event_id,
                &row.election_id,
                &row.contest_id,
                &row.area_id,
                &documents(index),
            )
            .await
            .unwrap();
        }
        transaction.commit().unwrap();

        let mut by_rowid = database(count).await;
        update_by_rowid(&mut by_rowid, count).await;

        assert_eq!(table_contents(&by_key), table_contents(&by_rowid));
    }

    /// Updating 50,000 rows by key scans the table once per row (about
    /// 1.25e9 row reads); by rowid it is one scan and 50,000 lookups.
    #[tokio::test]
    async fn updating_every_row_does_not_scan_the_table_per_row() {
        let count = 50_000;
        let mut connection = database(count).await;
        let started = std::time::Instant::now();
        update_by_rowid(&mut connection, count).await;
        let elapsed = started.elapsed();
        println!("updated {count} rows by rowid in {elapsed:?}");
        assert!(elapsed < std::time::Duration::from_secs(30), "{elapsed:?}");

        let sample = 200;
        let transaction = connection.transaction().unwrap();
        let started = std::time::Instant::now();
        for index in 0..sample {
            let row = area_contest(index);
            update_results_area_contest_documents_sqlite(
                &transaction,
                &row.tenant_id,
                &row.results_event_id,
                &row.election_event_id,
                &row.election_id,
                &row.contest_id,
                &row.area_id,
                &documents(index),
            )
            .await
            .unwrap();
        }
        println!(
            "by key: {sample} rows in {:?}, about {:?} for all",
            started.elapsed(),
            started.elapsed() * (count / sample) as u32
        );
    }
}
