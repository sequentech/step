// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The compact layout of a results database.
//!
//! A tally writes a row for each area of a contest and for each of its candidates there,
//! and every row repeats the same identifiers as text. In the compact layout, the table
//! `stored_id` has each identifier once, with a number, and the rows have the numbers.
//! Views with the names and the columns of the original tables give the same rows, so both
//! layouts are read with the same queries.

use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, Transaction};
use sequent_core::types::results::EXTENDED_METRICS;
use std::fs;
use std::path::Path;
use tempfile::NamedTempFile;
use tracing::{info, instrument, warn};
use velvet::pipes::do_tally::ExtendedMetricsContest;

const AREA: &str = "area";
const RESULTS_AREA_CONTEST: &str = "results_area_contest";
const RESULTS_ELECTION_AREA: &str = "results_election_area";
const ID: &str = "id";
const PARENT_ID: &str = "parent_id";
const NAME: &str = "name";
const ANNOTATIONS: &str = "annotations";
const VOTES_BY_CHANNEL: &str = "votes_by_channel";

/// A table that the compact layout replaces with a stored one and a view.
struct CompactTable {
    name: &'static str,
    stored_name: &'static str,
    /// The identifiers that make a row unique. The stored rows are in their order.
    key: &'static [&'static str],
}

const COMPACT_TABLES: [CompactTable; 4] = [
    CompactTable {
        name: AREA,
        stored_name: "stored_area",
        key: &[ID],
    },
    CompactTable {
        name: RESULTS_AREA_CONTEST,
        stored_name: "stored_area_contest",
        key: &["contest_id", "area_id"],
    },
    CompactTable {
        name: "results_area_contest_candidate",
        stored_name: "stored_area_contest_candidate",
        key: &["contest_id", "area_id", "candidate_id"],
    },
    CompactTable {
        name: RESULTS_ELECTION_AREA,
        stored_name: "stored_election_area",
        key: &["election_id", "area_id"],
    },
];

/// The areas have the order of the tally's reports, by lowercase name, because the results
/// website lists them in the order of the rows.
const STORE_IDENTIFIERS: &str = "
    CREATE TABLE stored_id (number INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE);
    INSERT OR IGNORE INTO stored_id (id)
        SELECT election_id FROM original_results_area_contest ORDER BY rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT election_id FROM original_results_election_area ORDER BY rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT contest_id FROM original_results_area_contest ORDER BY rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT candidate_id FROM original_results_area_contest_candidate ORDER BY rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT id FROM original_area ORDER BY name COLLATE lowercase, rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT area_id FROM original_results_election_area ORDER BY rowid;
    INSERT OR IGNORE INTO stored_id (id)
        SELECT parent_id FROM original_area WHERE parent_id IS NOT NULL ORDER BY rowid;
";

/// The columns, besides the key, that have an identifier.
const OTHER_IDENTIFIERS: [&str; 2] = ["election_id", PARENT_ID];

/// The columns with the same value in every row, because a database has one results event.
const COMMON_COLUMNS: [(&str, &str); 3] = [
    ("tenant_id", "(SELECT tenant_id FROM results_event)"),
    (
        "election_event_id",
        "(SELECT election_event_id FROM results_event)",
    ),
    ("results_event_id", "(SELECT id FROM results_event)"),
];

/// They only say when each row was written. The compact layout leaves them empty.
const TIMESTAMPS: [&str; 2] = ["created_at", "last_updated_at"];

/// Rewrites a results database in the compact layout. Every reader accepts both layouts, so
/// a failure is only logged, and the database stays as it was.
#[instrument(skip_all)]
pub fn compact_results_database(database_path: &Path) {
    match rewrite(database_path) {
        Ok((original_bytes, compact_bytes)) => {
            info!(
                original_bytes,
                compact_bytes, "Compacted the results database"
            );
        }
        Err(error) => warn!("The results database could not be compacted: {error:#}"),
    }
}

