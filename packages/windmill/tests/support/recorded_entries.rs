// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The electoral-log entries that actions recorded in the outbox, as the
//! batch task will store them. Include it with
//! `#[path = "support/recorded_entries.rs"] mod recorded_entries;`.

use deadpool_postgres::Transaction;
use electoral_log::messages::message::{Message, SigningData};
use uuid::Uuid;
use voting_crypto::signing::SigningKey;
use windmill::services::electoral_log_pending::PendingStatement;

/// The entries of `event`'s log that `tx` sees in the outbox, oldest first,
/// completed with `board`, the log's system key.
pub async fn recorded_entries(
    tx: &Transaction<'_>,
    event: Uuid,
    board: &SigningKey,
) -> Vec<Message> {
    tx.query(
        "SELECT payload FROM sequent_backend.electoral_log_outbox
          WHERE election_event_id = $1 ORDER BY seq",
        &[&event],
    )
    .await
    .unwrap()
    .into_iter()
    .map(|row| {
        let pending: PendingStatement = serde_json::from_value(row.get(0)).unwrap();
        pending
            .sign(&SigningData::new(board.clone(), "", board.clone()))
            .unwrap()
    })
    .collect()
}
