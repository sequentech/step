// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The results of the areas that an event doesn't publish on their own.
//!
//! An event can set the last level of its areas to publish. The results of the areas
//! below it are added here to those of the area at that level that contains them, in
//! the copy of the tally that a publication takes all its results from. What is
//! published is always a new file, so nothing about those areas is left in it.

use crate::services::results_publication::table_exists;
use crate::services::results_publication_areas::{columns_of, preferential_algorithms};
use anyhow::{bail, Result};
use rusqlite::{Connection, OptionalExtension};
use sequent_core::services::translations::DEFAULT_LANG;
use serde_json::json;
use std::num::NonZeroU32;
use std::path::Path;

/// The counts of a contest in an area, each with the one it is a percentage of.
const CONTEST_COUNTS: &[(&str, Option<&str>)] = &[
    ("elegible_census", None),
    ("total_votes", Some("elegible_census")),
    ("total_auditable_votes", Some("elegible_census")),
    ("total_valid_votes", Some("total_votes")),
    ("total_invalid_votes", Some("total_votes")),
    ("explicit_invalid_votes", Some("total_votes")),
    ("implicit_invalid_votes", Some("total_votes")),
    ("total_blank_votes", Some("total_votes")),
    ("explicit_blank_votes", Some("total_votes")),
    ("implicit_blank_votes", Some("total_votes")),
];

/// Replaces the results by area in `database` with those of the areas down to
/// `last_level`, which include the ones of the areas below it, added up as in the tally.
/// The areas that no other contains are at level 1.
pub fn hide_areas_below(database: &Path, last_level: NonZeroU32) -> Result<()> {
    let conn = Connection::open(database)?;
    conn.execute_batch("CREATE INDEX area_by_container ON area (parent_id);")?;
    conn.execute(
        "CREATE TABLE area_shown_as AS
        WITH RECURSIVE tree(id, level, shown_as) AS (
            SELECT id, 1, id FROM area WHERE parent_id IS NULL
            UNION ALL
            SELECT area.id, level + 1, iif(level < ?1, area.id, shown_as)
            FROM tree JOIN area ON area.parent_id = tree.id
        )
        SELECT id, shown_as FROM tree",
        [last_level.get()],
    )?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX area_shown_as_by_id ON area_shown_as (id);
        CREATE INDEX area_shown_as_by_shown_area ON area_shown_as (shown_as);",
    )?;

    let contest_counts = CONTEST_COUNTS.iter().map(|(count, _)| *count);
    for (table, ids, counts) in [
        (
            "results_election_area",
            "results_event_id, election_id",
            vec!["blank_ballots"],
        ),
        (
            "results_area_contest",
            "results_event_id, contest_id",
            contest_counts.collect(),
        ),
        (
            "results_area_contest_candidate",
            "results_event_id, contest_id, candidate_id",
            vec!["cast_votes"],
        ),
    ] {
        add_up(&conn, table, ids, &counts)?;
    }
    conn.execute_batch(
        "CREATE INDEX results_area_contest_by_area ON results_area_contest (area_id, contest_id);
        CREATE INDEX tallied_area_contest_by_area ON tallied_results_area_contest (area_id);",
    )?;

    leave_out_preferential_contests(&conn)?;
    add_up_metrics(&conn)?;
    work_out_percentages(&conn)?;
    rank_candidates(&conn)
}

