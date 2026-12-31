// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The crypto core's boards, as windmill handles it: loading the messages
//! their rows store, and writing back what the `protocol_board` crate has
//! decided.

use anyhow::{anyhow, Context as _, Result};
use deadpool_postgres::Transaction;
use protocol_board::{
    encode_manager_key, parse_manager_key, tally_transition, transition, BoardHandle, BoardManager,
    BoardName, BoardService, CeremonyState, DkgBoard, PlatformEvent, SignedBallots,
    SignedConfiguration, TallyEvent, TallySessionState, TallyView, Timestamps,
};
use rayon::prelude::*;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::date::{get_now_utc_unix_ms, ISO8601};
use sequent_core::types::ceremonies::{TallyExecutionStatus, TallySessionDocuments};
use sequent_core::types::hasura::core::ProtocolBoard;
use tracing::{info, instrument, warn};
use uuid::Uuid;

use crate::postgres::keys_ceremony::{
    get_keys_ceremony_by_id_for_update, update_keys_ceremony_status,
};
use crate::postgres::protocol_board::{
    get_dkg_board_by_keys_ceremony, get_tally_boards_by_session,
};
use crate::postgres::tally_session::{
    get_tally_session_by_id_for_update, update_tally_session_status,
};
use crate::postgres::tally_session_execution::{
    get_last_tally_session_execution, insert_tally_session_execution,
};
use crate::services::bounded_tasks::run_in_order_bounded;
use crate::services::celery_app::get_worker_threads;
use crate::services::ceremonies::tally_ceremony::get_tally_ceremony_status;
use crate::services::cpu_bound::{run_in_place_cpu_bound, spawn_cpu_bound};
use crate::services::vault;

/// How many tally boards are read at once for each worker thread. Reading a
/// board is mostly waiting for the board service, which serves its messages
/// one by one.
const BOARD_READS_PER_THREAD: usize = 4;

