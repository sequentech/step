// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The bulletin boards the platform has created on the b4 board service,
//! with the parent/child relation between a tally board and its DKG board.
//! This is what tells trustees which boards to join.

use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use protocol_board::{BoardName, TrusteeBoard};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::ceremonies::{KeysCeremonyExecutionStatus, TallyExecutionStatus};
use sequent_core::types::hasura::core::ProtocolBoard;
use sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES;
use serde_json::Value;
use tokio_postgres::row::Row;
use tracing::instrument;
use uuid::Uuid;

pub struct ProtocolBoardWrapper(ProtocolBoard);

impl TryFrom<Row> for ProtocolBoardWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(ProtocolBoardWrapper(ProtocolBoard {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            parent_id: item
                .try_get::<_, Option<Uuid>>("parent_id")?
                .map(|i| i.to_string()),
            keys_ceremony_id: item.try_get::<_, Uuid>("keys_ceremony_id")?.to_string(),
            name: item.try_get("name")?,
            manager_message: item.try_get("manager_message")?,
            created_at: item.try_get("created_at")?,
            tally_session_id: item
                .try_get::<_, Option<Uuid>>("tally_session_id")?
                .map(|i| i.to_string()),
            batch: item.try_get::<_, Option<i32>>("batch")?.map(i64::from),
        }))
    }
}

#[derive(Debug, Clone)]
pub struct NewProtocolBoard {
    /// `None` lets the database choose it.
    pub id: Option<String>,
    pub tenant_id: String,
    pub election_event_id: String,
    pub parent_id: Option<String>,
    pub keys_ceremony_id: String,
    pub tally_session_id: Option<String>,
    pub batch: Option<i64>,
    pub name: String,
    pub manager_message: Vec<u8>,
}

