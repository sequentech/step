// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The files of a public results website that is laid out by area.
//!
//! An event with many areas has too many results for every visitor to download
//! all of them. Here they are split into small files, so that a visitor only
//! downloads the areas to choose from and the results of the one they look up.
//! Two other kinds of files are only for those who want to save the results: one with
//! the contests and, for each list of areas, one with the results in all of them.

use crate::types::results_publication::{ResultsManifestAreaLookup, ResultsManifestAreaRoot};
use anyhow::Result;
use flate2::{write::GzEncoder, Compression};
use rusqlite::{params, types::ValueRef, Connection, OptionalExtension, Params};
use sequent_core::ballot::{ResultsWebsiteContestTypeFilter, WeightedVotingPolicy};
use sequent_core::types::ceremonies::CountingAlgType;
use sequent_core::types::hasura::core::Area as EventArea;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::iter::successors;
use std::path::Path;
use tracing::warn;

/// Up to this many areas are listed in a single file, which lets visitors
/// search all of them at once.
const MAX_AREAS_IN_ONE_LIST: usize = 2_000;
/// The results of this many areas, one after the other in their list, are in
/// the same file. Areas that are listed together have contests in common.
const AREAS_PER_RESULTS_FILE: usize = 32;
const MAX_AREA_DEPTH: usize = 64;

const AREA_COLUMNS: &[&str] = &["id", "name", "description", "parent_id"];
const EVENT_COLUMNS: &[&str] = &["id", "description", "presentation"];
const ELECTION_COLUMNS: &[&str] = &["id", "description", "presentation"];
const RESULTS_ELECTION_COLUMNS: &[&str] = &["election_id", "elegible_census", "total_voters"];
const RESULTS_CONTEST_COLUMNS: &[&str] = &[
    "election_id",
    "contest_id",
    "elegible_census",
    "total_votes",
    "total_ballots",
    "total_invalid_votes",
    "total_blank_votes",
];
const RESULTS_CANDIDATE_COLUMNS: &[&str] = &[
    "contest_id",
    "candidate_id",
    "cast_votes",
    "winning_position",
];
/// The tables about the areas of a contest: their name, the columns that tell
/// their rows apart and those to add up.
const AREA_TABLES: &[(&str, &[&str], &[&str])] = &[
    (
        "results_area_contest",
        &["election_id", "contest_id"],
        &[
            "elegible_census",
            "total_votes",
            "total_ballots",
            "total_invalid_votes",
            "total_blank_votes",
        ],
    ),
    (
        "results_area_contest_candidate",
        &["contest_id", "candidate_id"],
        &["cast_votes"],
    ),
];
/// The tables about a contest as a whole: their name, the column with the
/// contest's id and the columns to publish.
const CONTEST_TABLES: &[(&str, &str, &[&str])] = &[
    (
        "contest",
        "id",
        &["id", "election_id", "type", "presentation", "is_acclaimed"],
    ),
    (
        "candidate",
        "contest_id",
        &[
            "id",
            "contest_id",
            "external_id",
            "description",
            "presentation",
        ],
    ),
    ("results_contest", "contest_id", RESULTS_CONTEST_COLUMNS),
    (
        "results_contest_candidate",
        "contest_id",
        RESULTS_CANDIDATE_COLUMNS,
    ),
];
/// What the website reads of the presentation of elections, contests and
/// candidates. The event's is published whole, except for its CSS, which the
/// manifest already has.
const PRESENTATION_KEYS: &[&str] = &[
    "i18n",
    "sort_order",
    "contests_order",
    "candidates_order",
    "is_explicit_blank",
    "is_explicit_invalid",
];

type Row = Map<String, Value>;
/// Each table about contests, with its rows by the id of their contest.
type ContestTables = Vec<(&'static str, HashMap<String, Vec<Value>>)>;

struct Area {
    id: String,
    label: String,
    parent: Option<usize>,
}

/// Whether the results in `database` can be laid out by area. Those of a
/// preferential contest can't: its votes are counted in rounds, over all areas.
/// Weighted votes can't either, since they differ from the ballots shown with them.
pub fn supports_area_lookup(database: &Path) -> Result<bool> {
    let conn = Connection::open(database)?;
    let weighting = conn
        .query_row(
            "SELECT presentation -> '$.weighted_voting_policy' FROM election_event",
            [],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten()
        .and_then(|policy| serde_json::from_str::<WeightedVotingPolicy>(&policy).ok());
    if weighting.unwrap_or_default() != WeightedVotingPolicy::DISABLED_WEIGHTED_VOTING {
        return Ok(false);
    }
    Ok(preferential_algorithms(&conn)?.is_empty())
}

/// The counting algorithms of the contests that are preferential.
pub fn preferential_algorithms(conn: &Connection) -> Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT DISTINCT counting_algorithm FROM contest")?;
    let algorithms = statement
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(algorithms
        .into_iter()
        .flatten()
        .filter(|algorithm| {
            algorithm
                .parse::<CountingAlgType>()
                .is_ok_and(|algorithm| algorithm.is_preferential())
        })
        .collect())
}

/// The areas that contain those in `tally` and that are missing from it. The tally
/// leaves out the areas that no contest applies to, even when they contain others.
pub fn missing_containers(tally: &Path) -> Result<Vec<String>> {
    let conn = Connection::open(tally)?;
    if existing_columns(&conn, "area", &["parent_id"])?.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT DISTINCT parent_id FROM area
        WHERE parent_id IS NOT NULL AND parent_id NOT IN (SELECT id FROM area)",
    )?;
    let ids = statement.query_map([], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

pub fn add_areas(tally: &Path, areas: &[EventArea]) -> Result<()> {
    let conn = Connection::open(tally)?;
    for area in areas {
        conn.execute(
            "INSERT INTO area (id, tenant_id, election_event_id, name, description, parent_id)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                area.id,
                area.tenant_id,
                area.election_event_id,
                area.name,
                area.description,
                area.parent_id
            ],
        )?;
    }
    Ok(())
}

/// Gives the contests in `database` their type: the value that `annotation` has in
/// `tally`, the whole results. The other annotations aren't published.
pub fn add_contest_types(database: &Path, tally: &Path, annotation: &str) -> Result<()> {
    let conn = Connection::open(database)?;
    conn.execute("ATTACH DATABASE ?1 AS tally", [tally.to_string_lossy()])?;
    if existing_columns(&conn, "tally.contest", &["annotations"])?.is_empty() {
        return Ok(());
    }
    conn.execute_batch("ALTER TABLE main.contest ADD COLUMN type")?;
    conn.execute(
        "UPDATE main.contest SET type = (
            SELECT CAST(annotation.value AS TEXT)
            FROM tally.contest AS tallied, json_each(tallied.annotations) AS annotation
            WHERE tallied.id = main.contest.id AND annotation.key = ?1
        )",
        [annotation],
    )?;
    Ok(())
}