/// The board service, for the boards of one run of a task to share its
/// connections.
pub fn board_service() -> Result<BoardService> {
    let base_url = std::env::var("WBRAID_B4_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
        // An unset address would otherwise look like an outage.
        .ok_or_else(|| anyhow!("WBRAID_B4_URL must be set to the board service URL"))?;
    Ok(BoardService::new(base_url.trim()))
}

pub fn board_handle(board: &BoardName) -> Result<BoardHandle> {
    Ok(board_service()?.board(board.clone()))
}

/// The current time, in the two forms a ceremony records it.
pub fn ceremony_now() -> Timestamps {
    Timestamps {
        iso8601: ISO8601::to_string(&ISO8601::now()),
        unix_ms: get_now_utc_unix_ms().to_string(),
    }
}

#[instrument(err, skip(hasura_transaction))]
pub async fn load_dkg_board(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    keys_ceremony_id: &str,
) -> Result<DkgBoard> {
    let (_, dkg) = load_dkg_board_row(
        hasura_transaction,
        tenant_id,
        election_event_id,
        keys_ceremony_id,
    )
    .await?;
    Ok(dkg)
}

/// The keys ceremony's DKG board together with the row that records it, which
/// the ceremony's tally boards name as their parent.
#[instrument(err, skip(hasura_transaction))]
pub async fn load_dkg_board_row(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    keys_ceremony_id: &str,
) -> Result<(ProtocolBoard, DkgBoard)> {
    let row = get_dkg_board_by_keys_ceremony(
        hasura_transaction,
        tenant_id,
        election_event_id,
        keys_ceremony_id,
    )
    .await?
    .ok_or_else(|| anyhow!("keys ceremony {keys_ceremony_id} has no DKG board recorded"))?;

    let keys_ceremony_id = Uuid::parse_str(&row.keys_ceremony_id)
        .with_context(|| format!("board {} names an unreadable ceremony id", row.name))?;
    let configuration = SignedConfiguration::parse(&row.manager_message)
        .with_context(|| format!("board {} stores an unreadable configuration", row.name))?;

    let dkg = DkgBoard::from_signed_configuration(&keys_ceremony_id, configuration);
    Ok((row, dkg))
}

/// Apply one event to a ceremony and commit what it decided.
///
/// The ceremony is loaded again under a row lock: windmill's beat and a
/// trustee's report both write it, and which event prevails is a rule of the
/// transition, not of write order, so every transition must run on the latest
/// committed state.
///
/// A no-op transition commits nothing, this lets a task run on every
/// beat without touching the database when the board has not
/// moved.
#[instrument(err, skip(hasura_transaction, event))]
pub async fn apply_event(
    hasura_transaction: Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    keys_ceremony_id: &str,
    event: PlatformEvent,
) -> Result<()> {
    let keys_ceremony = get_keys_ceremony_by_id_for_update(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        keys_ceremony_id,
    )
    .await?;
    let unreadable = || format!("keys ceremony {keys_ceremony_id} has an unreadable status");
    let state = CeremonyState::new(
        keys_ceremony.execution_status().with_context(unreadable)?,
        keys_ceremony.status().with_context(unreadable)?,
    );

    let next = transition(&state, keys_ceremony.policy(), event, &ceremony_now());
    if next == state {
        return Ok(());
    }

    update_keys_ceremony_status(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        keys_ceremony_id,
        &serde_json::to_value(&next.status)?,
        &next.execution.to_string(),
    )
    .await?;

    hasura_transaction
        .commit()
        .await
        .with_context(|| "error committing transaction")?;
    Ok(())
}

pub fn manager_key_vault_path(board: &BoardName) -> String {
    format!("protocol-boards/{board}/manager")
}

/// Keep the board's protocol manager key in the vault.
///
/// The caller should commit `hasura_transaction` together with the board row
/// that stores the Configuration this key signed.
#[instrument(err, skip(hasura_transaction, manager))]
pub async fn save_manager_key(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board: &BoardName,
    manager: &BoardManager,
) -> Result<()> {
    tracing::info!("storing the protocol manager key of board {board}");
    vault::save_secret(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &manager_key_vault_path(board),
        &encode_manager_key(manager)?,
    )
    .await
}

/// The protocol manager key of `board`, which signs every message the
/// platform posts on the board and on its tally boards.
#[instrument(err, skip(hasura_transaction))]
pub async fn load_manager(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board: &BoardName,
) -> Result<BoardManager> {
    let encoded = vault::read_secret(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &manager_key_vault_path(board),
    )
    .await?
    .ok_or_else(|| anyhow!("the vault holds no protocol manager key for board {board}"))?;
    parse_manager_key(&encoded)
        .with_context(|| format!("the protocol manager key of board {board}"))
}

/// A tally board as its row records it.
#[derive(Debug, Clone)]
pub struct RecordedTallyBoard {
    pub batch: i64,
    pub name: BoardName,
    /// The `Ballots` message the board has to carry.
    pub ballots: SignedBallots,
}

impl RecordedTallyBoard {
    fn parse(row: &ProtocolBoard, configuration: &SignedConfiguration) -> Result<Self> {
        let ballots = SignedBallots::parse(&row.manager_message, configuration)
            .with_context(|| format!("board {} stores an unreadable Ballots message", row.name))?;
        let tally = row
            .as_tally()?
            .ok_or_else(|| anyhow!("board {} is not a tally board", row.name))?;
        Ok(Self {
            batch: tally.batch,
            name: BoardName::parse(&row.name)?,
            ballots,
        })
    }
}

/// The tally boards of a session, by batch, each with the `Ballots` message
/// its row stores.
#[instrument(err, skip(hasura_transaction, configuration))]
pub async fn load_tally_boards(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    configuration: &SignedConfiguration,
) -> Result<Vec<RecordedTallyBoard>> {
    let rows = get_tally_boards_by_session(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let configuration = configuration.clone();
    let boards: Vec<Result<RecordedTallyBoard>> = spawn_cpu_bound(move || {
        rows.into_par_iter()
            .map(|row| RecordedTallyBoard::parse(&row, &configuration))
            .collect()
    })
    .await?;
    // The first error by batch, however many rows were being read.
    boards.into_iter().collect()
}

/// The reading of every one of `boards`, tally boards of `parent`, in their
/// order. The recorded `Ballots` message of each board that doesn't carry it
/// is posted.
///
/// `None` on an outage. Some boards may have got their message by then; the
/// next reading finds it there.
#[instrument(skip_all, fields(parent = %parent.name, boards = boards.len()), err)]
pub async fn read_and_publish_tally_boards(
    parent: &DkgBoard,
    boards: &[RecordedTallyBoard],
) -> Result<Option<Vec<TallyView>>> {
    let service = board_service()?;
    let parent_handle = service.board(parent.name.clone());
    // By position, because the compiler can't tell that an iterator over
    // references is `Send`, as the tally task has to be.
    let readings = (0..boards.len()).map(|index| {
        let board = &boards[index];
        let handle = service.board(board.name.clone());
        let parent_handle = &parent_handle;
        async move {
            read_and_publish_tally_board(parent, parent_handle, board, &handle)
                .await
                .map_err(|error| (&board.name, error))
        }
    });
    let limit = BOARD_READS_PER_THREAD * get_worker_threads();
    match run_in_order_bounded(readings, limit).await {
        Ok(views) => Ok(Some(views)),
        Err((name, error)) => {
            warn!("board {name} is not reachable: {error:#}");
            Ok(None)
        }
    }
}

async fn read_and_publish_tally_board(
    parent: &DkgBoard,
    parent_handle: &BoardHandle,
    board: &RecordedTallyBoard,
    handle: &BoardHandle,
) -> Result<TallyView> {
    let view = handle
        .fetch_tally_status(parent_handle, &parent.configuration, &board.ballots)
        .await?;
    match &view {
        TallyView::BallotsPending => {
            handle.publish_ballots(&board.ballots).await?;
            info!("posted the Ballots message of board {}", board.name);
        }
        TallyView::BallotsPosted
        | TallyView::Mixing
        | TallyView::Decrypting
        | TallyView::Decrypted { .. }
        | TallyView::Unusable { .. } => {}
    }
    Ok(view)
}

/// Apply one event to a tally session, inside `hasura_transaction`.
///
/// The session is loaded again under a row lock, and its status from the
/// newest execution row read after it: windmill's task and a trustee's report
/// both write the session, and which event prevails is a rule of the
/// transition, not of write order. The lock is held until the caller commits,
/// and the caller acts on the state returned, never on one it loaded before.
///
/// A change is recorded as a new execution row that carries every other column
/// of the newest one forward; a no-op transition writes nothing.
#[instrument(err, skip(hasura_transaction, event))]
pub async fn apply_tally_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    event: TallyEvent,
) -> Result<TallySessionState> {
    let tally_session = get_tally_session_by_id_for_update(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let mut head = get_last_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    .ok_or_else(|| anyhow!("tally session {tally_session_id} has no execution"))?;
    let unreadable = || format!("tally session {tally_session_id} has an unreadable status");
    let execution = tally_session
        .execution_status
        .as_deref()
        .ok_or_else(|| anyhow!("tally session {tally_session_id} has no execution status"))?
        .parse::<TallyExecutionStatus>()
        .with_context(unreadable)?;
    // The status names every board of the session.
    let (state, next) = run_in_place_cpu_bound(|| {
        let status = get_tally_ceremony_status(head.status.take()).with_context(unreadable)?;
        let state = TallySessionState::new(execution, status);
        let next = tally_transition(&state, event, &ceremony_now());
        anyhow::Ok((state, next))
    })?;
    if next == state {
        return Ok(state);
    }

    let documents = head
        .documents
        .clone()
        .map(deserialize_value::<TallySessionDocuments>)
        .transpose()
        .with_context(|| format!("tally session {tally_session_id} has unreadable documents"))?;
    insert_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        head.current_message_id,
        tally_session_id,
        Some(next.status.clone()),
        head.results_event_id.clone(),
        head.session_ids.clone(),
        documents,
        head.run_reason(),
    )
    .await?;

    if next.execution != state.execution {
        let is_execution_completed = match next.execution {
            TallyExecutionStatus::SUCCESS | TallyExecutionStatus::FAILED => true,
            TallyExecutionStatus::STARTED
            | TallyExecutionStatus::CONNECTED
            | TallyExecutionStatus::IN_PROGRESS
            | TallyExecutionStatus::AWAITING_INPUT
            | TallyExecutionStatus::CANCELLED => false,
        };
        update_tally_session_status(
            hasura_transaction,
            tenant_id,
            election_event_id,
            tally_session_id,
            next.execution.clone(),
            is_execution_completed,
        )
        .await?;
    }

    Ok(next)
}