/// Boards of the event, with DKG parents before their tally children.
pub async fn get_event_protocol_boards(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<ProtocolBoard>> {
    let rows = transaction.query("SELECT * FROM sequent_backend.protocol_board WHERE tenant_id=$1 AND election_event_id=$2 ORDER BY parent_id NULLS FIRST, created_at, id",
        &[&parse_uuid_v4(tenant_id)?, &parse_uuid_v4(election_event_id)?]).await?;
    rows.into_iter()
        .map(|row| Ok(ProtocolBoardWrapper::try_from(row)?.0))
        .collect()
}

#[instrument(err, skip(hasura_transaction, board), fields(board = %board.name))]
pub async fn insert_protocol_board(
    hasura_transaction: &Transaction<'_>,
    board: &NewProtocolBoard,
) -> Result<()> {
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.protocol_board
                (id, tenant_id, election_event_id, parent_id, keys_ceremony_id, tally_session_id, batch, name, manager_message)
                VALUES(COALESCE($1, gen_random_uuid()), $2, $3, $4, $5, $6, $7, $8, $9);
            "#,
        )
        .await?;
    let batch = board
        .batch
        .map(i32::try_from)
        .transpose()
        .with_context(|| format!("board {} has a batch number out of range", board.name))?;
    hasura_transaction
        .execute(
            &statement,
            &[
                &board.id.as_deref().map(parse_uuid_v4).transpose()?,
                &parse_uuid_v4(&board.tenant_id)?,
                &parse_uuid_v4(&board.election_event_id)?,
                &board.parent_id.as_deref().map(parse_uuid_v4).transpose()?,
                &parse_uuid_v4(&board.keys_ceremony_id)?,
                &board
                    .tally_session_id
                    .as_deref()
                    .map(parse_uuid_v4)
                    .transpose()?,
                &batch,
                &board.name,
                &board.manager_message,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting protocol board: {err}"))?;
    Ok(())
}

/// A tally board to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTallyBoard {
    /// The id its `Ballots` message was signed with.
    pub id: Uuid,
    pub batch: i64,
    pub name: BoardName,
    /// The signed `Ballots` message.
    // TODO(tally follow-up): the stored Ballots grow with the electorate and
    // likely should be nulled once the board serves the message.
    pub manager_message: Vec<u8>,
}

/// The most boards one statement inserts.
const MAX_INSERTED_BOARDS: usize = 500;
/// The most bytes of `Ballots` messages one statement inserts, except for a
/// board that has more on its own.
const MAX_INSERTED_BYTES: usize = 8 * 1024 * 1024;

/// `boards` in consecutive groups that one statement each can insert.
fn insertable_groups(boards: &[NewTallyBoard]) -> Vec<&[NewTallyBoard]> {
    let mut groups = Vec::new();
    let mut rest = boards;
    while !rest.is_empty() {
        let mut bytes = 0;
        let fitting = rest
            .iter()
            .take(MAX_INSERTED_BOARDS)
            .take_while(|board| {
                bytes += board.manager_message.len();
                bytes <= MAX_INSERTED_BYTES
            })
            .count();
        let (group, others) = rest.split_at(fitting.max(1));
        groups.push(group);
        rest = others;
    }
    groups
}

/// Records the tally boards of `tally_session_id`, children of `parent`, the
/// DKG board of the session's keys ceremony.
///
/// The caller should commit `hasura_transaction` before the boards are
/// published: what is published is what the rows store.
#[instrument(skip_all, fields(%tally_session_id, boards = boards.len()), err)]
pub async fn insert_tally_boards(
    hasura_transaction: &Transaction<'_>,
    parent: &ProtocolBoard,
    tally_session_id: &str,
    boards: &[NewTallyBoard],
) -> Result<()> {
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.protocol_board
                (id, tenant_id, election_event_id, parent_id, keys_ceremony_id, tally_session_id, batch, name, manager_message)
                SELECT
                    board.id, $1, $2, $3, $4, $5, board.batch, board.name, board.manager_message
                FROM
                    unnest($6::uuid[], $7::int[], $8::text[], $9::bytea[])
                    AS board (id, batch, name, manager_message);
            "#,
        )
        .await?;
    let tenant_id = parse_uuid_v4(&parent.tenant_id)?;
    let election_event_id = parse_uuid_v4(&parent.election_event_id)?;
    let parent_id = parse_uuid_v4(&parent.id)?;
    let keys_ceremony_id = parse_uuid_v4(&parent.keys_ceremony_id)?;
    let tally_session_id = parse_uuid_v4(tally_session_id)?;
    for group in insertable_groups(boards) {
        let ids: Vec<Uuid> = group.iter().map(|board| board.id).collect();
        let batches: Vec<i32> = group
            .iter()
            .map(|board| {
                i32::try_from(board.batch).with_context(|| {
                    format!("board {} has a batch number out of range", board.name)
                })
            })
            .collect::<Result<_>>()?;
        let names: Vec<&str> = group.iter().map(|board| board.name.as_str()).collect();
        let messages: Vec<&[u8]> = group
            .iter()
            .map(|board| board.manager_message.as_slice())
            .collect();
        hasura_transaction
            .execute(
                &statement,
                &[
                    &tenant_id,
                    &election_event_id,
                    &parent_id,
                    &keys_ceremony_id,
                    &tally_session_id,
                    &ids,
                    &batches,
                    &names,
                    &messages,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "couldn't record {} tally boards, the first of them {}",
                    names.len(),
                    names[0]
                )
            })?;
    }
    Ok(())
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_dkg_board_by_keys_ceremony(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    keys_ceremony_id: &str,
) -> Result<Option<ProtocolBoard>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.protocol_board
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    parent_id IS NULL AND
                    keys_ceremony_id = $3;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(keys_ceremony_id)?,
            ],
        )
        .await?;

    rows.into_iter()
        .next()
        .map(|row| row.try_into().map(|res: ProtocolBoardWrapper| res.0))
        .transpose()
}

