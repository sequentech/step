// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Communication with the board service.
//!
//! The board service is untrusted: it stores bytes and hands them back, and
//! nothing it says is believed until braid has verified it against the
//! `Configuration` the platform posted. This module is where that boundary is
//! drawn, and it is the only part of this crate that does any I/O.
//!
//! # Outage or verdict
//!
//! Reading a board is done in two steps:
//!
//! First, the messages are fetched over HTTP; anything that goes wrong
//! there is an outage, returned as an error, and the ceremony simply tries
//! again on the next beat.
//!
//! Then, those same messages are handed to braid's own board client over an
//! in-memory board, where no network exists, so anything that goes wrong
//! *there* is about the content and final, and comes back as an unusable
//! reading ([`DkgStatus::Unusable`](crate::view::DkgStatus::Unusable),
//! [`TallyView::Unusable`]).
//!
//! A tally board is read the same way, together with its parent DKG board,
//! through braid's union client: the parent gives the Configuration and the
//! key generation the tally builds on.

use std::future::Future;
use std::sync::{Arc, OnceLock};

use anyhow::{anyhow, ensure, Result};
use cryptography::utils::serialization::Deserializable;
use sequent_core::types::ceremonies::{
    KeysCeremonyFailureReason, TallyFailureReason,
};
use tokio::runtime::Handle;
use tokio::task::spawn_blocking;
use tracing::{instrument, warn};
use wbraid::board::persistence::NoOpPersistence;
use wbraid::board::transport::{MemoryBoard, MemoryTransport, Transport};
use wbraid::board::BoardClient;
use wbraid::messages::newtypes::ConfigurationHash;
use wbraid::messages::wire::{MessageType, ProtocolMessage};
use wbraid::native::http_transport::{HttpClient, HttpTransport};

use crate::configuration::SignedConfiguration;
use crate::encoding::HashHex;
use crate::ids::BoardName;
use crate::tally_board::SignedBallots;
use crate::tally_view::{derive, TallyView};
use crate::view::DkgView;
use crate::Ctx;

/// The board service. Its boards are reached through one HTTP client, so
/// reading many of them loads the trusted certificates once and reuses
/// connections. A connection belongs to the runtime that opened it: make a
/// service for the run of a task, not for the life of the process.
#[derive(Debug, Clone)]
pub struct BoardService {
    base_url: String,
    /// Built by the first request, in the worker that request runs in.
    client: Arc<OnceLock<HttpClient>>,
}

impl BoardService {
    pub fn new(base_url: &str) -> BoardService {
        BoardService {
            base_url: base_url.to_string(),
            client: Arc::default(),
        }
    }

    pub fn board(&self, board: BoardName) -> BoardHandle {
        BoardHandle {
            service: self.clone(),
            board,
        }
    }

    fn client(&self) -> &HttpClient {
        self.client.get_or_init(HttpClient::new)
    }
}

/// One board on the board service.
#[derive(Debug, Clone)]
pub struct BoardHandle {
    service: BoardService,
    board: BoardName,
}

impl BoardHandle {
    /// A board that shares no connections with others: for several boards,
    /// open them all from one [`BoardService`].
    pub fn new(base_url: &str, board: BoardName) -> BoardHandle {
        BoardService::new(base_url).board(board)
    }

    /// Create the board and post the ceremony's stored `Configuration` message.
    ///
    /// Safe to repeat: creating a board twice harms nothing, and posting the
    /// same bytes again leaves the board serving what it served. Whether the
    /// board serves this ceremony's `Configuration` is checked by every reading,
    /// not here.
    /// An error means an outage.
    #[instrument(skip(self, configuration), fields(board = %self.board), err)]
    pub async fn publish_configuration(
        &self,
        configuration: &SignedConfiguration,
    ) -> Result<()> {
        self.publish(configuration.message().clone()).await
    }

    /// Create the tally board and post its stored `Ballots` message.
    ///
    /// Safe to repeat, as for the Configuration: the same bytes again leave
    /// the board serving what it served. Whether the board serves this
    /// message and no other is checked by every reading, not here.
    /// An error means an outage.
    #[instrument(skip(self, ballots), fields(board = %self.board), err)]
    pub async fn publish_ballots(&self, ballots: &SignedBallots) -> Result<()> {
        self.publish(ballots.message().clone()).await
    }

    async fn publish(&self, message: ProtocolMessage<Ctx>) -> Result<()> {
        let handle = self.clone();

        run_board_io(move || async move {
            // Board creation is untrusted namespacing: the board service
            // refuses a board that already exists, which could happen with a retry.
            if let Err(err) = HttpTransport::create_board_with_client(
                handle.service.client(),
                &handle.service.base_url,
                handle.board.as_str(),
            )
            .await
            {
                warn!("could not create board {}: {err:#}", handle.board);
            }
            Transport::<Ctx>::publish(&handle.transport(), &message).await
        })
        .await
    }

    fn transport(&self) -> HttpTransport {
        HttpTransport::with_client(
            self.service.client().clone(),
            &self.service.base_url,
            self.board.as_str(),
        )
    }

    /// Lossless canonical bytes for an election archive, using the supplied
    /// transport's staged-blob downloads and version enforcement.
    pub async fn export_messages(&self) -> Result<Vec<Vec<u8>>> {
        let handle = self.clone();
        run_board_io(
            move || async move { handle.transport().fetch_raw().await },
        )
        .await
    }

    /// Restore canonical protocol bytes through wbraid's publication tooling.
    pub async fn import_message(&self, bytes: &[u8]) -> Result<()> {
        self.publish(ProtocolMessage::<Ctx>::deser(bytes)?).await
    }