/// Splits the results in `database`, which must only have what may be published,
/// and passes the name and the gzipped JSON of each file to `store`.
pub fn build_area_lookup(
    database: &Path,
    public_path: String,
    mut contest_type_filter: ResultsWebsiteContestTypeFilter,
    mut store: impl FnMut(String, Vec<u8>) -> Result<()>,
) -> Result<ResultsManifestAreaLookup> {
    let conn = Connection::open(database)?;
    conn.execute_batch(
        "CREATE INDEX area_by_container ON area (parent_id);
        CREATE INDEX results_area_contest_by_area ON results_area_contest (area_id);
        CREATE INDEX results_area_contest_candidate_by_area ON results_area_contest_candidate (area_id);",
    )?;
    for table in ["results_contest", "results_area_contest"] {
        if !existing_columns(&conn, table, &["annotations"])?.is_empty() {
            conn.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN total_ballots
                AS (annotations ->> '$.extended_metrics.total_ballots')"
            ))?;
        }
    }
    let contest_tables = read_contest_tables(&conn)?;
    let contest_types = contest_types(&conn)?;
    let types_of = |contest_ids: &BTreeSet<String>| {
        contest_types
            .iter()
            .filter(|(_, with_type)| !with_type.is_disjoint(contest_ids))
            .map(|(contest_type, _)| contest_type.clone())
            .collect::<Vec<_>>()
    };
    let area_queries = area_queries(&conn)?;
    let own_results_queries = own_results_queries(&conn)?;
    let areas = read_areas(&conn)?;
    let (first_level, lists) = area_lists(&areas);
    let mut roots = Vec::new();
    let mut contests = BTreeSet::new();

    for list in &lists {
        let root = (lists.len() > 1).then(|| &areas[list[0]]);
        let list_name = root.map_or_else(String::new, |root| format!("-{}", root.id));
        let mut listed_contests = BTreeSet::new();
        store(
            format!("areas{list_name}.json"),
            gzip_json(&listed_areas(&areas, list))?,
        )?;
        for (number, group) in list.chunks(AREAS_PER_RESULTS_FILE).enumerate() {
            let group = group.iter().map(|position| areas[*position].id.as_str());
            let (contest_ids, results) =
                area_results(&conn, &area_queries, group, &contest_tables)?;
            store(
                format!("results{list_name}-{number}.json"),
                gzip_json(&results)?,
            )?;
            listed_contests.extend(contest_ids);
        }
        let listed = list.iter().map(|position| areas[*position].id.as_str());
        let (_, own_results) = area_results(&conn, &own_results_queries, listed, &contest_tables)?;
        store(
            format!("download{list_name}.json"),
            gzip_json(&own_results)?,
        )?;
        if let Some(root) = root {
            roots.push(ResultsManifestAreaRoot {
                id: root.id.clone(),
                label: root.label.clone(),
                contest_types: types_of(&listed_contests),
            });
        }
        contests.extend(listed_contests);
    }
    let all_contests = whole_contests(&contest_tables, &contests);
    store("contests.json".to_string(), gzip_json(&all_contests)?)?;

    // Nobody could see a contest without a type if they had to choose one first.
    let has_type = |contest_id| {
        contest_types
            .iter()
            .any(|(_, with_type)| with_type.contains(contest_id))
    };
    if contest_type_filter == ResultsWebsiteContestTypeFilter::Required
        && !contests.iter().all(has_type)
    {
        warn!("Some contests have no type: visitors can see the results without choosing one");
        contest_type_filter = ResultsWebsiteContestTypeFilter::Optional;
    }

    Ok(ResultsManifestAreaLookup {
        public_path,
        first_level,
        roots,
        areas_per_results_file: AREAS_PER_RESULTS_FILE,
        contest_types: types_of(&contests),
        contest_type_filter,
        dataset: Value::Object(event_results(&conn, &contest_tables)?),
    })
}

pub fn gzip_json(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, value)?;
    Ok(encoder.finish()?)
}