/// The tally boards of tally session `tally_session_id`, by batch.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_tally_boards_by_session(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<ProtocolBoard>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.protocol_board
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    tally_session_id = $3
                ORDER BY
                    batch;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
            ],
        )
        .await
        .map_err(|err| {
            anyhow!("Error listing the boards of tally session {tally_session_id}: {err}")
        })?;

    rows.into_iter()
        .map(|row| row.try_into().map(|res: ProtocolBoardWrapper| res.0))
        .collect()
}

/// The event's tally sessions that have recorded their boards, oldest first,
/// without `tally_session_id`.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_other_sessions_with_tally_boards(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<String>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    tally_session.id
                FROM
                    sequent_backend.tally_session AS tally_session
                WHERE
                    tally_session.tenant_id = $1 AND
                    tally_session.election_event_id = $2 AND
                    tally_session.id <> $3 AND
                    EXISTS (
                        SELECT
                            1
                        FROM
                            sequent_backend.protocol_board AS board
                        WHERE
                            board.tally_session_id = tally_session.id
                    )
                ORDER BY
                    tally_session.created_at,
                    tally_session.id;
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
            ],
        )
        .await
        .with_context(|| {
            format!("Error listing the tally sessions with boards besides {tally_session_id}")
        })?;

    rows.iter()
        .map(|row| Ok(row.try_get::<_, Uuid>(0)?.to_string()))
        .collect()
}

/// The tally boards of tally session `tally_session_id` whose batch is one of
/// `batches`, by batch.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_tally_boards_by_batches(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    batches: &[i64],
) -> Result<Vec<ProtocolBoard>> {
    let batches: Vec<i32> = batches
        .iter()
        .map(|batch| {
            i32::try_from(*batch).with_context(|| {
                format!("batch {batch} of tally session {tally_session_id} is out of range")
            })
        })
        .collect::<Result<_>>()?;
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.protocol_board
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    tally_session_id = $3 AND
                    batch = ANY($4)
                ORDER BY
                    batch;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
                &batches,
            ],
        )
        .await
        .with_context(|| {
            format!("Error reading boards {batches:?} of tally session {tally_session_id}")
        })?;

    rows.into_iter()
        .map(|row| row.try_into().map(|res: ProtocolBoardWrapper| res.0))
        .collect()
}

/// A tally board of a tally session with its DKG board, the manager messages
/// a public verifier derives its trust anchors from, and the names of the
/// contest area that owns the batch: its election's and contest's
/// `presentation`, which hold their names, and its area's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TallyBoardWithDkg {
    /// The tally board row, whose id its `Ballots` message declares.
    pub tally_board_id: Uuid,
    pub dkg_board: String,
    pub tally_board: String,
    pub batch: i32,
    pub election_presentation: Option<Value>,
    pub contest_presentation: Option<Value>,
    pub area_name: Option<String>,
    /// The DKG board's `Configuration` message.
    pub configuration_message: Vec<u8>,
    /// The tally board's `Ballots` message.
    pub ballots_message: Vec<u8>,
}