/// The areas whose results are in those of `area_id`: itself and the ones hidden in it.
pub fn areas_shown_in(database: &Path, area_id: &str) -> Result<Vec<String>> {
    let conn = Connection::open(database)?;
    if !table_exists(&conn, "area_shown_as") {
        return Ok(vec![area_id.to_string()]);
    }
    let mut statement = conn.prepare("SELECT id FROM area_shown_as WHERE shown_as = ?1")?;
    let ids = statement.query_map([area_id], |row| row.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// Makes a single row of those with the same `ids` in areas that are shown as the same
/// one, with their `counts` added up and `area_count`, the number of rows it is made of.
/// The other columns have the values of one of them, except for those about the area.
fn add_up(conn: &Connection, table: &str, ids: &str, counts: &[&str]) -> Result<()> {
    let unplaced = conn
        .query_row(
            &format!(
                "SELECT area_id FROM {table}
                WHERE area_id NOT IN (SELECT id FROM area_shown_as) LIMIT 1"
            ),
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if let Some(area_id) = unplaced {
        bail!("Area {area_id} has results, but its level is unknown: an area above it is missing");
    }

    let columns = columns_of(conn, table)?
        .iter()
        .map(|column| match column.as_str() {
            "area_id" => "shown_as AS area_id".to_string(),
            "name" => "(SELECT name FROM area WHERE area.id = shown_as) AS name".to_string(),
            "labels" => "MAX(iif(area_id = shown_as, labels, NULL)) AS labels".to_string(),
            count if counts.contains(&count) => format!("SUM({count}) AS {count}"),
            other => format!("tallied.{other}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute_batch(&format!(
        "ALTER TABLE {table} RENAME TO tallied_{table};
        CREATE TABLE {table} AS
            SELECT {columns}, COUNT(*) AS area_count
            FROM tallied_{table} AS tallied JOIN area_shown_as ON area_shown_as.id = area_id
            GROUP BY {ids}, shown_as
            ORDER BY MIN(tallied.rowid);"
    ))?;
    Ok(())
}

/// The votes of a preferential contest are counted in rounds, so its results in several
/// areas can't be added up.
fn leave_out_preferential_contests(conn: &Connection) -> Result<()> {
    let algorithms = json!(preferential_algorithms(conn)?).to_string();
    for table in ["results_area_contest", "results_area_contest_candidate"] {
        conn.execute(
            &format!(
                "DELETE FROM {table} WHERE area_count > 1 AND contest_id IN (
                    SELECT id FROM contest
                    WHERE counting_algorithm IN (SELECT value FROM json_each(?1))
                )"
            ),
            [&algorithms],
        )?;
    }
    Ok(())
}

/// Adds up the metrics of the tally, except for the weight, which is the one of a single
/// area. As in the tally, there are no votes by channel when those of an area are unknown.
fn add_up_metrics(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE added_metric AS
            SELECT results_event_id, contest_id, area_id, is_channel, key, SUM(value) AS total
            FROM (
                SELECT results_event_id, contest_id, shown_as AS area_id,
                    FALSE AS is_channel, metric.key, metric.value
                FROM tallied_results_area_contest
                JOIN area_shown_as ON area_shown_as.id = area_id
                JOIN json_each(annotations, '$.extended_metrics') AS metric
                WHERE metric.type = 'integer' AND metric.key <> 'weight'
                UNION ALL
                SELECT results_event_id, contest_id, shown_as, TRUE, channel.key, channel.value
                FROM tallied_results_area_contest
                JOIN area_shown_as ON area_shown_as.id = area_id
                JOIN json_each(annotations, '$.extended_metrics.votes_by_channel') AS channel
            )
            GROUP BY results_event_id, contest_id, area_id, is_channel, key;
        CREATE INDEX added_metric_by_area ON added_metric (area_id, contest_id);
        UPDATE results_area_contest AS result SET annotations = (
            SELECT json_object('extended_metrics', json_patch(
                json_group_object(key, total) FILTER (WHERE NOT is_channel),
                iif(
                    SUM(total) FILTER (WHERE is_channel)
                        = total_votes + total_auditable_votes
                            + SUM(total) FILTER (WHERE key = 'total_declined_to_vote'),
                    json_object(
                        'votes_by_channel',
                        json_group_object(key, total) FILTER (WHERE is_channel)
                    ),
                    '{}'
                )
            ))
            FROM added_metric AS metric
            WHERE metric.area_id = result.area_id
                AND metric.contest_id = result.contest_id
                AND metric.results_event_id = result.results_event_id
            HAVING COUNT(*) > 0
        ) WHERE area_count > 1;",
    )?;
    Ok(())
}

fn work_out_percentages(conn: &Connection) -> Result<()> {
    // Each ballot of an area counts in all the contests that the area has in the election.
    const BALLOTS: &str = "(
        SELECT SUM(ballots) FROM (
            SELECT MAX(total_votes) AS ballots
            FROM area_shown_as JOIN tallied_results_area_contest AS tallied
                ON tallied.area_id = area_shown_as.id
            WHERE shown_as = results_election_area.area_id
                AND tallied.election_id = results_election_area.election_id
                AND tallied.results_event_id = results_election_area.results_event_id
            GROUP BY tallied.area_id
        )
    )";
    for (table, counts) in [
        ("results_area_contest", CONTEST_COUNTS),
        (
            "results_election_area",
            &[("blank_ballots", Some(BALLOTS))][..],
        ),
    ] {
        let columns = columns_of(conn, table)?;
        for (count, base) in counts {
            let percentage = format!("{count}_percent");
            if let Some(base) = base.filter(|_| columns.contains(&percentage)) {
                conn.execute_batch(&format!(
                    "UPDATE {table} SET {percentage} = MIN({count} * 1.0 / MAX({base}, 1), 1)
                    WHERE area_count > 1 AND {count} IS NOT NULL;"
                ))?;
            }
        }
    }
    Ok(())
}

/// Gives the candidates their percentage of the votes and their winning position, with
/// the same rules as the tally.
fn rank_candidates(conn: &Connection) -> Result<()> {
    conn.execute(
        r#"WITH option AS (
            SELECT
                candidate.id,
                contest.is_acclaimed,
                COALESCE(contest.winning_candidates_num, 1) AS winners,
                candidate.presentation ->> '$.is_explicit_blank' IS TRUE
                    OR candidate.presentation ->> '$.is_explicit_invalid' IS TRUE AS is_explicit,
                candidate.presentation ->> '$.is_disabled' IS TRUE AS is_disabled,
                candidate.presentation ->> ('$.i18n."' || COALESCE(
                    (
                        SELECT presentation ->> '$.language_conf.default_language_code'
                        FROM election_event
                    ),
                    ?1
                ) || '".name') AS name
            FROM candidate JOIN contest ON contest.id = candidate.contest_id
        ),
        ranked AS (
            SELECT
                votes.rowid AS votes_row,
                is_acclaimed,
                winners,
                is_explicit OR is_disabled AS cannot_win,
                ROW_NUMBER() OVER (
                    PARTITION BY result.rowid, is_explicit OR is_disabled
                    ORDER BY cast_votes DESC, name, candidate_id
                ) AS position,
                iif(
                    is_explicit,
                    COALESCE(
                        NULLIF(result.annotations ->> '$.extended_metrics.total_ballots', 0),
                        total_votes
                    ),
                    COALESCE(
                        NULLIF(result.annotations ->> '$.extended_metrics.total_weight', 0),
                        total_valid_votes - total_blank_votes
                    )
                ) AS base
            FROM results_area_contest AS result
            JOIN results_area_contest_candidate AS votes
                USING (results_event_id, contest_id, area_id)
            JOIN option ON option.id = candidate_id
            WHERE result.area_count > 1
        )
        UPDATE results_area_contest_candidate AS votes SET
            cast_votes_percent = MIN(cast_votes * 1.0 / MAX(base, 1), 1),
            winning_position = CASE
                WHEN is_acclaimed THEN winning_position
                WHEN position <= winners AND NOT cannot_win THEN position
            END
        FROM ranked WHERE votes.rowid = votes_row"#,
        [DEFAULT_LANG],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use rusqlite::{types::Value as SqlValue, Connection};
    use sequent_core::ballot::{Candidate, CandidatePresentation, Contest};
    use sequent_core::types::ceremonies::CountingAlgType;
    use serde_json::{json, Map, Value};
    use std::collections::BTreeMap;
    use tempfile::NamedTempFile;
    use velvet::pipes::do_tally::{
        BlankVotes, CandidateResult, ContestResult, ExtendedMetricsContest, InvalidVotes,
    };
    use velvet::pipes::mark_winners::MarkWinners;

    const SCHEMA: &str = r#"
        CREATE TABLE area (id TEXT PRIMARY KEY, name TEXT, parent_id TEXT);
        CREATE TABLE election_event (id TEXT PRIMARY KEY, presentation TEXT);
        CREATE TABLE contest (
            id TEXT PRIMARY KEY, election_id TEXT, presentation TEXT, counting_algorithm TEXT,
            winning_candidates_num INTEGER, is_acclaimed BOOLEAN
        );
        CREATE TABLE candidate (id TEXT PRIMARY KEY, contest_id TEXT, presentation TEXT);
        CREATE TABLE results_election_area (
            id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))), election_id TEXT, area_id TEXT,
            results_event_id TEXT, name TEXT, blank_ballots INTEGER, blank_ballots_percent REAL
        );
        CREATE TABLE results_area_contest (
            id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))), election_id TEXT,
            contest_id TEXT, area_id TEXT, results_event_id TEXT, labels TEXT, annotations TEXT,
            elegible_census INTEGER,
            total_votes INTEGER, total_votes_percent REAL,
            total_auditable_votes INTEGER, total_auditable_votes_percent REAL,
            total_valid_votes INTEGER, total_valid_votes_percent REAL,
            total_invalid_votes INTEGER, total_invalid_votes_percent REAL,
            explicit_invalid_votes INTEGER, explicit_invalid_votes_percent REAL,
            implicit_invalid_votes INTEGER, implicit_invalid_votes_percent REAL,
            total_blank_votes INTEGER, total_blank_votes_percent REAL,
            explicit_blank_votes INTEGER, explicit_blank_votes_percent REAL,
            implicit_blank_votes INTEGER, implicit_blank_votes_percent REAL
        );
        CREATE TABLE results_area_contest_candidate (
            id TEXT PRIMARY KEY DEFAULT (lower(hex(randomblob(16)))), election_id TEXT,
            contest_id TEXT, candidate_id TEXT, area_id TEXT, results_event_id TEXT, labels TEXT,
            cast_votes INTEGER, cast_votes_percent REAL, winning_position INTEGER
        );
        INSERT INTO election_event VALUES
            ('event', '{"language_conf": {"default_language_code": "es"}}');
        INSERT INTO area VALUES
            ('region', 'Region', NULL), ('town', 'Town', 'region'),
            ('village', 'Village', 'region'), ('street-1', 'Street 1', 'town'),
            ('street-2', 'Street 2', 'town'), ('corner', 'Corner', 'street-2');
    "#;

    /// The results that the tally has for a contest in an area.
    type AreaResults = (&'static str, ContestResult);
    /// The row of a contest in an area and those of its candidates, by the ids of the
    /// contest and the area.
    type SavedResults = BTreeMap<(String, String), (Value, Vec<Value>)>;

    /// A contest with two winners. The order of the names isn't the one of the ids.
    fn contest(id: &str) -> Contest {
        let candidate = |key: &str, name: &str, presentation: CandidatePresentation| Candidate {
            id: format!("{id}-{key}"),
            name: Some(name.to_string()),
            presentation: Some(presentation),
            ..Default::default()
        };
        let plain = CandidatePresentation::new;
        Contest {
            id: id.to_string(),
            election_id: "election".to_string(),
            winning_candidates_num: 2,
            counting_algorithm: Some(CountingAlgType::PluralityAtLarge),
            candidates: vec![
                candidate("a", "Zoe", plain()),
                candidate("b", "Ana", plain()),
                candidate("c", "Luis", plain()),
                candidate(
                    "withdrawn",
                    "Ada",
                    CandidatePresentation {
                        is_disabled: Some(true),
                        ..plain()
                    },
                ),
                candidate(
                    "blank",
                    "Blank",
                    CandidatePresentation {
                        is_explicit_blank: Some(true),
                        ..plain()
                    },
                ),
                candidate(
                    "null",
                    "Null",
                    CandidatePresentation {
                        is_explicit_invalid: Some(true),
                        ..plain()
                    },
                ),
            ],
            ..Default::default()
        }
    }

    /// The results of a contest from the votes for each of its options, the implicit
    /// blank and invalid votes, and the census.
    fn results(
        contest: &Contest,
        votes: [u64; 6],
        [implicit_blank, implicit_invalid]: [u64; 2],
        census: u64,
    ) -> ContestResult {
        let [a, b, c, withdrawn, blank, invalid] = votes;
        let votes_for_candidates = a + b + c + withdrawn;
        let total_blank_votes = blank + implicit_blank;
        let total_invalid_votes = invalid + implicit_invalid;
        let total_valid_votes = votes_for_candidates + total_blank_votes;
        let total_votes = total_valid_votes + total_invalid_votes;
        let auditable_votes = census / 10;
        let mut result = ContestResult {
            contest: contest.clone(),
            census,
            auditable_votes,
            total_votes,
            total_valid_votes,
            total_invalid_votes,
            total_blank_votes,
            blank_votes: BlankVotes::new(blank, implicit_blank),
            invalid_votes: InvalidVotes::new(invalid, implicit_invalid),
            candidate_result: contest
                .candidates
                .iter()
                .zip(votes)
                .map(|(candidate, total_count)| CandidateResult {
                    candidate: candidate.clone(),
                    percentage_votes: 0.0,
                    total_count,
                })
                .collect(),
            extended_metrics: Some(ExtendedMetricsContest {
                votes_actually: votes_for_candidates,
                expected_votes: total_valid_votes,
                total_ballots: total_votes,
                total_weight: votes_for_candidates,
                ..Default::default()
            }),
            ..Default::default()
        };
        set_channels(
            &mut result,
            json!({"online": total_votes + auditable_votes}),
        );
        result
    }

    fn set_channels(result: &mut ContestResult, votes_by_channel: Value) {
        if let Some(metrics) = result.extended_metrics.as_mut() {
            metrics.votes_by_channel = serde_json::from_value(votes_by_channel).unwrap();
        }
    }

    /// The rows that the tally saves for the results of a contest in an area.
    fn saved(area_id: &str, result: &ContestResult) -> (Value, Vec<Value>) {
        let result = result.calculate_percentages();
        let winners = MarkWinners::get_winners(&result);
        let candidates = result
            .candidate_result
            .iter()
            .map(|candidate| {
                json!({
                    "contest_id": result.contest.id,
                    "area_id": area_id,
                    "candidate_id": candidate.candidate.id,
                    "cast_votes": candidate.total_count,
                    "cast_votes_percent": fraction(candidate.percentage_votes),
                    "winning_position": winners
                        .iter()
                        .find(|winner| winner.candidate.id == candidate.candidate.id)
                        .map(|winner| winner.winning_position),
                })
            })
            .collect();
        let contest = json!({
            "contest_id": result.contest.id,
            "area_id": area_id,
            "elegible_census": result.census,
            "total_votes": result.total_votes,
            "total_votes_percent": fraction(result.percentage_total_votes),
            "total_auditable_votes": result.auditable_votes,
            "total_auditable_votes_percent": fraction(result.percentage_auditable_votes),
            "total_valid_votes": result.total_valid_votes,
            "total_valid_votes_percent": fraction(result.percentage_total_valid_votes),
            "total_invalid_votes": result.total_invalid_votes,
            "total_invalid_votes_percent": fraction(result.percentage_total_invalid_votes),
            "explicit_invalid_votes": result.invalid_votes.explicit,
            "explicit_invalid_votes_percent": fraction(result.percentage_invalid_votes_explicit),
            "implicit_invalid_votes": result.invalid_votes.implicit,
            "implicit_invalid_votes_percent": fraction(result.percentage_invalid_votes_implicit),
            "total_blank_votes": result.total_blank_votes,
            "total_blank_votes_percent": fraction(result.percentage_total_blank_votes),
            "explicit_blank_votes": result.blank_votes.explicit,
            "explicit_blank_votes_percent": fraction(result.percentage_blank_votes_explicit),
            "implicit_blank_votes": result.blank_votes.implicit,
            "implicit_blank_votes_percent": fraction(result.percentage_blank_votes_implicit),
            "annotations": {"extended_metrics": result.extended_metrics},
        });
        (contest, candidates)
    }

    /// Percentages are saved from 0 to 1. The last digits depend on how they are worked out.
    fn fraction(percentage: f64) -> f64 {
        (percentage * 1e7).round() / 1e9
    }

    /// The same for the results of several areas added up, in which there isn't a weight:
    /// it's the one of an area.
    fn saved_together(area_id: &str, parts: &[&ContestResult]) -> Result<(Value, Vec<Value>)> {
        let (first, others) = parts.split_first().context("No results")?;
        let total = others
            .iter()
            .try_fold((*first).clone(), |total, part| total.aggregate(part, true))?;
        let (mut contest, mut candidates) = saved(area_id, &total);
        contest["annotations"]["extended_metrics"]
            .as_object_mut()
            .context("No metrics")?
            .remove("weight");
        candidates.sort_by_key(|candidate| candidate["candidate_id"].to_string());
        Ok((contest, candidates))
    }

    fn insert(conn: &Connection, table: &str, row: &Value) -> Result<()> {
        let row = row.as_object().context("Not a row")?;
        let columns = row.keys().cloned().collect::<Vec<_>>().join(", ");
        let values = row
            .keys()
            .map(|column| format!("?1 ->> '$.{column}'"))
            .collect::<Vec<_>>()
            .join(", ");
        conn.execute(
            &format!("INSERT INTO {table} ({columns}) SELECT {values}"),
            [serde_json::to_string(row)?],
        )?;
        Ok(())
    }

    /// The database of a tally with those results.
    fn tally(results: &[AreaResults]) -> Result<NamedTempFile> {
        let file = NamedTempFile::new()?;
        let conn = Connection::open(file.path())?;
        conn.execute_batch(SCHEMA)?;
        let contests = results
            .iter()
            .map(|(_, result)| (&result.contest.id, &result.contest))
            .collect::<BTreeMap<_, _>>();
        for contest in contests.into_values() {
            insert(
                &conn,
                "contest",
                &json!({
                    "id": contest.id,
                    "election_id": contest.election_id,
                    "counting_algorithm": contest.counting_algorithm,
                    "winning_candidates_num": contest.winning_candidates_num,
                    "is_acclaimed": contest.is_acclaimed,
                }),
            )?;
            for candidate in &contest.candidates {
                let mut presentation = serde_json::to_value(&candidate.presentation)?;
                presentation["i18n"] = json!({
                    // The names in the other languages have another order.
                    "en": {"name": candidate.id},
                    "es": {"name": candidate.name},
                });
                insert(
                    &conn,
                    "candidate",
                    &json!({
                        "id": candidate.id, "contest_id": contest.id, "presentation": presentation,
                    }),
                )?;
            }
        }
        for (area_id, result) in results {
            let common = json!({"election_id": "election", "results_event_id": "results"});
            let with_common = |row: Value| {
                let mut row: Map<String, Value> = serde_json::from_value(row)?;
                row.extend(serde_json::from_value::<Map<_, _>>(common.clone())?);
                anyhow::Ok(Value::Object(row))
            };
            let (contest, candidates) = saved(area_id, result);
            insert(&conn, "results_area_contest", &with_common(contest)?)?;
            for candidate in candidates {
                insert(
                    &conn,
                    "results_area_contest_candidate",
                    &with_common(candidate)?,
                )?;
            }
        }
        Ok(file)
    }

    fn rows(conn: &Connection, table: &str) -> Result<Vec<Value>> {
        let columns = conn
            .prepare(&format!("SELECT * FROM {table}"))?
            .column_names()
            .into_iter()
            .filter(|column| {
                ![
                    "id",
                    "election_id",
                    "results_event_id",
                    "labels",
                    "area_count",
                ]
                .contains(column)
            })
            .map(|column| match column {
                "annotations" => "'annotations', json(annotations)".to_string(),
                _ if column.ends_with("_percent") => format!("'{column}', round({column}, 9)"),
                _ => format!("'{column}', {column}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut statement = conn.prepare(&format!("SELECT json_object({columns}) FROM {table}"))?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    /// The results left in a database.
    fn left_in(database: &NamedTempFile) -> Result<SavedResults> {
        let conn = Connection::open(database.path())?;
        let key = |row: &Value| {
            let text = |column: &str| row[column].as_str().unwrap_or_default().to_string();
            (text("contest_id"), text("area_id"))
        };
        let mut left = SavedResults::new();
        for row in rows(&conn, "results_area_contest")? {
            let former = left.insert(key(&row), (row, Vec::new()));
            assert!(former.is_none(), "An area has a contest twice");
        }
        for row in rows(&conn, "results_area_contest_candidate")? {
            let (_, candidates) = left
                .get_mut(&key(&row))
                .context("Candidates without their contest")?;
            candidates.push(row);
        }
        for (_, candidates) in left.values_mut() {
            candidates.sort_by_key(|candidate| candidate["candidate_id"].to_string());
        }
        Ok(left)
    }

    fn level(level: u32) -> Result<NonZeroU32> {
        NonZeroU32::new(level).context("Not a level")
    }

    fn hidden_below(last_level: u32, results: &[AreaResults]) -> Result<SavedResults> {
        let database = tally(results)?;
        hide_areas_below(database.path(), level(last_level)?)?;
        left_in(&database)
    }

    fn key(contest: &str, area: &str) -> (String, String) {
        (contest.to_string(), area.to_string())
    }

    #[test]
    fn hidden_areas_are_added_to_the_one_that_contains_them_as_in_the_tally() -> Result<()> {
        let contest = contest("contest");
        // In the town, Zoe and Luis have the same votes. In the region, Ana wins.
        let results = [
            (
                "region",
                results(&contest, [0, 90, 0, 0, 1, 0], [0, 2], 200),
            ),
            ("town", results(&contest, [3, 1, 0, 2, 0, 0], [1, 0], 11)),
            ("village", results(&contest, [7, 5, 6, 0, 2, 3], [4, 1], 41)),
            (
                "street-1",
                results(&contest, [10, 0, 5, 0, 40, 1], [0, 0], 77),
            ),
            (
                "street-2",
                results(&contest, [0, 0, 0, 0, 0, 0], [0, 0], 13),
            ),
            (
                "corner",
                results(&contest, [2, 3, 10, 9, 0, 50], [3, 6], 99),
            ),
        ];
        let part = |area: &str| &results.iter().find(|(id, _)| *id == area).unwrap().1;
        let before = left_in(&tally(&results)?)?;
        let as_before = |area: &str| before[&key("contest", area)].clone();

        for (last_level, shown_areas) in [
            (
                1,
                vec![(
                    "region",
                    vec![
                        "region", "town", "village", "street-1", "street-2", "corner",
                    ],
                )],
            ),
            (
                2,
                vec![
                    ("region", vec!["region"]),
                    ("town", vec!["town", "street-1", "street-2", "corner"]),
                    ("village", vec!["village"]),
                ],
            ),
            (
                3,
                vec![
                    ("region", vec!["region"]),
                    ("town", vec!["town"]),
                    ("village", vec!["village"]),
                    ("street-1", vec!["street-1"]),
                    ("street-2", vec!["street-2", "corner"]),
                ],
            ),
            (
                4,
                results
                    .iter()
                    .map(|(area, _)| (*area, vec![*area]))
                    .collect(),
            ),
        ] {
            let expected = shown_areas
                .into_iter()
                .map(|(area, parts)| {
                    let shown = if parts.len() > 1 {
                        let parts = parts.into_iter().map(part).collect::<Vec<_>>();
                        saved_together(area, &parts)?
                    } else {
                        as_before(area)
                    };
                    Ok((key("contest", area), shown))
                })
                .collect::<Result<SavedResults>>()?;

            assert_eq!(
                hidden_below(last_level, &results)?,
                expected,
                "Last level {last_level}"
            );
        }

        let (_, candidates) = saved_together(
            "town",
            &["town", "street-1", "street-2", "corner"].map(part),
        )?;
        let position = |id: &str| {
            let candidate = candidates.iter().find(|row| row["candidate_id"] == id);
            candidate.map(|row| (row["cast_votes"].as_u64(), row["winning_position"].as_u64()))
        };
        assert_eq!(position("contest-c"), Some((Some(15), Some(1))));
        assert_eq!(position("contest-a"), Some((Some(15), Some(2))));
        Ok(())
    }

    #[test]
    fn the_results_stay_as_they_were_without_areas_below_the_level() -> Result<()> {
        let (one, two) = (contest("one"), contest("two"));
        let database = tally(&[
            ("village", results(&two, [1, 2, 3, 0, 0, 1], [0, 0], 20)),
            ("corner", results(&one, [4, 0, 1, 0, 0, 0], [1, 0], 20)),
            ("village", results(&one, [0, 5, 0, 0, 2, 0], [0, 1], 30)),
        ])?;
        let all_rows = || {
            let conn = Connection::open(database.path())?;
            let contests = rows(&conn, "results_area_contest")?;
            let candidates = rows(&conn, "results_area_contest_candidate")?;
            anyhow::Ok((contests, candidates))
        };
        let before = all_rows()?;

        hide_areas_below(database.path(), level(4)?)?;

        assert_eq!(all_rows()?, before);
        Ok(())
    }

    #[test]
    fn a_contest_that_only_hidden_areas_have_is_shown_in_the_one_that_contains_them() -> Result<()>
    {
        let (one, two) = (contest("one"), contest("two"));
        let results = [
            ("street-1", results(&one, [1, 2, 3, 0, 0, 1], [0, 0], 20)),
            ("street-1", results(&two, [4, 0, 1, 0, 0, 0], [1, 0], 20)),
            ("street-2", results(&two, [0, 5, 0, 0, 2, 0], [0, 1], 30)),
        ];

        let left = hidden_below(2, &results)?;

        let mut shown = saved("town", &results[0].1);
        shown
            .1
            .sort_by_key(|candidate| candidate["candidate_id"].to_string());
        assert_eq!(
            left,
            SavedResults::from([
                (key("one", "town"), shown),
                (
                    key("two", "town"),
                    saved_together("town", &[&results[1].1, &results[2].1])?
                ),
            ])
        );
        Ok(())
    }

    #[test]
    fn preferential_contests_are_left_out_where_they_would_have_to_be_added_up() -> Result<()> {
        let contest = Contest {
            counting_algorithm: Some(CountingAlgType::InstantRunoff),
            ..contest("contest")
        };
        let results = [
            ("region", results(&contest, [1, 0, 0, 0, 0, 0], [0, 0], 5)),
            ("village", results(&contest, [4, 0, 1, 0, 0, 0], [1, 0], 20)),
            (
                "street-1",
                results(&contest, [4, 0, 1, 0, 0, 0], [1, 0], 20),
            ),
            (
                "street-2",
                results(&contest, [0, 5, 0, 0, 2, 0], [0, 1], 30),
            ),
        ];
        let areas = |left: SavedResults| {
            let areas = left
                .into_iter()
                .filter(|(_, (_, candidates))| candidates.len() == 6);
            areas.map(|((_, area), _)| area).collect::<Vec<_>>()
        };

        assert_eq!(areas(hidden_below(2, &results)?), ["region", "village"]);
        // The votes of the town are all those of a single street.
        assert_eq!(
            areas(hidden_below(2, &results[..3])?),
            ["region", "town", "village"]
        );
        Ok(())
    }

    #[test]
    fn candidates_with_the_same_votes_and_name_are_in_the_order_of_their_ids() -> Result<()> {
        let mut contest = contest("contest");
        for (candidate, id) in contest.candidates.iter_mut().zip(["3", "2", "1"]) {
            candidate.id = id.to_string();
            candidate.name = Some("Ana".to_string());
        }
        let results = [
            (
                "street-1",
                results(&contest, [2, 1, 0, 0, 0, 0], [0, 0], 10),
            ),
            (
                "street-2",
                results(&contest, [0, 1, 2, 0, 0, 0], [0, 0], 10),
            ),
        ];

        let (_, candidates) = &hidden_below(2, &results)?[&key("contest", "town")];

        let positions = candidates
            .iter()
            .map(|row| row["winning_position"].as_u64());
        assert_eq!(
            positions.collect::<Vec<_>>(),
            [Some(1), Some(2), None, None, None, None]
        );
        Ok(())
    }

    #[test]
    fn the_winners_of_an_acclaimed_contest_keep_their_order() -> Result<()> {
        let contest = Contest {
            is_acclaimed: Some(true),
            ..contest("contest")
        };
        let part = results(&contest, [0; 6], [0, 0], 20);
        let results = [("town", part.clone()), ("street-1", part)];

        let (_, candidates) = &hidden_below(2, &results)?[&key("contest", "town")];

        let positions = candidates
            .iter()
            .map(|row| row["winning_position"].as_u64());
        assert_eq!(
            positions.collect::<Vec<_>>(),
            [Some(1), Some(2), None, Some(3), None, None]
        );
        Ok(())
    }

    #[test]
    fn votes_by_channel_are_left_out_unless_every_area_with_votes_has_them() -> Result<()> {
        let contest = contest("contest");
        let mut paper = results(&contest, [1, 2, 3, 0, 0, 0], [0, 0], 40);
        set_channels(&mut paper, json!({"paper": 4, "online": 6}));
        let online = results(&contest, [5, 0, 0, 0, 0, 0], [0, 0], 20);
        let mut unknown = results(&contest, [1, 0, 0, 0, 0, 0], [0, 0], 1);
        set_channels(&mut unknown, json!({}));
        let mut empty = results(&contest, [0; 6], [0, 0], 1);
        set_channels(&mut empty, json!({}));

        for (parts, expected) in [
            ([&paper, &online], Some(json!({"online": 13, "paper": 4}))),
            ([&paper, &empty], Some(json!({"online": 6, "paper": 4}))),
            ([&paper, &unknown], None),
            ([&empty, &empty], None),
        ] {
            let results = [
                ("street-1", parts[0].clone()),
                ("street-2", parts[1].clone()),
            ];
            let left = hidden_below(2, &results)?;
            let (shown, _) = &left[&key("contest", "town")];
            assert_eq!(
                shown["annotations"]["extended_metrics"].get("votes_by_channel"),
                expected.as_ref()
            );
        }
        Ok(())
    }

    #[test]
    fn weighted_votes_are_a_percentage_of_all_the_weight() -> Result<()> {
        let contest = contest("contest");
        let weighted = |votes: [u64; 6], weight: u64| {
            let mut result = results(&contest, votes, [0, 0], 50);
            for candidate in &mut result.candidate_result {
                candidate.total_count *= weight;
            }
            if let Some(metrics) = result.extended_metrics.as_mut() {
                metrics.total_weight *= weight;
            }
            result
        };
        let results = [
            ("street-1", weighted([1, 2, 3, 0, 0, 0], 10)),
            ("street-2", weighted([4, 0, 0, 0, 0, 0], 3)),
        ];

        let left = hidden_below(2, &results)?;

        assert_eq!(
            left[&key("contest", "town")],
            saved_together("town", &[&results[0].1, &results[1].1])?
        );
        Ok(())
    }

    #[test]
    fn an_area_has_its_name_and_the_blank_ballots_of_those_hidden_in_it() -> Result<()> {
        // No contest has the ballots of all the areas: 1, 9 and 10.
        let (one, two) = (contest("one"), contest("two"));
        let database = tally(&[
            ("town", results(&one, [1, 0, 0, 0, 0, 0], [0, 0], 10)),
            ("street-1", results(&two, [2, 2, 2, 0, 0, 0], [3, 0], 10)),
            ("street-2", results(&one, [0, 0, 0, 0, 0, 0], [10, 0], 10)),
            ("street-2", results(&two, [0, 3, 0, 0, 0, 0], [7, 0], 10)),
        ])?;
        let conn = Connection::open(database.path())?;
        for (area, name, blank_ballots) in [
            ("region", "Region", 0),
            ("town", "Town", 0),
            ("street-1", "Street 1", 3),
            ("street-2", "Street 2", 7),
            ("corner", "Corner", 0),
        ] {
            insert(
                &conn,
                "results_election_area",
                &json!({
                    "election_id": "election", "results_event_id": "results", "area_id": area,
                    "name": name, "blank_ballots": blank_ballots, "blank_ballots_percent": 0.5,
                }),
            )?;
        }

        hide_areas_below(database.path(), level(2)?)?;

        let mut left = rows(&conn, "results_election_area")?;
        left.sort_by_key(|row| row["area_id"].to_string());
        assert_eq!(
            json!(left),
            json!([
                {"area_id": "region", "name": "Region", "blank_ballots": 0, "blank_ballots_percent": 0.5},
                {"area_id": "town", "name": "Town", "blank_ballots": 10, "blank_ballots_percent": 0.5},
            ])
        );
        Ok(())
    }

    #[test]
    fn nothing_about_a_hidden_area_is_left_in_the_results() -> Result<()> {
        let contest = contest("contest");
        for hidden_areas in [vec!["street-1"], vec!["street-1", "street-2"]] {
            let results = hidden_areas
                .iter()
                .map(|area| (*area, results(&contest, [1, 0, 0, 0, 0, 0], [0, 0], 10)))
                .collect::<Vec<_>>();
            let database = tally(&results)?;
            let conn = Connection::open(database.path())?;
            conn.execute_batch(
                "INSERT INTO results_election_area (election_id, results_event_id, area_id, name)
                    SELECT DISTINCT election_id, results_event_id, area_id, area.name
                    FROM results_area_contest JOIN area ON area.id = area_id;
                UPDATE results_area_contest SET labels = area_id;
                UPDATE results_area_contest_candidate SET labels = area_id;",
            )?;

            hide_areas_below(database.path(), level(2)?)?;

            for table in [
                "results_election_area",
                "results_area_contest",
                "results_area_contest_candidate",
            ] {
                let mut statement = conn.prepare(&format!("SELECT * FROM {table}"))?;
                let columns = statement.column_count();
                let mut left = statement.query([])?;
                while let Some(row) = left.next()? {
                    for column in 0..columns {
                        if let SqlValue::Text(value) = row.get(column)? {
                            assert!(!value.to_lowercase().contains("street"), "{table}: {value}");
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn the_voters_of_a_hidden_area_have_the_results_of_the_one_that_contains_it() -> Result<()> {
        let shown_in = |database: &NamedTempFile, area: &str| {
            let mut areas = areas_shown_in(database.path(), area)?;
            areas.sort();
            anyhow::Ok(areas)
        };
        let database = tally(&[])?;
        assert_eq!(shown_in(&database, "town")?, ["town"]);

        hide_areas_below(database.path(), level(2)?)?;

        assert_eq!(
            shown_in(&database, "town")?,
            ["corner", "street-1", "street-2", "town"]
        );
        assert_eq!(shown_in(&database, "village")?, ["village"]);
        assert_eq!(shown_in(&database, "region")?, ["region"]);
        Ok(())
    }

    #[test]
    fn results_of_an_area_whose_level_is_unknown_are_not_published() -> Result<()> {
        let contest = contest("contest");
        for areas in [
            "('street-1', 'Its container was deleted', 'deleted')",
            "('street-1', 'It contains itself', 'lane'), ('lane', 'Lane', 'street-1')",
            "('lane', 'It is not in the tree', NULL)",
        ] {
            let database = tally(&[("street-1", results(&contest, [1; 6], [0, 0], 10))])?;
            Connection::open(database.path())?.execute_batch(&format!(
                "DELETE FROM area; INSERT INTO area VALUES {areas};"
            ))?;

            let error = hide_areas_below(database.path(), level(2)?)
                .err()
                .with_context(|| areas.to_string())?;

            assert!(error.to_string().contains("street-1"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn the_results_of_an_earlier_tally_can_have_fewer_counts() -> Result<()> {
        let contest = contest("contest");
        let database = tally(&[
            (
                "street-1",
                results(&contest, [1, 2, 3, 0, 0, 0], [0, 0], 10),
            ),
            (
                "street-2",
                results(&contest, [1, 0, 0, 0, 0, 0], [0, 0], 10),
            ),
        ])?;
        let conn = Connection::open(database.path())?;
        conn.execute_batch(
            "ALTER TABLE results_election_area DROP COLUMN blank_ballots;
            ALTER TABLE results_election_area DROP COLUMN blank_ballots_percent;
            ALTER TABLE results_area_contest DROP COLUMN explicit_blank_votes;
            ALTER TABLE results_area_contest DROP COLUMN explicit_blank_votes_percent;
            UPDATE results_area_contest SET annotations = NULL;",
        )?;

        hide_areas_below(database.path(), level(2)?)?;

        let left = rows(&conn, "results_area_contest")?;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["area_id"], "town");
        assert_eq!(left[0]["total_votes"], 7);
        assert_eq!(left[0]["annotations"], Value::Null);
        assert_eq!(left[0].get("explicit_blank_votes"), None);
        Ok(())
    }
}
