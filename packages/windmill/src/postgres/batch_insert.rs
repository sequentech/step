// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Inserts that write many rows in several statements of bounded size.
//!
//! A tally of an event with tens of thousands of areas writes millions of
//! results rows. Sending them all as one `jsonb_to_recordset($1::jsonb)`
//! parameter keeps every row in memory several times at once (input, insert
//! struct, JSON value, bind buffer and, with `RETURNING *`, the returned
//! rows), and PostgreSQL rejects a JSONB value above about 256 MB. These
//! helpers send the rows in chunks on the caller's transaction instead, so the
//! insert stays atomic and its memory is bounded by the chunk size.

use anyhow::{bail, Context, Result};
use deadpool_postgres::Transaction;
use serde::Serialize;
use std::future::Future;

/// Largest number of rows one insert statement writes.
pub const INSERT_BATCH_ROWS: usize = 5_000;

/// Calls `write` once per chunk of at most `chunk_rows` rows, in the rows'
/// order, and checks that each call wrote its whole chunk. Returns the number
/// of rows written. No rows means no call.
pub async fn write_in_chunks<'a, T, F, Fut>(
    rows: &'a [T],
    chunk_rows: usize,
    mut write: F,
) -> Result<u64>
where
    F: FnMut(&'a [T]) -> Fut,
    Fut: Future<Output = Result<u64>>,
{
    if chunk_rows == 0 {
        bail!("chunk_rows must be positive");
    }
    let mut total: u64 = 0;
    for chunk in rows.chunks(chunk_rows) {
        let written = write(chunk).await?;
        if written != chunk.len() as u64 {
            bail!("Wrote {written} rows instead of {}", chunk.len());
        }
        total += written;
    }
    Ok(total)
}

/// Runs `sql` once per chunk of [`INSERT_BATCH_ROWS`] rows, binding the
/// chunk, converted with `to_insert`, as a JSON array to `$1`. `sql` reads
/// its rows from `jsonb_to_recordset($1::jsonb)` and returns no rows. Only
/// one chunk is converted at a time. Returns the number of rows inserted.
pub async fn insert_jsonb_in_chunks<T, I, F>(
    hasura_transaction: &Transaction<'_>,
    table: &str,
    sql: &str,
    rows: &[T],
    to_insert: F,
) -> Result<u64>
where
    I: Serialize,
    F: Fn(&T) -> Result<I>,
{
    if rows.is_empty() {
        return Ok(0);
    }
    let statement = hasura_transaction.prepare(sql).await?;
    let statement = &statement;
    let to_insert = &to_insert;
    write_in_chunks(rows, INSERT_BATCH_ROWS, |chunk| async move {
        let json_data = {
            let insert_data = chunk.iter().map(to_insert).collect::<Result<Vec<I>>>()?;
            serde_json::to_value(&insert_data)?
        };
        hasura_transaction
            .execute(statement, &[&json_data])
            .await
            .with_context(|| format!("Error inserting the {table} rows"))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use std::cell::RefCell;

    /// Writes `len` rows in chunks of `chunk_rows` and returns the chunks seen.
    async fn chunks_of(len: usize, chunk_rows: usize) -> (u64, Vec<Vec<usize>>) {
        let rows: Vec<usize> = (0..len).collect();
        let seen = RefCell::new(vec![]);
        let written = write_in_chunks(&rows, chunk_rows, |chunk| {
            seen.borrow_mut().push(chunk.to_vec());
            async move { Ok(chunk.len() as u64) }
        })
        .await
        .unwrap();
        (written, seen.into_inner())
    }

    #[tokio::test]
    async fn no_rows_make_no_statement() {
        assert_eq!(chunks_of(0, 3).await, (0, vec![]));
    }

    #[tokio::test]
    async fn one_row_makes_one_statement() {
        assert_eq!(chunks_of(1, 3).await, (1, vec![vec![0]]));
    }

    #[tokio::test]
    async fn exactly_one_chunk_makes_one_statement() {
        assert_eq!(chunks_of(3, 3).await, (3, vec![vec![0, 1, 2]]));
    }

    #[tokio::test]
    async fn one_row_over_a_chunk_makes_two_statements_in_order() {
        assert_eq!(chunks_of(4, 3).await, (4, vec![vec![0, 1, 2], vec![3]]));
    }

    #[tokio::test]
    async fn every_row_is_written_once_in_order_at_scale() {
        let len = 2 * INSERT_BATCH_ROWS + 1;
        let (written, chunks) = chunks_of(len, INSERT_BATCH_ROWS).await;
        assert_eq!(written, len as u64);
        assert_eq!(
            chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            [INSERT_BATCH_ROWS, INSERT_BATCH_ROWS, 1]
        );
        assert_eq!(chunks.concat(), (0..len).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_short_write_is_an_error() {
        let rows = [1, 2, 3];
        let result =
            write_in_chunks(&rows, 2, |chunk| async move { Ok(chunk.len() as u64 - 1) }).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn a_failed_chunk_stops_the_writes() {
        let rows = [1, 2, 3, 4, 5];
        let calls = RefCell::new(0);
        let result = write_in_chunks(&rows, 2, |_chunk| {
            *calls.borrow_mut() += 1;
            async move { Err::<u64, _>(anyhow!("boom")) }
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls.into_inner(), 1);
    }

    #[tokio::test]
    async fn a_zero_chunk_size_is_an_error() {
        let rows = [1];
        assert!(
            write_in_chunks(&rows, 0, |c| async move { Ok(c.len() as u64) })
                .await
                .is_err()
        );
    }

    /// These run against the PostgreSQL server named by `HASURA_DB__*`, with
    /// the Hasura migrations applied, inside a transaction that is rolled back.
    mod database {
        use super::super::INSERT_BATCH_ROWS;
        use crate::postgres::results_area_contest::{
            get_event_results_area_contest, insert_many_results_area_contests,
        };
        use crate::postgres::results_area_contest_candidate::insert_results_area_contest_candidates;
        use crate::services::database::hasura_test_pool;
        use chrono::{Local, TimeZone};
        use sequent_core::types::results::{ResultsAreaContest, ResultsAreaContestCandidate};
        use uuid::Uuid;

        async fn disable_triggers(transaction: &deadpool_postgres::Transaction<'_>, table: &str) {
            transaction
                .batch_execute(&format!(
                    "ALTER TABLE sequent_backend.{table} DISABLE TRIGGER ALL;"
                ))
                .await
                .unwrap();
        }

        #[tokio::test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn chunked_candidate_insert_writes_every_row_once() {
            let pool = hasura_test_pool();
            let mut client = pool.get().await.unwrap();
            let transaction = client.transaction().await.unwrap();
            disable_triggers(&transaction, "results_area_contest_candidate").await;

            let (tenant, event, results_event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let (election, contest, candidate) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let len = 2 * INSERT_BATCH_ROWS + 1;
            let rows: Vec<ResultsAreaContestCandidate> = (0..len)
                .map(|index| ResultsAreaContestCandidate {
                    id: Uuid::new_v4().to_string(),
                    tenant_id: tenant.to_string(),
                    election_event_id: event.to_string(),
                    election_id: election.to_string(),
                    contest_id: contest.to_string(),
                    area_id: Uuid::new_v4().to_string(),
                    candidate_id: candidate.to_string(),
                    results_event_id: results_event.to_string(),
                    cast_votes: Some(index as i64),
                    winning_position: Some(1),
                    points: None,
                    created_at: None,
                    last_updated_at: None,
                    labels: None,
                    annotations: None,
                    cast_votes_percent: Some(0.5.try_into().unwrap()),
                    documents: None,
                })
                .collect();

            let written = insert_results_area_contest_candidates(
                &transaction,
                &tenant.to_string(),
                &event.to_string(),
                &results_event.to_string(),
                rows,
            )
            .await
            .unwrap();
            assert_eq!(written, len as u64);

            let votes: Vec<i32> = transaction
                .query(
                    "SELECT cast_votes FROM sequent_backend.results_area_contest_candidate
                     WHERE tenant_id = $1 AND results_event_id = $2 ORDER BY cast_votes",
                    &[&tenant, &results_event],
                )
                .await
                .unwrap()
                .iter()
                .map(|row| row.get(0))
                .collect();
            assert_eq!(votes, (0..len as i32).collect::<Vec<_>>());
            transaction.rollback().await.unwrap();
        }

        #[tokio::test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn chunked_insert_many_round_trips_every_row() {
            let pool = hasura_test_pool();
            let mut client = pool.get().await.unwrap();
            let transaction = client.transaction().await.unwrap();
            disable_triggers(&transaction, "results_area_contest").await;

            let (tenant, event) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
            let (election, contest, results_event) = (
                Uuid::new_v4().to_string(),
                Uuid::new_v4().to_string(),
                Uuid::new_v4().to_string(),
            );
            let timestamp = Local.timestamp_opt(1_700_000_000, 0).unwrap();
            let percent = ordered_float::NotNan::new(0.25).unwrap();
            let mut rows: Vec<ResultsAreaContest> = (0..INSERT_BATCH_ROWS + 1)
                .map(|index| ResultsAreaContest {
                    id: Uuid::new_v4().to_string(),
                    tenant_id: tenant.clone(),
                    election_event_id: event.clone(),
                    election_id: election.clone(),
                    contest_id: contest.clone(),
                    area_id: Uuid::new_v4().to_string(),
                    results_event_id: results_event.clone(),
                    elegible_census: Some(index as i64),
                    total_votes: Some(index as i64 / 2),
                    created_at: Some(timestamp),
                    last_updated_at: Some(timestamp),
                    total_valid_votes: Some(1),
                    explicit_invalid_votes: Some(2),
                    implicit_invalid_votes: Some(3),
                    total_blank_votes: Some(4),
                    explicit_blank_votes: Some(5),
                    implicit_blank_votes: Some(6),
                    labels: None,
                    annotations: Some(serde_json::json!({ "index": index })),
                    total_valid_votes_percent: Some(percent),
                    total_invalid_votes: Some(7),
                    total_invalid_votes_percent: Some(percent),
                    explicit_invalid_votes_percent: Some(percent),
                    implicit_invalid_votes_percent: Some(percent),
                    total_blank_votes_percent: Some(percent),
                    explicit_blank_votes_percent: Some(percent),
                    implicit_blank_votes_percent: Some(percent),
                    total_votes_percent: Some(percent),
                    documents: None,
                    total_auditable_votes: Some(8),
                    total_auditable_votes_percent: Some(percent),
                })
                .collect();

            let written = insert_many_results_area_contests(&transaction, rows.clone())
                .await
                .unwrap();
            assert_eq!(written, rows.len() as u64);

            let mut read = get_event_results_area_contest(&transaction, &tenant, &event)
                .await
                .unwrap();
            rows.sort_by(|a, b| a.id.cmp(&b.id));
            read.sort_by(|a, b| a.id.cmp(&b.id));
            assert_eq!(read, rows);
            transaction.rollback().await.unwrap();
        }
    }
}
