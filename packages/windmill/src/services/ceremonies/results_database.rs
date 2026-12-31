// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::fs;
use std::path::Path;
use tempfile::NamedTempFile;
use tracing::{instrument, warn};

/// Smaller databases take less time to download whole than to read in parts.
const MIN_BYTES_TO_READ_IN_PARTS: u64 = 16 * 1024 * 1024;

/// Written in the `user_version` of the database, where the admin portal looks for it.
const READABLE_IN_PARTS: i32 = 1;

/// The largest page of SQLite. A database that is read in parts takes a request for
/// each page, so the fewer the better.
const PAGE_BYTES: i32 = 65536;

/// The indexes that let the queries of the admin portal find their rows, or all the
/// columns they need, without reading the whole table.
const INDEXES: [(&str, &str); 4] = [
    ("area", "CREATE INDEX area_names ON area (id, name)"),
    (
        "results_area_contest",
        "CREATE INDEX results_area_contest_by_contest
            ON results_area_contest (contest_id, area_id)",
    ),
    (
        "results_area_contest_candidate",
        "CREATE INDEX results_area_contest_candidate_by_contest
            ON results_area_contest_candidate (contest_id, area_id)",
    ),
    (
        "results_election_area",
        "CREATE INDEX results_election_area_with_documents
            ON results_election_area (election_id) WHERE documents IS NOT NULL",
    ),
];

/// Rewrites a large results database so that the admin portal can read only the parts
/// it shows. The portal downloads any other whole, so a failure doesn't stop the tally.
#[instrument(skip_all)]
pub fn prepare_to_read_in_parts(database_path: &Path) {
    if let Err(error) = rewrite_if_large(database_path) {
        warn!("The results database can only be downloaded whole: {error:#}");
    }
}

fn rewrite_if_large(database_path: &Path) -> Result<()> {
    let bytes = fs::metadata(database_path)
        .context("Failed to get the size of the results database")?
        .len();
    if bytes < MIN_BYTES_TO_READ_IN_PARTS {
        return Ok(());
    }
    rewrite_to_read_in_parts(database_path)
}