/// The rows that `sql` finds, without empty values.
fn select(conn: &Connection, sql: &str, params: impl Params) -> Result<Vec<Row>> {
    let mut statement = conn.prepare_cached(sql)?;
    let columns = statement
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let mut rows = statement.query(params)?;
    let mut found = Vec::new();

    while let Some(row) = rows.next()? {
        let mut values = Row::new();
        for (index, column) in columns.iter().enumerate() {
            let value = match row.get_ref(index)? {
                ValueRef::Integer(value) => json!(value),
                ValueRef::Real(value) => json!(value),
                ValueRef::Text(value) if column == "presentation" => serde_json::from_slice(value)?,
                ValueRef::Text(value) => json!(std::str::from_utf8(value)?),
                ValueRef::Null | ValueRef::Blob(_) => continue,
            };
            values.insert(column.clone(), value);
        }
        found.push(values);
    }

    Ok(found)
}

pub fn columns_of(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let statement = conn.prepare(&format!("SELECT * FROM {table}"))?;
    Ok(statement
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect())
}

/// The columns in `columns` that the table has. One that a later version added
/// is missing from the results of an earlier tally.
fn existing_columns<'a>(
    conn: &Connection,
    table: &str,
    columns: &[&'a str],
) -> Result<Vec<&'a str>> {
    let existing = columns_of(conn, table)?;
    Ok(columns
        .iter()
        .copied()
        .filter(|column| existing.iter().any(|name| name == column))
        .collect())
}

fn select_table(
    conn: &Connection,
    table: &str,
    columns: &[&str],
    is_presented: impl Fn(&str) -> bool,
) -> Result<Vec<Row>> {
    let columns = existing_columns(conn, table, columns)?.join(", ");
    let mut rows = select(conn, &format!("SELECT {columns} FROM {table}"), [])?;
    for row in &mut rows {
        if let Some(presentation) = row.get_mut("presentation").and_then(Value::as_object_mut) {
            presentation.retain(|key, _| is_presented(key));
        }
    }
    Ok(rows)
}

fn text<'a>(row: &'a Row, column: &str) -> Option<&'a str> {
    row.get(column)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// What the text of an area adds to that of an area that contains it, when it
/// repeats it: "District 2" for "Region 1 · District 2" in "Region 1".
fn text_beyond<'a>(area: &'a str, container: &str) -> Option<&'a str> {
    let rest = area.strip_prefix(container)?;
    let own = rest.trim_start_matches([' ', '·', '-', '–', '—', ',', '/', '|', '>', ':']);
    (own.len() < rest.len() && !own.is_empty()).then_some(own)
}

/// The published areas, shown by their description or, without one, their name.
fn read_areas(conn: &Connection) -> Result<Vec<Area>> {
    let rows = select_table(conn, "area", AREA_COLUMNS, |_| true)?;
    let positions = rows
        .iter()
        .enumerate()
        .filter_map(|(position, row)| Some((text(row, "id")?, position)))
        .collect::<HashMap<_, _>>();
    let parent_of = |position: usize| positions.get(text(&rows[position], "parent_id")?).copied();
    let text_of = |position: usize| {
        let row = &rows[position];
        text(row, "description")
            .or_else(|| text(row, "name"))
            .or_else(|| text(row, "id"))
            .unwrap_or_default()
    };

    Ok(rows
        .iter()
        .enumerate()
        .map(|(position, row)| {
            let full_text = text_of(position);
            let label = successors(parent_of(position), |parent| parent_of(*parent))
                .take(MAX_AREA_DEPTH)
                .find_map(|container| text_beyond(full_text, text_of(container)))
                .unwrap_or(full_text);

            Area {
                id: text(row, "id").unwrap_or_default().to_string(),
                label: label.to_string(),
                parent: parent_of(position),
            }
        })
        .collect())
}

/// The lists of areas a visitor chooses from or searches, as positions in
/// `areas`: a single one or, when there are many areas, one for each area at the
/// top. An area comes right before those inside it. One that contains all the
/// others is not listed, since its results are those of the whole event. With
/// them, the level of the first areas in the tree of areas, from 1.
fn area_lists(areas: &[Area]) -> (usize, Vec<Vec<usize>>) {
    let mut contents: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (position, area) in areas.iter().enumerate() {
        contents.entry(area.parent).or_default().push(position);
    }
    let inside = |area: Option<usize>| contents.get(&area).map_or(&[][..], Vec::as_slice);

    let mut first_level = 1;
    let mut top = inside(None);
    while let [all] = top {
        if inside(Some(*all)).is_empty() {
            break;
        }
        first_level += 1;
        top = inside(Some(*all));
    }
    let lists = top.iter().map(|root| {
        let mut list = Vec::new();
        let mut pending = vec![*root];
        while let Some(area) = pending.pop() {
            list.push(area);
            pending.extend(inside(Some(area)).iter().rev());
        }
        list
    });
    let lists = if areas.len() > MAX_AREAS_IN_ONE_LIST && top.len() <= MAX_AREAS_IN_ONE_LIST {
        lists.collect()
    } else {
        vec![lists.flatten().collect()]
    };
    (first_level, lists)
}

/// Each area as its id, the position in the list of the one that contains it
/// and its label.
fn listed_areas(areas: &[Area], list: &[usize]) -> Vec<Value> {
    let listed_at = list
        .iter()
        .enumerate()
        .map(|(listed_at, position)| (*position, listed_at))
        .collect::<HashMap<_, _>>();
    list.iter()
        .map(|position| {
            let area = &areas[*position];
            let container = area.parent.and_then(|parent| listed_at.get(&parent));
            json!([area.id, container, area.label])
        })
        .collect()
}