/// The tally boards of tally session `tally_session_id`, by batch, each with
/// its DKG board and the contest area that owns the batch: a contest area
/// owns the `VOTE_WEIGHT_BATCHES` batches that start at its `session_id`.
pub async fn get_tally_boards_with_dkg(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<TallyBoardWithDkg>> {
    let rows = hasura_transaction
        .query(
            r#"
                SELECT
                    tally.id AS tally_board_id,
                    dkg.name AS dkg_board,
                    tally.name AS tally_board,
                    tally.batch,
                    election.presentation AS election_presentation,
                    contest.presentation AS contest_presentation,
                    area.name AS area_name,
                    dkg.manager_message AS configuration_message,
                    tally.manager_message AS ballots_message
                FROM
                    sequent_backend.protocol_board AS tally
                JOIN sequent_backend.protocol_board AS dkg ON
                    dkg.id = tally.parent_id AND
                    dkg.tenant_id = tally.tenant_id
                LEFT JOIN LATERAL (
                    SELECT
                        tsc.election_id,
                        tsc.contest_id,
                        tsc.area_id
                    FROM
                        sequent_backend.tally_session_contest AS tsc
                    WHERE
                        tsc.tenant_id = tally.tenant_id AND
                        tsc.election_event_id = tally.election_event_id AND
                        tsc.tally_session_id = tally.tally_session_id AND
                        tsc.session_id <= tally.batch AND
                        tally.batch < tsc.session_id + $4::bigint
                    ORDER BY
                        tsc.session_id DESC
                    LIMIT 1
                ) AS tsc ON TRUE
                LEFT JOIN sequent_backend.election AS election ON
                    election.id = tsc.election_id AND
                    election.tenant_id = tally.tenant_id
                LEFT JOIN sequent_backend.contest AS contest ON
                    contest.id = tsc.contest_id AND
                    contest.tenant_id = tally.tenant_id
                LEFT JOIN sequent_backend.area AS area ON
                    area.id = tsc.area_id AND
                    area.tenant_id = tally.tenant_id
                WHERE
                    tally.tenant_id = $1 AND
                    tally.election_event_id = $2 AND
                    tally.tally_session_id = $3
                ORDER BY
                    tally.batch;
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
                &i64::from(VOTE_WEIGHT_BATCHES),
            ],
        )
        .await?;
    // The query names and types every column.
    Ok(rows
        .iter()
        .map(|row| TallyBoardWithDkg {
            tally_board_id: row.get("tally_board_id"),
            dkg_board: row.get("dkg_board"),
            tally_board: row.get("tally_board"),
            batch: row.get("batch"),
            election_presentation: row.get("election_presentation"),
            contest_presentation: row.get("contest_presentation"),
            area_name: row.get("area_name"),
            configuration_message: row.get("configuration_message"),
            ballots_message: row.get("ballots_message"),
        })
        .collect())
}

/// The boards trustee `trustee_id` has work on, oldest first: the DKG boards
/// of the keys ceremonies it is part of that are in progress, and the tally
/// boards of those ceremonies' tally sessions that are in progress.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_trustee_boards(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    trustee_id: &str,
) -> Result<Vec<TrusteeBoard>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    board.name,
                    board.created_at,
                    NULL::text AS parent_name
                FROM
                    sequent_backend.protocol_board AS board
                JOIN
                    sequent_backend.keys_ceremony AS keys_ceremony
                ON
                    keys_ceremony.id = board.keys_ceremony_id AND
                    keys_ceremony.tenant_id = board.tenant_id AND
                    keys_ceremony.election_event_id = board.election_event_id
                WHERE
                    board.tenant_id = $1 AND
                    board.parent_id IS NULL AND
                    keys_ceremony.execution_status = $2 AND
                    $3 = ANY(keys_ceremony.trustee_ids)
                UNION ALL
                SELECT
                    board.name,
                    board.created_at,
                    parent.name AS parent_name
                FROM
                    sequent_backend.protocol_board AS board
                JOIN
                    sequent_backend.keys_ceremony AS keys_ceremony
                ON
                    keys_ceremony.id = board.keys_ceremony_id AND
                    keys_ceremony.tenant_id = board.tenant_id AND
                    keys_ceremony.election_event_id = board.election_event_id
                JOIN
                    sequent_backend.tally_session AS tally_session
                ON
                    tally_session.id = board.tally_session_id AND
                    tally_session.tenant_id = board.tenant_id AND
                    tally_session.election_event_id = board.election_event_id
                JOIN
                    sequent_backend.protocol_board AS parent
                ON
                    parent.id = board.parent_id
                WHERE
                    board.tenant_id = $1 AND
                    board.parent_id IS NOT NULL AND
                    tally_session.execution_status = $4 AND
                    $3 = ANY(keys_ceremony.trustee_ids)
                ORDER BY
                    created_at,
                    name;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &KeysCeremonyExecutionStatus::IN_PROGRESS.to_string(),
                &parse_uuid_v4(trustee_id)?,
                &TallyExecutionStatus::IN_PROGRESS.to_string(),
            ],
        )
        .await
        .map_err(|err| anyhow!("Error listing the boards of trustee {trustee_id}: {err}"))?;

    rows.into_iter()
        .map(|row| -> Result<TrusteeBoard> {
            let name: String = row.try_get("name")?;
            let parent_name: Option<String> = row.try_get("parent_name")?;
            TrusteeBoard::of(&name, parent_name.as_deref())
        })
        .collect()
}