/// Copies the database with the rows of each table together, adds the indexes to the
/// copy, and only then replaces the original with it.
#[instrument(skip_all)]
fn rewrite_to_read_in_parts(database_path: &Path) -> Result<()> {
    let folder = database_path
        .parent()
        .ok_or_else(|| anyhow!("The results database has no folder"))?;
    let copy = NamedTempFile::new_in(folder)?;
    let copy_path = copy
        .path()
        .to_str()
        .ok_or_else(|| anyhow!("The path of the copy is not valid text"))?;

    let original = Connection::open_with_flags(database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    original.pragma_update(None, "page_size", PAGE_BYTES)?;
    original
        .execute("VACUUM INTO ?1", params![copy_path])
        .context("Failed to copy the results database")?;

    let mut connection = Connection::open(copy.path())?;
    let transaction = connection.transaction()?;
    for (table, create_index) in INDEXES {
        if table_exists(&transaction, table)? {
            transaction
                .execute(create_index, [])
                .with_context(|| format!("Failed to index {table}"))?;
        }
    }
    transaction.pragma_update(None, "user_version", READABLE_IN_PARTS)?;
    transaction.commit()?;
    connection.close().map_err(|(_, error)| error)?;

    copy.persist(database_path)
        .context("Failed to replace the results database")?;
    Ok(())
}

fn table_exists(connection: &Connection, table: &str) -> Result<bool> {
    let found = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table],
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::types::Value;
    use sequent_core::sqlite::area::create_area_sqlite;
    use sequent_core::sqlite::results_area_contest::create_results_area_contests_sqlite;
    use sequent_core::sqlite::results_area_contest_candidate::create_results_area_contest_candidates_sqlite;
    use sequent_core::sqlite::results_election_area::create_results_election_area_sqlite;
    use sequent_core::types::results::ResultDocuments;
    use std::path::PathBuf;
    use tempfile::{tempdir, TempDir};

    const AREA_COUNT: usize = 300;

    fn new_database() -> Result<(TempDir, PathBuf)> {
        let folder = tempdir()?;
        let path = folder.path().join("results.db");
        Ok((folder, path))
    }

    async fn write_results(path: &Path) -> Result<()> {
        let mut connection = Connection::open(path)?;
        let transaction = connection.transaction()?;
        create_area_sqlite(&transaction, vec![]).await?;
        create_results_area_contests_sqlite(&transaction, vec![]).await?;
        create_results_area_contest_candidates_sqlite(&transaction, vec![]).await?;

        for number in 0..AREA_COUNT {
            // The identifiers don't follow the order of the rows.
            let area_id = format!("area-{:03}", (number * 7) % AREA_COUNT);
            let name = format!("Area number {number}");
            transaction.execute(
                "INSERT INTO area (id, tenant_id, election_event_id, name, annotations)
                    VALUES (?1, 'tenant', 'event', ?2, ?3)",
                params![area_id, name, "annotation ".repeat(50)],
            )?;
            for contest_id in ["contest-a", "contest-b"] {
                transaction.execute(
                    "INSERT INTO results_area_contest (id, tenant_id, election_event_id,
                        election_id, contest_id, area_id, results_event_id, total_votes)
                        VALUES (?1, 'tenant', 'event', 'election', ?2, ?3, 'results', ?4)",
                    params![
                        format!("{contest_id}-{area_id}"),
                        contest_id,
                        area_id,
                        number
                    ],
                )?;
                for candidate_id in ["candidate-1", "candidate-2"] {
                    transaction.execute(
                        "INSERT INTO results_area_contest_candidate (id, tenant_id,
                            election_event_id, election_id, contest_id, area_id, candidate_id,
                            results_event_id, cast_votes)
                            VALUES (?1, 'tenant', 'event', 'election', ?2, ?3, ?4, 'results', ?5)",
                        params![
                            format!("{contest_id}-{area_id}-{candidate_id}"),
                            contest_id,
                            area_id,
                            candidate_id,
                            number
                        ],
                    )?;
                }
            }
            create_results_election_area_sqlite(
                &transaction,
                "tenant",
                "results",
                "event",
                "election",
                &area_id,
                &name,
                &ResultDocuments::default(),
                None,
                None,
            )
            .await?;
        }
        transaction.commit()?;
        Ok(())
    }

    fn rows(connection: &Connection, query: &str) -> Result<Vec<Vec<Value>>> {
        let mut statement = connection.prepare(query)?;
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |row| {
                (0..columns).map(|column| row.get(column)).collect()
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    fn rows_of_every_table(path: &Path) -> Result<Vec<Vec<Vec<Value>>>> {
        let connection = Connection::open(path)?;
        INDEXES
            .iter()
            .map(|(table, _)| rows(&connection, &format!("SELECT * FROM {table} NOT INDEXED")))
            .collect()
    }

    fn pragma(path: &Path, name: &str) -> Result<i32> {
        Ok(Connection::open(path)?.pragma_query_value(None, name, |row| row.get(0))?)
    }

    fn plan(path: &Path, query: &str) -> Result<String> {
        let connection = Connection::open(path)?;
        let steps = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {query}"))?
            .query_map([], |row| row.get::<_, String>("detail"))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(steps.join("; "))
    }

    #[tokio::test]
    async fn keeps_every_row_in_the_same_order() -> Result<()> {
        let (_folder, path) = new_database()?;
        write_results(&path).await?;
        let original = rows_of_every_table(&path)?;

        rewrite_to_read_in_parts(&path)?;

        assert_eq!(original[0].len(), AREA_COUNT);
        assert_eq!(rows_of_every_table(&path)?, original);
        Ok(())
    }

    #[tokio::test]
    async fn marks_the_database_and_enlarges_its_pages() -> Result<()> {
        let (folder, path) = new_database()?;
        write_results(&path).await?;
        assert_eq!(pragma(&path, "user_version")?, 0);

        rewrite_to_read_in_parts(&path)?;

        assert_eq!(pragma(&path, "user_version")?, READABLE_IN_PARTS);
        assert_eq!(pragma(&path, "page_size")?, PAGE_BYTES);
        assert_eq!(fs::read_dir(folder.path())?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn the_queries_of_the_portal_use_the_indexes() -> Result<()> {
        let (_folder, path) = new_database()?;
        write_results(&path).await?;

        rewrite_to_read_in_parts(&path)?;

        for (query, index) in [
            (
                "SELECT id, name FROM area ORDER BY +rowid",
                "SCAN area USING COVERING INDEX area_names",
            ),
            (
                "SELECT DISTINCT area_id FROM results_area_contest WHERE contest_id IN ('c', 'd')",
                "USING COVERING INDEX results_area_contest_by_contest (contest_id=?)",
            ),
            (
                "SELECT * FROM results_area_contest WHERE contest_id = 'c' AND area_id = 'a'
                    AND election_id = 'e'",
                "USING INDEX results_area_contest_by_contest (contest_id=? AND area_id=?)",
            ),
            (
                "SELECT * FROM results_area_contest_candidate WHERE contest_id = 'c'
                    AND area_id = 'a' AND election_id = 'e'",
                "USING INDEX results_area_contest_candidate_by_contest (contest_id=? AND area_id=?)",
            ),
            (
                "SELECT * FROM results_election_area WHERE results_event_id = 'r'
                    AND documents IS NOT NULL",
                "USING INDEX results_election_area_with_documents",
            ),
        ] {
            let plan = plan(&path, query)?;
            assert!(plan.contains(index), "{query}: {plan}");
        }
        Ok(())
    }

    #[test]
    fn skips_the_tables_that_the_database_does_not_have() -> Result<()> {
        let (_folder, path) = new_database()?;
        Connection::open(&path)?.execute_batch(
            "CREATE TABLE area (id TEXT PRIMARY KEY, name TEXT);
            INSERT INTO area VALUES ('area', 'Area')",
        )?;

        rewrite_to_read_in_parts(&path)?;

        assert_eq!(pragma(&path, "user_version")?, READABLE_IN_PARTS);
        Ok(())
    }

    #[tokio::test]
    async fn leaves_a_small_database_as_it_is() -> Result<()> {
        let (_folder, path) = new_database()?;
        write_results(&path).await?;
        let original = fs::read(&path)?;

        prepare_to_read_in_parts(&path);

        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }

    #[test]
    fn a_failure_leaves_the_original() -> Result<()> {
        let (folder, path) = new_database()?;
        let original = vec![1; MIN_BYTES_TO_READ_IN_PARTS as usize];
        fs::write(&path, &original)?;

        prepare_to_read_in_parts(&path);

        assert!(rewrite_to_read_in_parts(&path).is_err());
        assert!(fs::read(&path)? == original);
        assert_eq!(fs::read_dir(folder.path())?.count(), 1);
        Ok(())
    }
}