fn read_contest_tables(conn: &Connection) -> Result<ContestTables> {
    let is_presented = |key: &str| PRESENTATION_KEYS.contains(&key);
    CONTEST_TABLES
        .iter()
        .map(|(table, contest_column, columns)| {
            let mut rows: HashMap<String, Vec<Value>> = HashMap::new();
            for row in select_table(conn, table, columns, is_presented)? {
                let contest_id = text(&row, contest_column).unwrap_or_default().to_string();
                rows.entry(contest_id).or_default().push(Value::Object(row));
            }
            Ok((*table, rows))
        })
        .collect()
}

/// The types of the contests, in the order of the contests, with the ids of the
/// contests of each type.
fn contest_types(conn: &Connection) -> Result<Vec<(String, BTreeSet<String>)>> {
    if existing_columns(conn, "contest", &["type"])?.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT type, json_group_array(id) FROM contest
        WHERE type IS NOT NULL
        GROUP BY type
        ORDER BY MIN(presentation ->> '$.sort_order'), type",
    )?;
    let mut rows = statement.query([])?;
    let mut types = Vec::new();
    while let Some(row) = rows.next()? {
        let contest_ids = row.get::<_, String>(1)?;
        types.push((row.get(0)?, serde_json::from_str(&contest_ids)?));
    }
    Ok(types)
}

/// The contests, their candidates and their results in all their areas.
fn whole_contests(tables: &ContestTables, contest_ids: &BTreeSet<String>) -> Row {
    tables
        .iter()
        .map(|(table, rows)| {
            let rows = contest_ids
                .iter()
                .filter_map(|contest_id| rows.get(contest_id))
                .flatten()
                .cloned()
                .collect();
            (table.to_string(), Value::Array(rows))
        })
        .collect()
}

/// For each table about areas, how to get the results of one of them. The tally
/// only counts in an area the votes of the voters who belong directly to it, so
/// those of the areas inside it are added. The contests are the area's own, not
/// the ones that only an area inside it has.
fn area_queries(conn: &Connection) -> Result<Vec<(&'static str, String)>> {
    AREA_TABLES
        .iter()
        .map(|(table, ids, counts)| {
            let ids = ids.join(", ");
            let sums = existing_columns(conn, table, counts)?
                .iter()
                .map(|count| format!("SUM({count}) AS {count}"))
                .collect::<Vec<_>>()
                .join(", ");
            let query = format!(
                "WITH RECURSIVE content(id) AS (
                    VALUES (?1)
                    UNION
                    SELECT area.id FROM content JOIN area ON area.parent_id = content.id
                )
                SELECT {ids}, ?1 AS area_id, {sums}
                FROM {table}
                WHERE area_id IN content
                GROUP BY {ids}
                HAVING MAX(area_id = ?1)"
            );
            Ok((*table, query))
        })
        .collect()
}

/// The same for what visitors can download, in which each vote is only in one area:
/// the one that the voter belongs directly to.
fn own_results_queries(conn: &Connection) -> Result<Vec<(&'static str, String)>> {
    AREA_TABLES
        .iter()
        .map(|(table, ids, counts)| {
            let counts = existing_columns(conn, table, counts)?;
            let columns = [*ids, &["area_id"], &counts[..]].concat().join(", ");
            Ok((
                *table,
                format!("SELECT {columns} FROM {table} WHERE area_id = ?1"),
            ))
        })
        .collect()
}

/// The results in each of the areas, with the contests they are about, and the
/// ids of those contests.
fn area_results<'a>(
    conn: &Connection,
    queries: &[(&str, String)],
    area_ids: impl Iterator<Item = &'a str> + Clone,
    contest_tables: &ContestTables,
) -> Result<(BTreeSet<String>, Row)> {
    let mut results = Row::new();
    let mut contest_ids = BTreeSet::new();
    for (table, query) in queries {
        let mut rows = Vec::new();
        for area_id in area_ids.clone() {
            rows.extend(select(conn, query, [area_id])?);
        }
        contest_ids.extend(
            rows.iter()
                .filter_map(|row| text(row, "contest_id").map(str::to_string)),
        );
        results.insert(table.to_string(), json!(rows));
    }
    results.extend(whole_contests(contest_tables, &contest_ids));
    Ok((contest_ids, results))
}