/// The names of the tables of a results database, which are the same in both layouts.
pub fn results_table_names(connection: &Connection) -> Result<Vec<String>> {
    let names = connection
        .prepare(
            "SELECT name FROM sqlite_master
            WHERE type IN ('table', 'view') AND name NOT GLOB 'stored_*' ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}

/// Rewrites a copy, and replaces the database with it only when nothing has failed. Returns
/// the size of the database before and after.
fn rewrite(database_path: &Path) -> Result<(u64, u64)> {
    let folder = database_path
        .parent()
        .context("The results database has no folder")?;
    let copy = NamedTempFile::new_in(folder).context("Failed to create the copy")?;
    let original_bytes =
        fs::copy(database_path, copy.path()).context("Failed to copy the results database")?;

    rewrite_copy(copy.path())?;

    let compact_bytes = fs::metadata(copy.path())?.len();
    copy.persist(database_path)
        .context("Failed to replace the results database")?;
    Ok((original_bytes, compact_bytes))
}

fn rewrite_copy(copy_path: &Path) -> Result<()> {
    let mut connection = Connection::open(copy_path)?;
    // If anything fails, the copy is discarded, so it needs no journal and no flushes to the disk.
    connection.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF")?;
    connection.create_collation("lowercase", |left, right| {
        left.to_lowercase().cmp(&right.to_lowercase())
    })?;

    let transaction = connection.transaction()?;
    for CompactTable { name, .. } in &COMPACT_TABLES {
        transaction.execute_batch(&format!("ALTER TABLE {name} RENAME TO original_{name}"))?;
    }
    transaction
        .execute_batch(STORE_IDENTIFIERS)
        .context("Failed to store the identifiers")?;
    for table in &COMPACT_TABLES {
        compact(&transaction, table)
            .with_context(|| format!("Failed to compact the table {}", table.name))?;
    }
    for CompactTable { name, .. } in &COMPACT_TABLES {
        transaction.execute_batch(&format!("DROP TABLE original_{name}"))?;
    }
    transaction.commit()?;

    connection
        .execute_batch("VACUUM")
        .context("Failed to give back the free space")?;
    Ok(())
}

/// Writes the stored table and the view of an original table.
fn compact(transaction: &Transaction<'_>, table: &CompactTable) -> Result<()> {
    let CompactTable {
        name,
        stored_name,
        key,
    } = *table;
    let mut stored = StoredColumns::default();
    let mut view = Vec::new();
    let mut original_joins = String::new();
    let mut stored_joins = String::new();
    let mut compared = Vec::new();

    for OriginalColumn {
        name: column,
        kind,
        has_values,
    } in original_columns(transaction, name)?
    {
        let column = column.as_str();
        let common = COMMON_COLUMNS.iter().find(|(common, _)| *common == column);
        let expression = if key.contains(&column) || OTHER_IDENTIFIERS.contains(&column) {
            let number = number_of(column);
            // Only the parent of an area can be missing.
            let join = if column == PARENT_ID {
                "LEFT JOIN"
            } else {
                "JOIN"
            };
            original_joins +=
                &format!(" {join} stored_id AS {column} ON {column}.id = original.{column}");
            stored_joins +=
                &format!(" {join} stored_id AS {column} ON {column}.number = stored.{number}");
            stored.push(&number, "INTEGER", format!("{column}.number"));
            format!("{column}.id")
        } else if column == ID {
            let numbers: Vec<String> = key
                .iter()
                .map(|column| format!("stored.{}", number_of(column)))
                .collect();
            numbers.join(" || '-' || ")
        } else if let Some((_, value)) = common {
            value.to_string()
        } else if !has_values || TIMESTAMPS.contains(&column) {
            "NULL".to_string()
        } else if name == RESULTS_AREA_CONTEST && column == ANNOTATIONS {
            store_annotations(&mut stored)?
        } else if name == RESULTS_ELECTION_AREA && column == NAME {
            // It repeats the name of the area.
            let name_of =
                |number: &str| format!("(SELECT name FROM stored_area WHERE number = {number})");
            stored.push(
                NAME,
                "TEXT",
                format!("NULLIF(original.name, {})", name_of("area_id.number")),
            );
            format!("COALESCE(stored.name, {})", name_of("stored.area_number"))
        } else if column.ends_with("_percent") {
            // Most are 0 or 1. Those take 8 bytes in a REAL column of a table without row
            // identifiers, and none in a NUMERIC one.
            stored.push(column, "NUMERIC", format!("original.{column}"));
            format!("CAST(stored.{column} AS REAL)")
        } else {
            stored.push(column, &kind, format!("original.{column}"));
            format!("stored.{column}")
        };
        view.push(format!("{expression} AS {column}"));
        if !TIMESTAMPS.contains(&column) && (column != ID || key.contains(&ID)) {
            compared.push(format!("compact.{column} IS original.{column}"));
        }
    }

    let primary_key: Vec<String> = key.iter().map(|column| number_of(column)).collect();
    let primary_key = primary_key.join(", ");
    transaction.execute_batch(&format!(
        "CREATE TABLE {stored_name} ({definitions}, PRIMARY KEY ({primary_key})) WITHOUT ROWID;
        INSERT INTO {stored_name}
            SELECT {values} FROM original_{name} AS original{original_joins} ORDER BY {primary_key};
        CREATE VIEW {name} AS SELECT {view} FROM {stored_name} AS stored{stored_joins};",
        definitions = stored.definitions.join(", "),
        values = stored.values.join(", "),
        view = view.join(", "),
    ))?;

    check_same_rows(transaction, table, &compared.join(" AND "))
}

/// The name of the stored column with the number of an identifier.
fn number_of(column: &str) -> String {
    format!("{}number", column.trim_end_matches(ID))
}

/// The columns of a stored table, with their values from the original row.
#[derive(Default)]
struct StoredColumns {
    definitions: Vec<String>,
    values: Vec<String>,
}

impl StoredColumns {
    fn push(&mut self, name: &str, kind: &str, value: String) {
        self.definitions.push(format!("{name} {kind}"));
        self.values.push(format!("{value} AS {name}"));
    }
}

/// Stores the metrics in the annotations of a contest as numbers. The text is stored too
/// only if it isn't the one that the tally writes for those numbers, as when it has more in
/// it. Returns the annotations from the stored row.
fn store_annotations(stored: &mut StoredColumns) -> Result<String> {
    let metrics = serde_json::to_value(ExtendedMetricsContest::default())?;
    let metrics: Vec<&String> = metrics
        .as_object()
        .context("The metrics are not an object")?
        .keys()
        .collect();
    let first_metric = metrics.first().context("There are no metrics")?;

    let in_original =
        |metric: &str| format!("original.{ANNOTATIONS} ->> '$.{EXTENDED_METRICS}.{metric}'");
    let in_stored = |metric: &str| format!("stored.metric_{metric}");
    for metric in &metrics {
        stored.push(&format!("metric_{metric}"), "INTEGER", in_original(metric));
    }
    stored.push(
        &format!("metric_{VOTES_BY_CHANNEL}"),
        "TEXT",
        in_original(VOTES_BY_CHANNEL),
    );
    stored.push(
        ANNOTATIONS,
        "TEXT",
        format!(
            "NULLIF(original.{ANNOTATIONS}, {})",
            annotations_of(&metrics, in_original)
        ),
    );
    Ok(format!(
        "CASE WHEN stored.{ANNOTATIONS} IS NULL AND {} IS NOT NULL THEN {}
            ELSE stored.{ANNOTATIONS} END",
        in_stored(first_metric),
        annotations_of(&metrics, in_stored)
    ))
}

/// The text of annotations that only have metrics.
fn annotations_of(metrics: &[&String], value: impl Fn(&str) -> String) -> String {
    let members: Vec<String> = metrics
        .iter()
        .map(|metric| format!("'{metric}', {}", value(metric)))
        .collect();
    let members = members.join(", ");
    let annotations = format!("json_object('{EXTENDED_METRICS}', json_object({members}))");
    let votes_by_channel = value(VOTES_BY_CHANNEL);
    format!(
        "CASE WHEN {votes_by_channel} IS NULL THEN {annotations}
            ELSE json_set({annotations}, '$.{EXTENDED_METRICS}.{VOTES_BY_CHANNEL}',
                json({votes_by_channel})) END"
    )
}

struct OriginalColumn {
    name: String,
    kind: String,
    /// Whether any row has a value in it.
    has_values: bool,
}

fn original_columns(transaction: &Transaction<'_>, table: &str) -> Result<Vec<OriginalColumn>> {
    let mut columns: Vec<OriginalColumn> = transaction
        .prepare("SELECT name, type FROM pragma_table_info(?1)")?
        .query_map([format!("original_{table}")], |row| {
            Ok(OriginalColumn {
                name: row.get(0)?,
                kind: row.get(1)?,
                has_values: false,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let have_values: Vec<String> = columns
        .iter()
        .map(|column| format!("COUNT({}) > 0", column.name))
        .collect();
    let query = format!("SELECT {} FROM original_{table}", have_values.join(", "));
    transaction.query_row(&query, [], |row| {
        for (index, column) in columns.iter_mut().enumerate() {
            column.has_values = row.get(index)?;
        }
        Ok(())
    })?;
    Ok(columns)
}

/// Checks that the view of a table gives all its rows, with the same values.
fn check_same_rows(
    transaction: &Transaction<'_>,
    table: &CompactTable,
    has_same_values: &str,
) -> Result<()> {
    let CompactTable { name, key, .. } = table;
    let is_same_row: Vec<String> = key
        .iter()
        .map(|column| format!("compact.{column} = original.{column}"))
        .collect();
    let (original, compact, same): (i64, i64, i64) = transaction.query_row(
        &format!(
            "SELECT
                (SELECT COUNT(*) FROM original_{name}),
                (SELECT COUNT(*) FROM {name}),
                (SELECT COUNT(*) FROM original_{name} AS original
                    JOIN {name} AS compact ON {} WHERE {has_same_values})",
            is_same_row.join(" AND ")
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    ensure!(
        original == compact && original == same,
        "Of {original} rows, the view has {compact}, and {same} have the same values"
    );
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rusqlite::types::Value as SqlValue;
    use sequent_core::sqlite::area::create_area_sqlite;
    use sequent_core::sqlite::results_area_contest::{
        create_results_area_contests_sqlite, update_results_area_contest_documents_sqlite,
    };
    use sequent_core::sqlite::results_area_contest_candidate::create_results_area_contest_candidates_sqlite;
    use sequent_core::sqlite::results_election_area::create_results_election_area_sqlite;
    use sequent_core::sqlite::results_event::create_results_event_sqlite;
    use sequent_core::types::results::{ResultDocuments, PROCESS_RESULTS};
    use serde_json::{from_value, json, Value};
    use std::collections::BTreeMap;
    use tempfile::NamedTempFile;

    pub(crate) const CONTESTS: [(&str, &str); 3] = [
        ("election-1", "contest-b"),
        ("election-1", "contest-a"),
        ("election-2", "contest-c"),
    ];

    /// The areas in the order of the tally's reports. The contest C is only in the odd ones.
    const AREAS: [Option<&str>; 6] = [
        None,
        Some("alfa"),
        Some("Bravo"),
        Some("zulu"),
        Some("ávila 1"),
        Some("Ávila 2"),
    ];

    /// An identifier as long as the real ones.
    pub(crate) fn id(name: &str) -> String {
        format!("{name:-<36}")
    }

    pub(crate) async fn tally_database() -> Result<NamedTempFile> {
        database_with_areas(&AREAS.map(|name| name.map(str::to_string))).await
    }

    /// The results of a tally, written by the functions that the tally uses.
    async fn database_with_areas(areas: &[Option<String>]) -> Result<NamedTempFile> {
        let database = NamedTempFile::new()?;
        let mut connection = Connection::open(database.path())?;
        let transaction = connection.transaction()?;
        let (tenant, event) = (id("tenant"), id("event"));
        let results_event =
            create_results_event_sqlite(&transaction, &tenant, &event, &id("results-event"))
                .await?;

        transaction.execute_batch("CREATE TABLE candidate (id TEXT, contest_id TEXT)")?;
        let areas_by_number = areas.iter().enumerate();
        create_area_sqlite(
            &transaction,
            areas_by_number
                .clone()
                .rev()
                .map(|(number, name)| {
                    from_value(json!({
                        "id": id(&format!("area-{number}")),
                        "tenant_id": tenant,
                        "election_event_id": event,
                        "created_at": "2026-12-30T10:00:00Z",
                        "name": name,
                        "annotations": (number == 1).then(|| json!({"code": "0001"})),
                        "parent_id": match number {
                            2 => Some(id("area-1")),
                            3 => Some(id("area-of-another-tally")),
                            _ => None,
                        },
                    }))
                })
                .collect::<serde_json::Result<_>>()?,
        )
        .await?;

        let percentages = [Some(0.0), Some(1.0), Some(1.0 / 3.0), Some(0.1234567), None];
        for (contest_number, (election, contest)) in CONTESTS.into_iter().enumerate() {
            let mut contests = Vec::new();
            let mut candidates = Vec::new();
            for number in 0..areas.len() {
                if contest == "contest-c" && number % 2 == 0 {
                    continue;
                }
                let votes = number * 100 + contest_number;
                let row = json!({
                    "id": id(&format!("row-{contest}-{number}")),
                    "tenant_id": tenant,
                    "election_event_id": event,
                    "election_id": id(election),
                    "contest_id": id(contest),
                    "area_id": id(&format!("area-{number}")),
                    "results_event_id": results_event,
                });
                contests.push(from_value(with(
                    &row,
                    json!({
                        "elegible_census": votes * 2,
                        "total_votes": votes,
                        "total_blank_votes": (number != 2).then_some(1),
                        "total_votes_percent": percentages[number % percentages.len()],
                        "annotations": annotations(number, votes as u64)?,
                    }),
                ))?);
                for candidate_number in 0..3 {
                    let position = number + candidate_number;
                    candidates.push(from_value(with(
                        &row,
                        json!({
                            "id": id(&format!("row-{contest}-{number}-{candidate_number}")),
                            "candidate_id": id(&format!("candidate-{contest}-{candidate_number}")),
                            "cast_votes": votes / (candidate_number + 1),
                            "winning_position": (candidate_number == 0).then_some(1),
                            "points": (contest == "contest-c").then_some(position),
                            "cast_votes_percent": percentages[position % percentages.len()],
                        }),
                    ))?);
                }
            }
            create_results_area_contests_sqlite(&transaction, contests).await?;
            create_results_area_contest_candidates_sqlite(&transaction, candidates).await?;
            for candidate_number in 0..3 {
                transaction.execute(
                    "INSERT INTO candidate VALUES (?1, ?2)",
                    [
                        id(&format!("candidate-{contest}-{candidate_number}")),
                        id(contest),
                    ],
                )?;
            }
        }
        for election in ["election-1", "election-2"] {
            for (number, name) in areas_by_number.clone() {
                create_results_election_area_sqlite(
                    &transaction,
                    &tenant,
                    &results_event,
                    &event,
                    &id(election),
                    &id(&format!("area-{number}")),
                    name.as_deref().unwrap_or_default(),
                    &documents(number),
                    (number != 1).then_some(number as i64),
                    None,
                )
                .await?;
            }
        }
        update_results_area_contest_documents_sqlite(
            &transaction,
            &tenant,
            &results_event,
            &event,
            &id("election-1"),
            &id("contest-a"),
            &id("area-1"),
            &documents(1),
        )
        .await?;
        transaction.commit()?;
        Ok(database)
    }

    fn with(row: &Value, more: Value) -> Value {
        let mut row = row.clone();
        if let (Some(row), Value::Object(more)) = (row.as_object_mut(), more) {
            row.extend(more);
        }
        row
    }

    fn documents(number: usize) -> ResultDocuments {
        ResultDocuments {
            pdf: (number == 1).then(|| id("document")),
            ..Default::default()
        }
    }

    /// The annotations of a contest as `velvet` writes them.
    fn annotations(area_number: usize, votes: u64) -> Result<Option<Value>> {
        if area_number == 0 {
            return Ok(None);
        }
        let mut metrics = serde_json::to_value(ExtendedMetricsContest {
            votes_actually: votes,
            total_ballots: votes,
            ..Default::default()
        })?;
        if area_number > 1 {
            metrics[VOTES_BY_CHANNEL] = json!({"ONLINE": votes, "KIOSK": 1});
        }
        let mut annotations = json!({ EXTENDED_METRICS: metrics });
        if area_number == 3 {
            annotations[PROCESS_RESULTS] = json!({"rounds": [{"winner": null}], "name": "«ñ»"});
        }
        Ok(Some(annotations))
    }

    /// The rows of all the tables, without the values that change with the layout.
    pub(crate) fn rows_by_table(database_path: &Path) -> Result<BTreeMap<String, Vec<String>>> {
        let connection = Connection::open(database_path)?;
        let mut rows_by_table = BTreeMap::new();
        for table in results_table_names(&connection)? {
            let has_own_id = table.starts_with("results_") && table != "results_event";
            let mut statement = connection.prepare(&format!("SELECT * FROM {table}"))?;
            let columns: Vec<String> = statement
                .column_names()
                .into_iter()
                .map(str::to_string)
                .collect();
            let mut rows = statement
                .query_map([], |row| {
                    columns
                        .iter()
                        .enumerate()
                        .filter(|(_, column)| !TIMESTAMPS.contains(&column.as_str()))
                        .filter(|(_, column)| !(has_own_id && *column == ID))
                        .map(|(index, column)| Ok((column, row.get::<_, SqlValue>(index)?)))
                        .collect::<rusqlite::Result<Vec<_>>>()
                        .map(|values| format!("{values:?}"))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows.sort();
            rows_by_table.insert(table, rows);
        }
        Ok(rows_by_table)
    }

    pub(crate) fn is_compact(database_path: &Path) -> Result<bool> {
        let views: i64 = Connection::open(database_path)?.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'view'",
            [],
            |row| row.get(0),
        )?;
        Ok(views as usize == COMPACT_TABLES.len())
    }

    #[tokio::test]
    async fn the_compact_layout_gives_the_same_tables_and_rows() -> Result<()> {
        let database = tally_database().await?;
        let original = rows_by_table(database.path())?;

        compact_results_database(database.path());

        assert!(is_compact(database.path())?);
        assert_eq!(rows_by_table(database.path())?, original);
        Ok(())
    }

    #[tokio::test]
    async fn every_row_has_its_own_id() -> Result<()> {
        let database = tally_database().await?;
        compact_results_database(database.path());

        let connection = Connection::open(database.path())?;
        for CompactTable { name, .. } in &COMPACT_TABLES {
            let (rows, ids): (i64, i64) = connection.query_row(
                &format!("SELECT COUNT(*), COUNT(DISTINCT id) FROM {name}"),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert!(rows > 0, "{name}");
            assert_eq!(rows, ids, "{name}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn areas_keep_the_order_of_the_reports() -> Result<()> {
        let database = tally_database().await?;
        compact_results_database(database.path());

        let areas: Vec<String> = Connection::open(database.path())?
            .prepare("SELECT area_id FROM results_area_contest WHERE contest_id = ?1")?
            .query_map([id("contest-a")], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;

        let expected: Vec<String> = (0..AREAS.len())
            .map(|number| id(&format!("area-{number}")))
            .collect();
        assert_eq!(areas, expected);
        Ok(())
    }

    #[tokio::test]
    async fn only_annotations_with_more_than_metrics_keep_their_text() -> Result<()> {
        let database = tally_database().await?;
        compact_results_database(database.path());

        let (texts, with_more): (i64, i64) = Connection::open(database.path())?.query_row(
            "SELECT COUNT(annotations), COUNT(annotations -> '$.process_results')
            FROM stored_area_contest",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        assert_eq!((texts, with_more), (3, 3));
        Ok(())
    }

    #[tokio::test]
    async fn the_compact_layout_is_much_smaller() -> Result<()> {
        let areas: Vec<_> = (0..300)
            .map(|number| Some(format!("{number:04}")))
            .collect();
        let database = database_with_areas(&areas).await?;
        let original_bytes = fs::metadata(database.path())?.len();

        compact_results_database(database.path());

        let compact_bytes = fs::metadata(database.path())?.len();
        assert!(
            compact_bytes * 5 < original_bytes,
            "{original_bytes} bytes became {compact_bytes}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_failure_keeps_the_original_file() -> Result<()> {
        for unexpected in [
            "DROP TABLE results_election_area",
            "INSERT INTO results_event (id, tenant_id, election_event_id) VALUES ('0', '1', '2')",
            "INSERT INTO results_area_contest (
                id, tenant_id, election_event_id, election_id, contest_id, area_id, results_event_id
            ) SELECT 'repeated', tenant_id, election_event_id, election_id, contest_id, area_id,
                results_event_id FROM results_area_contest LIMIT 1",
            "UPDATE results_area_contest_candidate SET area_id = 'unknown' WHERE cast_votes = 0",
            // Only the last step fails, because it can't sort by a collation that it doesn't have.
            "CREATE TABLE other (id TEXT COLLATE unknown PRIMARY KEY);
            INSERT INTO other VALUES ('1'), ('2')",
        ] {
            let database = tally_database().await?;
            let connection = Connection::open(database.path())?;
            connection.create_collation("unknown", |left, right| left.cmp(right))?;
            connection.execute_batch(unexpected)?;
            drop(connection);
            let original = fs::read(database.path())?;

            compact_results_database(database.path());

            assert!(fs::read(database.path())? == original, "{unexpected}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_compact_database_stays_the_same() -> Result<()> {
        let database = tally_database().await?;
        compact_results_database(database.path());
        let compact = fs::read(database.path())?;

        compact_results_database(database.path());

        assert!(fs::read(database.path())? == compact);
        Ok(())
    }
}