/// Board `board`, if it belongs to a keys ceremony trustee `trustee_id` is
/// part of, whatever the ceremony's state.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_trustee_board(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    trustee_id: &str,
    board: &BoardName,
) -> Result<Option<ProtocolBoard>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    board.*
                FROM
                    sequent_backend.protocol_board AS board
                JOIN
                    sequent_backend.keys_ceremony AS keys_ceremony
                ON
                    keys_ceremony.id = board.keys_ceremony_id AND
                    keys_ceremony.tenant_id = board.tenant_id AND
                    keys_ceremony.election_event_id = board.election_event_id
                WHERE
                    board.tenant_id = $1 AND
                    board.name = $2 AND
                    $3 = ANY(keys_ceremony.trustee_ids);
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &board.as_str(),
                &parse_uuid_v4(trustee_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error finding board {board} of trustee {trustee_id}: {err}"))?;

    rows.into_iter()
        .next()
        .map(|row| row.try_into().map(|res: ProtocolBoardWrapper| res.0))
        .transpose()
}

/// Explicitly remove scoped metadata children before their DKG parent rows.
/// The separate native boards have already been archived; signed blobs remain.
pub async fn delete_event_protocol_metadata(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    event_id: &str,
) -> Result<()> {
    for child in [true, false] {
        transaction.execute("DELETE FROM sequent_backend.protocol_board WHERE tenant_id=$1::text::uuid AND election_event_id=$2::text::uuid AND (parent_id IS NOT NULL)=$3", &[&tenant_id, &event_id, &child]).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(batch: i64, bytes: usize) -> NewTallyBoard {
        NewTallyBoard {
            id: Uuid::from_u128(batch as u128),
            batch,
            name: BoardName::for_tally(&Uuid::nil(), batch),
            manager_message: vec![0; bytes],
        }
    }

    fn batches(groups: &[&[NewTallyBoard]]) -> Vec<Vec<i64>> {
        groups
            .iter()
            .map(|group| group.iter().map(|board| board.batch).collect())
            .collect()
    }

    #[test]
    fn boards_are_inserted_a_limited_number_at_a_time() {
        let boards: Vec<NewTallyBoard> = (0..1_001).map(|batch| board(batch, 1)).collect();
        assert_eq!(
            batches(&insertable_groups(&boards)),
            [
                (0..500).collect::<Vec<i64>>(),
                (500..1_000).collect(),
                vec![1_000]
            ]
        );
        assert!(insertable_groups(&[]).is_empty());
    }

    #[test]
    fn a_group_stops_before_its_messages_exceed_the_limit() {
        const HALF: usize = MAX_INSERTED_BYTES / 2;
        let boards = [
            board(0, HALF),
            board(1, HALF),
            board(2, 1),
            board(3, HALF),
            board(4, HALF),
        ];
        assert_eq!(
            batches(&insertable_groups(&boards)),
            [vec![0, 1], vec![2, 3], vec![4]]
        );
    }

    #[test]
    fn a_board_above_the_limit_is_inserted_on_its_own() {
        let boards = [
            board(0, MAX_INSERTED_BYTES + 1),
            board(1, MAX_INSERTED_BYTES + 1),
            board(2, 1),
        ];
        assert_eq!(
            batches(&insertable_groups(&boards)),
            [vec![0], vec![1], vec![2]]
        );
    }
}