/// What is shown before an area is chosen: the totals of each election and the
/// contests of the whole event, which have results in every innermost area.
fn event_results(conn: &Connection, contest_tables: &ContestTables) -> Result<Row> {
    let contest_ids = conn
        .prepare(
            "WITH innermost AS (
                SELECT id FROM area
                WHERE id NOT IN (SELECT parent_id FROM area WHERE parent_id IS NOT NULL)
            )
            SELECT contest_id
            FROM results_area_contest
            WHERE area_id IN innermost
            GROUP BY contest_id
            HAVING COUNT(DISTINCT area_id) = (SELECT COUNT(*) FROM innermost)",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut tables = whole_contests(contest_tables, &contest_ids);

    for (table, columns) in [
        ("election_event", EVENT_COLUMNS),
        ("election", ELECTION_COLUMNS),
        ("results_election", RESULTS_ELECTION_COLUMNS),
    ] {
        let rows = select_table(conn, table, columns, |key| {
            if table == "election_event" {
                key != "css"
            } else {
                PRESENTATION_KEYS.contains(&key)
            }
        })?;
        tables.insert(table.to_string(), json!(rows));
    }
    Ok(tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use sequent_core::sqlite::area::create_area_sqlite;
    use tempfile::NamedTempFile;

    const SCHEMA: &str = r#"
        CREATE TABLE election_event (id TEXT, presentation TEXT);
        CREATE TABLE election (id TEXT, presentation TEXT);
        CREATE TABLE contest (id TEXT, election_id TEXT, presentation TEXT);
        CREATE TABLE candidate (id TEXT, contest_id TEXT, presentation TEXT);
        CREATE TABLE area (id TEXT, name TEXT, description TEXT, parent_id TEXT);
        CREATE TABLE results_election (election_id TEXT, elegible_census INTEGER, total_voters INTEGER);
        CREATE TABLE results_contest (election_id TEXT, contest_id TEXT, total_votes INTEGER);
        CREATE TABLE results_contest_candidate (contest_id TEXT, candidate_id TEXT, cast_votes INTEGER);
        CREATE TABLE results_area_contest (
            election_id TEXT, contest_id TEXT, area_id TEXT, elegible_census INTEGER,
            total_votes INTEGER, annotations TEXT
        );
        CREATE TABLE results_area_contest_candidate (
            contest_id TEXT, candidate_id TEXT, area_id TEXT, cast_votes INTEGER
        );
        INSERT INTO election_event VALUES
            ('event', '{"css": ".a {}", "logo_url": "https://event.example/logo.svg"}');
        INSERT INTO election VALUES ('election', '{"sort_order": 1, "css": ".b {}"}');
        INSERT INTO contest VALUES
            ('contest-1', 'election', '{"i18n": {"en": {"name": "One"}}, "columns": 2}'),
            ('contest-2', 'election', NULL);
        INSERT INTO candidate VALUES
            ('candidate-1', 'contest-1', NULL), ('candidate-2', 'contest-2', NULL);
        INSERT INTO results_election VALUES ('election', 100, 70);
        INSERT INTO results_contest VALUES
            ('election', 'contest-1', 60), ('election', 'contest-2', 10);
        INSERT INTO results_contest_candidate VALUES
            ('contest-1', 'candidate-1', 55), ('contest-2', 'candidate-2', 9);
    "#;

    fn database(rows: &str) -> Result<NamedTempFile> {
        let file = NamedTempFile::new()?;
        Connection::open(file.path())?.execute_batch(&format!("{SCHEMA}{rows}"))?;
        Ok(file)
    }

    fn build(
        database: &NamedTempFile,
    ) -> Result<(ResultsManifestAreaLookup, HashMap<String, Value>)> {
        build_with_filter(database, ResultsWebsiteContestTypeFilter::Optional)
    }

    fn build_with_filter(
        database: &NamedTempFile,
        filter: ResultsWebsiteContestTypeFilter,
    ) -> Result<(ResultsManifestAreaLookup, HashMap<String, Value>)> {
        let mut files = HashMap::new();
        let folder = "folder".to_string();
        let lookup = build_area_lookup(database.path(), folder, filter, |name, body| {
            files.insert(name, serde_json::from_reader(GzDecoder::new(&body[..]))?);
            Ok(())
        })?;
        Ok((lookup, files))
    }

    fn ids<'a>(rows: &'a Value, column: &str) -> Vec<&'a str> {
        rows.as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row[column].as_str())
            .collect()
    }

    #[test]
    fn preferential_contests_and_weighted_votes_are_not_laid_out_by_area() -> Result<()> {
        for (algorithm, weighting, supported) in [
            ("plurality-at-large", "null", true),
            ("plurality-at-large", "\"disabled-weighted-voting\"", true),
            ("plurality-at-large", "\"areas-weighted-voting\"", false),
            ("plurality-at-large", "\"voters-weighted-voting\"", false),
            ("instant-runoff", "null", false),
        ] {
            let database = database(&format!(
                "ALTER TABLE contest ADD COLUMN counting_algorithm TEXT;
                UPDATE contest SET counting_algorithm = '{algorithm}' WHERE id = 'contest-1';
                UPDATE election_event
                    SET presentation = '{{\"weighted_voting_policy\": {weighting}}}';"
            ))?;
            assert_eq!(
                supports_area_lookup(database.path())?,
                supported,
                "{algorithm}, {weighting}"
            );
        }
        Ok(())
    }

    #[test]
    fn few_areas_are_listed_together_with_labels_that_do_not_repeat_the_container() -> Result<()> {
        let database = database(
            "INSERT INTO area VALUES
                ('street', 'c', 'Region 1 · Town (North) · Street 5', 'town'),
                ('town', 'b', 'Region 1 · Town (North)', 'region-1'),
                ('region-1', 'a', 'Region 1', NULL),
                ('region-10', 'd', 'Region 10', 'region-1'),
                ('shortened', 'e', 'Region 1 · T. (N.) · Street 6', 'town'),
                ('unnamed', 'Only a name', ' ', NULL),
                ('orphan', 'f', NULL, 'not-published');",
        )?;

        let (lookup, files) = build(&database)?;

        assert!(lookup.roots.is_empty());
        assert_eq!(
            files["areas.json"],
            json!([
                ["region-1", null, "Region 1"],
                ["town", 0, "Town (North)"],
                ["street", 1, "Street 5"],
                ["shortened", 1, "T. (N.) · Street 6"],
                ["region-10", 0, "Region 10"],
                ["unnamed", null, "Only a name"],
                ["orphan", null, "f"],
            ])
        );
        Ok(())
    }

    #[tokio::test]
    async fn the_areas_that_contain_the_published_ones_are_added() -> Result<()> {
        let area = |id: &str, description: &str, parent_id: Option<&str>| EventArea {
            id: id.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: None,
            description: Some(description.to_string()),
            r#type: None,
            parent_id: parent_id.map(str::to_string),
            presentation: None,
        };
        let event_areas = [
            area("region", "Region", None),
            area("town", "Region · Town", Some("region")),
            area("empty-town", "Region · Empty town", Some("region")),
        ];
        let database = database("DROP TABLE area;")?;
        let mut conn = Connection::open(database.path())?;
        let tally = conn.transaction()?;
        let tallied_areas = vec![
            area("street", "Region · Town · Street", Some("town")),
            area("avenue", "Region · Town · Avenue", Some("town")),
            area("orphan", "Orphan", Some("deleted")),
        ];
        create_area_sqlite(&tally, tallied_areas).await?;
        tally.commit()?;

        let mut added = Vec::new();
        for _ in 0..3 {
            let mut missing = missing_containers(database.path())?;
            missing.sort();
            let containers = event_areas
                .iter()
                .filter(|area| missing.contains(&area.id))
                .cloned()
                .collect::<Vec<_>>();
            add_areas(database.path(), &containers)?;
            added.push(missing);
        }

        assert_eq!(
            json!(added),
            json!([["deleted", "town"], ["deleted", "region"], ["deleted"]])
        );
        assert_eq!(
            build(&database)?.1["areas.json"],
            json!([
                ["orphan", null, "Orphan"],
                ["region", null, "Region"],
                ["town", 1, "Town"],
                ["street", 2, "Street"],
                ["avenue", 2, "Avenue"],
            ])
        );
        Ok(())
    }

    #[test]
    fn no_container_is_missing_from_results_without_an_area_tree() -> Result<()> {
        let database = database(
            "ALTER TABLE area DROP COLUMN parent_id;
            INSERT INTO area VALUES ('north', 'North', NULL);",
        )?;

        assert!(missing_containers(database.path())?.is_empty());
        Ok(())
    }

    #[test]
    fn an_area_is_published_with_its_contests_and_only_what_the_website_reads() -> Result<()> {
        let database = database(
            r#"INSERT INTO area VALUES ('north', 'North', NULL, NULL), ('south', 'South', NULL, NULL);
            INSERT INTO results_area_contest VALUES
                ('election', 'contest-1', 'north', 50, 40, '{"internal": "note"}'),
                ('election', 'contest-1', 'south', 30, 20, NULL);
            INSERT INTO results_area_contest_candidate VALUES
                ('contest-1', 'candidate-1', 'north', 38), ('contest-1', 'candidate-1', 'south', 17);"#,
        )?;

        let (lookup, files) = build(&database)?;

        let results = &files["results-0.json"];
        assert_eq!(
            ids(&results["results_area_contest"], "area_id"),
            ["north", "south"]
        );
        assert_eq!(
            results["results_area_contest"][0],
            json!({
                "election_id": "election", "contest_id": "contest-1", "area_id": "north",
                "elegible_census": 50, "total_votes": 40,
            })
        );
        assert_eq!(
            results["results_area_contest_candidate"][1]["cast_votes"],
            17
        );
        // The contest's own results, but not those of a contest of other areas.
        assert_eq!(ids(&results["contest"], "id"), ["contest-1"]);
        assert_eq!(ids(&results["candidate"], "id"), ["candidate-1"]);
        assert_eq!(results["results_contest"][0]["total_votes"], 60);
        assert_eq!(results["results_contest_candidate"][0]["cast_votes"], 55);
        assert_eq!(
            results["contest"][0]["presentation"],
            json!({"i18n": {"en": {"name": "One"}}})
        );
        assert!(!results.to_string().contains("internal"));

        assert_eq!(
            lookup.dataset["election_event"][0]["presentation"],
            json!({"logo_url": "https://event.example/logo.svg"})
        );
        assert_eq!(
            lookup.dataset["election"][0]["presentation"],
            json!({"sort_order": 1})
        );
        assert_eq!(lookup.dataset["results_election"][0]["total_voters"], 70);
        Ok(())
    }

    #[test]
    fn the_results_of_an_area_include_those_of_the_areas_inside_it() -> Result<()> {
        let database = database(
            "INSERT INTO area VALUES
                ('region', 'Region', NULL, NULL), ('town', 'Town', NULL, 'region'),
                ('street-1', 'Street 1', NULL, 'town'), ('street-2', 'Street 2', NULL, 'town'),
                ('elsewhere', 'Elsewhere', NULL, NULL);
            INSERT INTO results_area_contest VALUES
                ('election', 'contest-1', 'region', 1, 1, NULL),
                ('election', 'contest-1', 'town', 0, 0, NULL),
                ('election', 'contest-1', 'street-1', 50, 30, NULL),
                ('election', 'contest-1', 'street-2', 60, 40, NULL),
                ('election', 'contest-1', 'elsewhere', 70, 50, NULL),
                ('election', 'contest-2', 'street-2', 60, 5, NULL);
            INSERT INTO results_area_contest_candidate VALUES
                ('contest-1', 'candidate-1', 'region', 1), ('contest-1', 'candidate-1', 'town', 0),
                ('contest-1', 'candidate-1', 'street-1', 20), ('contest-1', 'candidate-1', 'street-2', 30),
                ('contest-1', 'candidate-1', 'elsewhere', 40), ('contest-2', 'candidate-2', 'street-2', 4);",
        )?;

        let (_, files) = build(&database)?;

        let counts_in = |file: &str, table: &str, columns: [&str; 3]| -> Vec<Value> {
            let rows = files[file][table].as_array().unwrap();
            rows.iter()
                .map(|row| json!(columns.map(|column| &row[column])))
                .collect()
        };
        let counts = |table: &str, columns| counts_in("results-0.json", table, columns);
        // Contest 2 is not one of the town's or the region's.
        assert_eq!(
            json!(counts(
                "results_area_contest",
                ["area_id", "elegible_census", "total_votes"]
            )),
            json!([
                ["region", 111, 71],
                ["town", 110, 70],
                ["street-1", 50, 30],
                ["street-2", 60, 40],
                ["street-2", 60, 5],
                ["elsewhere", 70, 50],
            ])
        );
        assert_eq!(
            json!(counts(
                "results_area_contest_candidate",
                ["area_id", "candidate_id", "cast_votes"]
            )),
            json!([
                ["region", "candidate-1", 51],
                ["town", "candidate-1", 50],
                ["street-1", "candidate-1", 20],
                ["street-2", "candidate-1", 30],
                ["street-2", "candidate-2", 4],
                ["elsewhere", "candidate-1", 40],
            ])
        );
        // The rows of the file to download can be added up: each vote is in one of them.
        assert_eq!(
            json!(counts_in(
                "download.json",
                "results_area_contest",
                ["area_id", "elegible_census", "total_votes"]
            )),
            json!([
                ["region", 1, 1],
                ["town", 0, 0],
                ["street-1", 50, 30],
                ["street-2", 60, 40],
                ["street-2", 60, 5],
                ["elsewhere", 70, 50],
            ])
        );
        assert_eq!(
            json!(counts_in(
                "download.json",
                "results_area_contest_candidate",
                ["area_id", "candidate_id", "cast_votes"]
            )),
            json!([
                ["region", "candidate-1", 1],
                ["town", "candidate-1", 0],
                ["street-1", "candidate-1", 20],
                ["street-2", "candidate-1", 30],
                ["street-2", "candidate-2", 4],
                ["elsewhere", "candidate-1", 40],
            ])
        );
        Ok(())
    }

    #[test]
    fn the_ballots_of_the_tally_are_published_with_its_results() -> Result<()> {
        let database = database(
            r#"ALTER TABLE results_contest ADD COLUMN annotations TEXT;
            UPDATE results_contest SET annotations = '{"extended_metrics": {"total_ballots": 64}}'
                WHERE contest_id = 'contest-1';
            INSERT INTO area VALUES
                ('region', 'Region', NULL, NULL), ('town', 'Town', NULL, 'region'),
                ('elsewhere', 'Elsewhere', NULL, NULL);
            INSERT INTO results_area_contest VALUES
                ('election', 'contest-1', 'region', 1, 1, '{"extended_metrics": {"total_ballots": 2}}'),
                ('election', 'contest-1', 'town', 50, 59, '{"extended_metrics": {"total_ballots": 62}}');"#,
        )?;

        let (_, files) = build(&database)?;

        let results = &files["results-0.json"];
        assert_eq!(results["results_contest"][0]["total_ballots"], 64);
        assert_eq!(results["results_area_contest"][0]["total_ballots"], 64);
        assert_eq!(results["results_area_contest"][1]["total_ballots"], 62);
        Ok(())
    }

    fn add_types(database: &NamedTempFile, tallied_contests: &str) -> Result<()> {
        let tally = NamedTempFile::new()?;
        Connection::open(tally.path())?.execute_batch(tallied_contests)?;
        add_contest_types(database.path(), tally.path(), "office")
    }

    #[test]
    fn contests_have_the_type_in_their_annotation_and_each_first_area_the_ones_inside_it(
    ) -> Result<()> {
        let database = database(&format!(
            r#"UPDATE contest SET presentation = '{{"sort_order": 5}}' WHERE id = 'contest-1';
            INSERT INTO contest VALUES ('contest-3', 'election', NULL);
            INSERT INTO area VALUES
                ('region-a', 'A', NULL, NULL), ('region-b', 'B', NULL, NULL);{MANY_AREAS}
            INSERT INTO results_area_contest VALUES
                ('election', 'contest-1', 'area-0', 5, 4, NULL);"#
        ))?;
        add_types(
            &database,
            r#"CREATE TABLE contest (id TEXT, annotations TEXT);
            INSERT INTO contest VALUES
                ('contest-1', '{"office": 1, "internal": "note"}'),
                ('contest-2', '{"office": "mayor"}'), ('contest-3', '{"office": "judge"}');"#,
        )?;

        let (lookup, files) = build(&database)?;

        // In the order of the contests. No area has results of contest 3.
        assert_eq!(lookup.contest_types, ["mayor", "1"]);
        let roots = lookup
            .roots
            .iter()
            .map(|root| (&*root.id, root.contest_types.join(", ")))
            .collect::<Vec<_>>();
        assert_eq!(
            roots,
            [
                ("region-a", "mayor".to_string()),
                ("region-b", "mayor, 1".to_string())
            ]
        );
        let results = &files["results-region-b-0.json"];
        assert_eq!(ids(&results["contest"], "type"), ["1", "mayor"]);
        assert!(!results.to_string().contains("internal"));
        Ok(())
    }

    #[test]
    fn contests_without_that_annotation_have_no_type() -> Result<()> {
        for tallied_contests in [
            r#"CREATE TABLE contest (id TEXT, annotations TEXT);
            INSERT INTO contest VALUES ('contest-1', NULL), ('contest-2', '{"other": "mayor"}');"#,
            "CREATE TABLE contest (id TEXT);",
        ] {
            let database = database(
                "INSERT INTO area VALUES ('north', 'North', NULL, NULL);
                INSERT INTO results_area_contest VALUES
                    ('election', 'contest-1', 'north', 50, 40, NULL);",
            )?;
            add_types(&database, tallied_contests)?;

            let (lookup, files) = build(&database)?;

            assert_eq!(serde_json::to_value(lookup)?.get("contest_types"), None);
            assert_eq!(files["results-0.json"]["contest"][0].get("type"), None);
        }
        Ok(())
    }

    #[test]
    fn a_type_only_has_to_be_chosen_when_every_contest_has_one() -> Result<()> {
        use ResultsWebsiteContestTypeFilter::{Optional, Required};

        for (annotations, wanted_filter, expected_filter) in [
            (r#"{"office": "mayor"}"#, Required, Required),
            (r#"{"office": "mayor"}"#, Optional, Optional),
            (r#"{"other": "mayor"}"#, Required, Optional),
        ] {
            let database = database(
                "INSERT INTO area VALUES ('north', 'North', NULL, NULL);
                INSERT INTO results_area_contest VALUES
                    ('election', 'contest-1', 'north', 50, 40, NULL),
                    ('election', 'contest-2', 'north', 50, 40, NULL);",
            )?;
            add_types(
                &database,
                &format!(
                    r#"CREATE TABLE contest (id TEXT, annotations TEXT);
                    INSERT INTO contest VALUES
                        ('contest-1', '{{"office": "judge"}}'), ('contest-2', '{annotations}');"#
                ),
            )?;

            let (lookup, _) = build_with_filter(&database, wanted_filter)?;

            assert_eq!(lookup.contest_type_filter, expected_filter, "{annotations}");
        }
        Ok(())
    }

    #[test]
    fn only_contests_of_all_areas_are_shown_before_choosing_one() -> Result<()> {
        // Contest 1 is held everywhere, although the country itself doesn't have it.
        let database = database(
            "INSERT INTO area VALUES
                ('country', 'Country', NULL, NULL), ('north', 'North', NULL, 'country'),
                ('south', 'South', NULL, 'country'), ('town', 'Town', NULL, 'south'),
                ('abroad', 'Abroad', NULL, NULL);
            INSERT INTO results_area_contest VALUES
                ('election', 'contest-1', 'north', 50, 40, NULL),
                ('election', 'contest-1', 'south', 0, 0, NULL),
                ('election', 'contest-1', 'town', 30, 20, NULL),
                ('election', 'contest-1', 'abroad', 5, 5, NULL),
                ('election', 'contest-2', 'abroad', 5, 4, NULL);",
        )?;

        let (lookup, _) = build(&database)?;

        assert_eq!(ids(&lookup.dataset["contest"], "id"), ["contest-1"]);
        assert_eq!(ids(&lookup.dataset["candidate"], "id"), ["candidate-1"]);
        assert_eq!(lookup.dataset["results_contest"][0]["total_votes"], 60);
        Ok(())
    }

    /// 3,000 areas, most of them in the first of two regions.
    const MANY_AREAS: &str = "
        WITH RECURSIVE number(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM number WHERE n < 2999)
        INSERT INTO area
            SELECT 'area-' || n, 'Area ' || n, NULL, iif(n % 3, 'region-a', 'region-b') FROM number;
        INSERT INTO results_area_contest
            SELECT 'election', 'contest-2', id, rowid, rowid, NULL FROM area;";

    #[test]
    fn many_areas_are_split_by_the_one_that_contains_them() -> Result<()> {
        let database = database(&format!(
            "INSERT INTO area VALUES
                ('region-a', 'A', NULL, NULL), ('region-b', 'B', NULL, NULL);{MANY_AREAS}"
        ))?;

        let (lookup, files) = build(&database)?;

        let roots = lookup.roots.iter().map(|root| (&*root.id, &*root.label));
        assert_eq!(
            roots.collect::<Vec<_>>(),
            [("region-a", "A"), ("region-b", "B")]
        );
        for (region, area_count) in [("region-a", 2001), ("region-b", 1001)] {
            let list = files[&format!("areas-{region}.json")].as_array().unwrap();
            assert_eq!(list.len(), area_count);
            for position in [0, 31, 32, area_count - 1] {
                let file = position / lookup.areas_per_results_file;
                let results =
                    &files[&format!("results-{region}-{file}.json")]["results_area_contest"];
                assert!(ids(results, "area_id").contains(&list[position][0].as_str().unwrap()));
            }
            // To download, the results of all of them are together.
            let download = &files[&format!("download-{region}.json")];
            let listed = list.iter().filter_map(|area| area[0].as_str());
            assert_eq!(
                ids(&download["results_area_contest"], "area_id"),
                listed.collect::<Vec<_>>()
            );
        }
        assert_eq!(ids(&files["contests.json"]["contest"], "id"), ["contest-2"]);
        Ok(())
    }

    #[test]
    fn an_area_that_contains_all_the_others_does_not_keep_them_in_one_list() -> Result<()> {
        let database = database(&format!(
            "INSERT INTO area VALUES
                ('country', 'Country', NULL, NULL), ('mainland', 'Mainland', NULL, 'country'),
                ('region-a', 'A', NULL, 'mainland'), ('region-b', 'B', NULL, 'mainland');{MANY_AREAS}"
        ))?;

        let (lookup, files) = build(&database)?;

        assert_eq!(lookup.first_level, 3);
        assert_eq!(lookup.roots.len(), 2);
        assert_eq!(
            files["areas-region-a.json"][0],
            json!(["region-a", null, "A"])
        );
        assert_eq!(ids(&lookup.dataset["contest"], "id"), ["contest-2"]);
        Ok(())
    }

    #[test]
    fn an_only_area_is_listed() -> Result<()> {
        let database = database("INSERT INTO area VALUES ('all', 'All', NULL, NULL);")?;

        let (lookup, files) = build(&database)?;

        assert_eq!(lookup.first_level, 1);
        assert_eq!(files["areas.json"], json!([["all", null, "All"]]));
        Ok(())
    }
}