    /// Read the board and say where the key generation stands. An error is an
    /// outage: nothing is concluded from it.
    #[instrument(skip(self, expected_cfg), fields(board = %self.board), err)]
    pub async fn fetch_dkg_status(
        &self,
        expected_cfg: &HashHex,
    ) -> Result<DkgView> {
        let handle = self.clone();
        let expected_cfg = expected_cfg.clone();

        run_board_io(move || async move {
            let fetched = handle.fetch_dkg_board().await?;
            Ok(read_dkg(fetched, &expected_cfg).await)
        })
        .await
    }

    /// Read the tally board together with its parent DKG board and say where
    /// the tally stands. An error is an outage: nothing is concluded from it.
    #[instrument(
        skip(self, parent, configuration, expected),
        fields(board = %self.board, parent = %parent.board),
        err
    )]
    pub async fn fetch_tally_status(
        &self,
        parent: &BoardHandle,
        configuration: &SignedConfiguration,
        expected: &SignedBallots,
    ) -> Result<TallyView> {
        let child = self.clone();
        let parent = parent.clone();
        let configuration = configuration.clone();
        let expected = expected.clone();

        run_board_io(move || async move {
            let fetched_parent = parent.fetch_dkg_board().await?;
            let child_messages =
                Transport::<Ctx>::fetch(&child.transport()).await?;

            let fetched_child = MemoryBoard::<Ctx>::new();
            for message in child_messages {
                fetched_child.push(message);
            }
            Ok(read_tally(
                fetched_parent,
                fetched_child,
                &configuration,
                &expected,
            )
            .await)
        })
        .await
    }

    /// The messages of a DKG board, each downloaded once. A board without a
    /// `Configuration` has not been published yet, which is an outage: braid's
    /// client over the messages in memory would make it a verdict.
    async fn fetch_dkg_board(&self) -> Result<Arc<MemoryBoard<Ctx>>> {
        let fetched = MemoryBoard::<Ctx>::new();
        let mut has_configuration = false;
        for bytes in self.transport().fetch_raw().await? {
            let message =
                ProtocolMessage::<Ctx>::deser(&bytes).map_err(|err| {
                    anyhow!("failed to deserialize wire message: {err:?}")
                })?;
            has_configuration |=
                message.message_type == MessageType::Configuration;
            fetched.push(message);
        }
        ensure!(
            has_configuration,
            "board {} has no Configuration message",
            self.board
        );
        Ok(fetched)
    }
}

/// Read a board that has already been fetched. Nothing here touches the
/// network, so every failure is about what the board carries.
pub(crate) async fn read_dkg(
    board: Arc<MemoryBoard<Ctx>>,
    expected_cfg: &HashHex,
) -> DkgView {
    async move {
        let mut client =
            BoardClient::connect(MemoryTransport::new(board), NoOpPersistence)
                .await?;
        let served =
            ConfigurationHash::from_configuration(client.configuration())?;
        let served_hex = HashHex::of(&served.0);
        if served_hex != *expected_cfg {
            return Ok(DkgView::unusable(
                KeysCeremonyFailureReason::BOARD_CONFIGURATION_MISMATCH,
                format!(
                    "the board serves configuration {}, not this ceremony's {}",
                    served_hex.short(),
                    expected_cfg.short()
                ),
            ));
        }
        client.update().await?;
        Ok(DkgView::from_verified(&served, client.view()))
    }
    .await
    .unwrap_or_else(|err: anyhow::Error| {
        DkgView::unusable(
            KeysCeremonyFailureReason::INVALID_BOARD_CONTENT,
            format!("{err:#}"),
        )
    })
}

/// Read a tally board and its parent that have already been fetched, the way
/// a trustee's union session reads them but with an empty anti-rewrite seed:
/// the platform ran no key generation of its own to remember. Nothing here
/// touches the network, so every failure is about what the boards carry.
pub(crate) async fn read_tally(
    parent: Arc<MemoryBoard<Ctx>>,
    child: Arc<MemoryBoard<Ctx>>,
    configuration: &SignedConfiguration,
    expected: &SignedBallots,
) -> TallyView {
    let child_messages = child.snapshot();
    async move {
        let mut client = BoardClient::connect_union(
            MemoryTransport::new(child),
            MemoryTransport::new(parent),
            NoOpPersistence,
            Vec::new(),
        )
        .await?;
        let served =
            ConfigurationHash::from_configuration(client.configuration())?;
        let served_hex = HashHex::of(&served.0);
        if served_hex != *configuration.hash() {
            return Ok(TallyView::unusable(
                TallyFailureReason::BOARD_CONFIGURATION_MISMATCH,
                format!(
                    "the parent board serves configuration {}, not the keys \
                     ceremony's {}",
                    served_hex.short(),
                    configuration.hash().short()
                ),
            ));
        }
        client.update().await?;
        Ok(derive(&served, expected, client.view(), &child_messages))
    }
    .await
    .unwrap_or_else(|err: anyhow::Error| {
        TallyView::unusable(
            TallyFailureReason::INVALID_BOARD_CONTENT,
            format!("{err:#}"),
        )
    })
}

/// Drive a braid board call to completion from an async task.
///
/// A worker that panics comes back as an outage, so a bug there stops
/// the ceremony from advancing.
///
/// The supplied transport future is not Send, so it is created and polled
/// inside the blocking worker rather than crossing task boundaries.
async fn run_board_io<T, F, Fut>(call: F) -> Result<T>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>>,
    T: Send + 'static,
{
    let handle = Handle::current();
    spawn_blocking(move || handle.block_on(call()))
        .await
        .map_err(|err| anyhow!("the board transport worker failed: {err}"))?
}
