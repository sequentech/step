// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee's sessions: one braid session per board it runs, kept in step
//! with the platform's list of its boards.
//!
//! The list is a hint: a board's Configuration is the authority on whether
//! the trustee takes part in it. A session whose board service fails is tried
//! again on the next cycle; one that meets a verdict is halted for good in
//! this process, and its halt is reported until the platform has recorded it.
//! Each board's session keeps a store, which the trustee never deletes: braid
//! checks the board against it after a restart, and the store of a DKG board
//! outlives its ceremony, for the tallies over its key. A tally board's session
//! reads the board together with its parent DKG board, which braid checks
//! against what this trustee's own session over the parent committed to, as
//! that session's store kept it.
//!
//! A session takes part with the identity of the trustee's [`KeyRing`] that
//! its board's Configuration lists. A trustee that keeps its keys file has
//! one, for every board. A trustee whose keys are sealed to the HSM runs a
//! tally board once that tally's keys are held, and has no session over a DKG
//! board whose keys it has sealed.

use std::any::Any;
use std::collections::BTreeMap;
#[cfg(feature = "native")]
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(feature = "native")]
use std::path::PathBuf;
#[cfg(feature = "native")]
use std::sync::Arc;

use crate::keyring::KeyRing;
use crate::{
    BoardName, Ctx, ProtocolBoardKind, TrusteeBoard, TrusteePublicKeys,
    TrusteeReport, TrusteeReportKind, TrusteeSecrets,
};
use anyhow::{anyhow, bail, ensure, Context as _, Result};
use tracing::{error, info, warn};
use uuid::Uuid;
use wbraid::board::persistence::Persistence;
/// What an embedder implements to add headers, such as a platform access
/// token, to the requests to the board service.
pub use wbraid::board::transport::RequestHeaders;
use wbraid::board::transport::Transport;
use wbraid::board::BoardClient;
use wbraid::messages::newtypes::ConfigurationHash;
use wbraid::messages::predicate::Predicate;
#[cfg(feature = "native")]
use wbraid::native::http_transport::HttpTransport;
#[cfg(feature = "native")]
use wbraid::native::persistence::SqlitePersistence;
use wbraid::session::Session;
use wbraid::trustee::Trustee;

use crate::trustee_transport::{classify, OutageTagged, Verdict};

#[cfg(all(test, feature = "native"))]
mod tests;

/// The code a halt report's detail starts with when a trustee whose keys are
/// sealed to the HSM has no keys for a DKG board it hasn't sealed.
pub const TRUSTEE_KEYS_LOST: &str = "TRUSTEE_KEYS_LOST";

/// What follows [`TRUSTEE_KEYS_LOST`] in the halt report's detail.
const TRUSTEE_KEYS_LOST_TEXT: &str = "this trustee server restarted before \
     sealing its keys for this ceremony; start a new keys ceremony";

/// Where a session set gets a board's transport and its session's store.
#[async_trait::async_trait(?Send)]
pub trait BoardAccess {
    type Transport: Transport<Ctx>;
    type Persistence: Persistence;

    /// The transport to a board. The session set tags its errors.
    fn transport(&self, board: &BoardName) -> Self::Transport;

    /// The store of a board's session, created if it does not exist.
    async fn store(&self, board: &BoardName) -> Result<Self::Persistence>;
}

/// The board service, over braid's HTTP transport.
#[cfg(feature = "native")]
pub struct B4Boards {
    b4_url: String,
    stores: SessionStores,
    /// Headers for every request to the board service; none when absent.
    headers: Option<Arc<dyn RequestHeaders + Send + Sync>>,
}

#[cfg(feature = "native")]
impl B4Boards {
    pub fn new(b4_url: String, stores: SessionStores) -> B4Boards {
        B4Boards {
            b4_url,
            stores,
            headers: None,
        }
    }

    /// Send `headers` with every request to the board service, as a gateway
    /// in front of it requires. Presigned storage URLs never get them.
    pub fn with_headers(
        self,
        headers: Arc<dyn RequestHeaders + Send + Sync>,
    ) -> B4Boards {
        B4Boards {
            headers: Some(headers),
            ..self
        }
    }
}

#[cfg(feature = "native")]
#[async_trait::async_trait(?Send)]
impl BoardAccess for B4Boards {
    type Transport = HttpTransport;
    type Persistence = SqlitePersistence;

    fn transport(&self, board: &BoardName) -> HttpTransport {
        let transport = HttpTransport::new(&self.b4_url, board.as_str());
        match &self.headers {
            Some(headers) => transport.with_headers(Arc::clone(headers)),
            None => transport,
        }
    }

    async fn store(&self, board: &BoardName) -> Result<SqlitePersistence> {
        self.stores.open(board)
    }
}

/// The directory of the sessions' stores: one SQLite file per board, named
/// after it.
#[cfg(feature = "native")]
pub struct SessionStores {
    directory: PathBuf,
}

#[cfg(feature = "native")]
impl SessionStores {
    /// The stores under `directory`, which is created if it does not exist.
    pub fn new(directory: PathBuf) -> Result<SessionStores> {
        fs::create_dir_all(&directory).with_context(|| {
            format!(
                "creating the session store directory {}",
                directory.display()
            )
        })?;
        Ok(SessionStores { directory })
    }

    fn open(&self, board: &BoardName) -> Result<SqlitePersistence> {
        let path = self.directory.join(format!("{board}.sqlite"));
        // SQLite's error names the file, and this error may be reported to
        // the platform, which is never told a path: the file goes to the log.
        SqlitePersistence::open(&path).map_err(|err| {
            error!(
                board = %board,
                "opening the session store {} failed: {err:#}",
                path.display()
            );
            anyhow!("the session store of board {board} cannot be opened")
        })
    }
}

type BoardSession<A> = Session<
    Ctx,
    OutageTagged<<A as BoardAccess>::Transport>,
    <A as BoardAccess>::Persistence,
>;

/// A board's session and the identity it takes part with.
type Joined<A> = (BoardSession<A>, TrusteePublicKeys);

/// What the trustee knows about one board.
enum BoardEntry<A: BoardAccess> {
    /// The board's session, with the identity it takes part with and the
    /// outage its last cycle met.
    Open {
        session: Box<BoardSession<A>>,
        identity: TrusteePublicKeys,
        outage: Option<String>,
    },
    /// Opening the session met an outage: tried again on the next cycle.
    Unreachable { outage: String },
    /// Not this trustee's to run, for as long as it is listed.
    Skipped,
    /// A tally board whose keys the ring doesn't hold: tried again once the
    /// ring has changed since `generation`.
    Locked { generation: u64 },
    /// A DKG board whose keys this trustee has sealed: no session, for as
    /// long as it is listed. Its session store stays.
    Sealed,
    /// A DKG board none of the ring's identities takes part in, met while the
    /// sealed boards were not known: no session and no report, and tried
    /// again on every reconcile until an authoritative list of the sealed
    /// boards decides it.
    Undecided,
    /// The session halted: never advanced again in this process, and
    /// reported, listed or not, until the platform has recorded it.
    Halted { detail: String },
}

/// One trustee's sessions, one entry per board name.
pub struct SessionSet<A: BoardAccess> {
    /// The trustee's name, which braid stamps into the messages it signs.
    name: String,
    keyring: KeyRing,
    access: A,
    entries: BTreeMap<BoardName, BoardEntry<A>>,
    /// The boards of the last list, in its order.
    listed: Vec<BoardName>,
    /// The ring's generation when the entries were last reconciled.
    generation: u64,
}

impl<A: BoardAccess> SessionSet<A> {
    /// The sessions of a trustee that keeps its keys file, whose secrets are
    /// `secrets`.
    pub fn new(
        name: String,
        secrets: TrusteeSecrets,
        access: A,
    ) -> SessionSet<A> {
        SessionSet::with_keyring(name, KeyRing::permanent(secrets), access)
    }

    /// The sessions of a trustee that takes part with the identities of
    /// `keyring`.
    pub fn with_keyring(
        name: String,
        keyring: KeyRing,
        access: A,
    ) -> SessionSet<A> {
        let generation = keyring.generation();
        SessionSet {
            name,
            keyring,
            access,
            entries: BTreeMap::new(),
            listed: Vec::new(),
            generation,
        }
    }

    /// The ring, to add, hold or drop identities. The sessions follow it on
    /// the next reconcile.
    pub fn keyring_mut(&mut self) -> &mut KeyRing {
        &mut self.keyring
    }

    /// Close the sessions that take part with `identity`. Their stores stay,
    /// and their boards are opened again on the next reconcile with what the
    /// ring then holds.
    pub fn forget(&mut self, identity: &TrusteePublicKeys) {
        self.entries.retain(|name, entry| match entry {
            BoardEntry::Open { identity: used, .. } if used == identity => {
                info!(board = %name, "identity forgotten: session closed, store kept");
                false
            }
            _ => true,
        });
    }

    /// Close the sessions whose identity the ring no longer has, as a
    /// reconcile does once the ring has changed, without a list to follow.
    /// Their stores stay, and their boards are opened again on the next
    /// reconcile with what the ring then holds.
    pub fn close_unheld(&mut self) {
        let keyring = &self.keyring;
        self.entries.retain(|name, entry| match entry {
            BoardEntry::Open { identity, .. } => {
                let held = keyring.by_public_keys(identity).is_some();
                if !held {
                    info!(
                        board = %name,
                        "its keys are no longer held: session closed, \
                         store kept"
                    );
                }
                held
            }
            _ => true,
        });
    }

    /// Follow a list the platform answered: open the listed boards that have
    /// no session yet, and close the sessions of the boards it no longer
    /// lists, whose ceremonies the platform has ended. Halted entries ignore
    /// the list. Which DKG boards are sealed is not known here, so no board is
    /// halted for lost keys.
    pub async fn reconcile(&mut self, list: &[TrusteeBoard]) {
        self.reconcile_with(list, None).await;
    }

    /// [`SessionSet::reconcile`], with `sealed` the authoritative list of the
    /// DKG boards whose keys this trustee has sealed. Only such a list can
    /// halt a board for lost keys.
    pub async fn reconcile_sealed(
        &mut self,
        list: &[TrusteeBoard],
        sealed: &[BoardName],
    ) {
        self.reconcile_with(list, Some(sealed)).await;
    }

    /// Follow `list`, with the sealed boards if they are known. When the ring
    /// has changed, the sessions of identities it no longer has are closed,
    /// and the locked tally boards are tried again.
    async fn reconcile_with(
        &mut self,
        list: &[TrusteeBoard],
        sealed: Option<&[BoardName]>,
    ) {
        let generation = self.keyring.generation();
        if generation != self.generation {
            self.close_unheld();
            self.generation = generation;
        }
        self.entries.retain(|name, entry| {
            let listed = list.iter().any(|board| board.name == *name);
            match entry {
                BoardEntry::Open { .. } => {
                    if !listed {
                        info!(
                            board = %name,
                            "no longer listed: session closed, store kept"
                        );
                    }
                    listed
                }
                BoardEntry::Unreachable { .. }
                | BoardEntry::Skipped
                | BoardEntry::Locked { .. }
                | BoardEntry::Sealed
                | BoardEntry::Undecided => listed,
                BoardEntry::Halted { .. } => true,
            }
        });
        for board in list {
            let last_outage = match self.entries.get(&board.name) {
                None | Some(BoardEntry::Undecided) => None,
                Some(BoardEntry::Unreachable { outage }) => {
                    Some(outage.clone())
                }
                Some(BoardEntry::Locked { generation: locked })
                    if *locked != generation =>
                {
                    None
                }
                Some(
                    BoardEntry::Open { .. }
                    | BoardEntry::Skipped
                    | BoardEntry::Locked { .. }
                    | BoardEntry::Sealed
                    | BoardEntry::Halted { .. },
                ) => continue,
            };
            let entry = self.open(board, last_outage.as_deref(), sealed).await;
            self.entries.insert(board.name.clone(), entry);
        }
        self.listed = list.iter().map(|board| board.name.clone()).collect();
    }

    /// One update, step and post of every open session, in list order.
    pub async fn advance(&mut self) {
        for name in &self.listed {
            let Some(entry) = self.entries.get_mut(name) else {
                continue;
            };
            let (session, outage) = match entry {
                BoardEntry::Open {
                    session, outage, ..
                } => (session, outage),
                BoardEntry::Unreachable { .. }
                | BoardEntry::Skipped
                | BoardEntry::Locked { .. }
                | BoardEntry::Sealed
                | BoardEntry::Undecided
                | BoardEntry::Halted { .. } => continue,
            };
            match cycle(&mut **session).await {
                Ok(()) => {
                    if outage.take().is_some() {
                        info!(board = %name, "the board service answers again");
                    }
                }
                Err(err) => match classify(&err) {
                    Verdict::Outage => {
                        let text = format!("{err:#}");
                        if outage.as_deref() != Some(text.as_str()) {
                            warn!(board = %name, "{text}");
                        }
                        *outage = Some(text);
                    }
                    Verdict::Halt => {
                        let detail = format!("{err:#}");
                        error!(board = %name, "session halted: {detail}");
                        *entry = BoardEntry::Halted { detail };
                    }
                },
            }
        }
    }

    /// A report for every halt the platform has not recorded yet.
    pub fn pending_reports(&self) -> Vec<TrusteeReport> {
        self.entries
            .iter()
            .filter_map(|(board, entry)| match entry {
                BoardEntry::Halted { detail } => Some(TrusteeReport {
                    board: board.clone(),
                    kind: TrusteeReportKind::HALTED,
                    detail: detail.clone(),
                }),
                BoardEntry::Open { .. }
                | BoardEntry::Unreachable { .. }
                | BoardEntry::Skipped
                | BoardEntry::Locked { .. }
                | BoardEntry::Sealed
                | BoardEntry::Undecided => None,
            })
            .collect()
    }

    /// The platform has recorded the halt on `board`.
    pub fn settle(&mut self, board: &BoardName) {
        if let Some(BoardEntry::Halted { .. }) = self.entries.get(board) {
            self.entries.remove(board);
        }
    }

    async fn open(
        &self,
        board: &TrusteeBoard,
        last_outage: Option<&str>,
        sealed: Option<&[BoardName]>,
    ) -> BoardEntry<A> {
        let name = &board.name;
        let connected = match board.kind {
            ProtocolBoardKind::DKG => self.connect(name).await,
            ProtocolBoardKind::TALLY => {
                self.connect_union(name, board.parent.as_ref()).await
            }
        };
        match connected {
            Ok(Some((session, identity))) => {
                info!(board = %name, "session opened");
                BoardEntry::Open {
                    session: Box::new(session),
                    identity,
                    outage: None,
                }
            }
            Ok(None) => self.unlisted(board, sealed),
            Err(err) => match classify(&err) {
                Verdict::Outage => {
                    let outage = format!("{err:#}");
                    if last_outage != Some(outage.as_str()) {
                        warn!(
                            board = %name,
                            "cannot open the session: {outage}"
                        );
                    }
                    BoardEntry::Unreachable { outage }
                }
                Verdict::Halt => {
                    let detail = format!("{err:#}");
                    error!(board = %name, "session halted: {detail}");
                    BoardEntry::Halted { detail }
                }
            },
        }
    }

    /// The entry of a board whose Configuration lists none of the ring's
    /// identities. A trustee that keeps its keys file skips it, as it always
    /// has. A trustee whose keys are sealed waits for a tally's keys, and has
    /// no session over a DKG board it has sealed. Only an authoritative list
    /// of the sealed boards, `sealed`, can halt a DKG board for lost keys: one
    /// missing from it means the server restarted before sealing that
    /// ceremony's keys. Without the list, the board waits undecided.
    fn unlisted(
        &self,
        board: &TrusteeBoard,
        sealed: Option<&[BoardName]>,
    ) -> BoardEntry<A> {
        let name = &board.name;
        if self.keyring.has_permanent() {
            error!(
                board = %name,
                "the board's Configuration does not name this trustee's \
                 signing key: skipped while listed"
            );
            return BoardEntry::Skipped;
        }
        match (board.kind, sealed) {
            (ProtocolBoardKind::TALLY, _) => {
                info!(board = %name, "waiting for this tally's keys");
                BoardEntry::Locked {
                    generation: self.keyring.generation(),
                }
            }
            (ProtocolBoardKind::DKG, None) => BoardEntry::Undecided,
            (ProtocolBoardKind::DKG, Some(sealed)) if sealed.contains(name) => {
                info!(board = %name, "this ceremony's keys are sealed");
                BoardEntry::Sealed
            }
            (ProtocolBoardKind::DKG, Some(_)) => {
                let detail =
                    format!("{TRUSTEE_KEYS_LOST}: {TRUSTEE_KEYS_LOST_TEXT}");
                error!(board = %name, "session halted: {detail}");
                BoardEntry::Halted { detail }
            }
        }
    }

    /// The session over a DKG board and the identity it takes part with, or
    /// `None` when the board's Configuration lists none of the ring's
    /// identities.
    async fn connect(&self, name: &BoardName) -> Result<Option<Joined<A>>> {
        let store = self.access.store(name).await?;
        let transport = OutageTagged::new(self.access.transport(name));
        let client = BoardClient::<Ctx, _, _>::connect(transport, store)
            .await
            .context("connecting to the board")?;
        let configuration = client.configuration();
        if self.keyring.listed_in(configuration).is_none() {
            return Ok(None);
        }
        let original = BoardName::for_dkg(&Uuid::from_u128(configuration.id));
        let client = if original != *name {
            // A remapped DKG is the same cryptographic execution. Preserve the
            // trustee's observations AND its handed-off slots before inference
            // can run. Original staged handles belong to another board; pin
            // their predicates instead, so missing archived bodies halt before
            // the trustee can regenerate an already handed-off artifact.
            let original_store = self.access.store(&original).await?;
            let mut records = original_store.load().await?;
            records.extend(
                original_store
                    .load_own_posts()
                    .await?
                    .into_iter()
                    .map(|(predicate, _)| predicate),
            );
            ensure!(
                !records.is_empty(),
                "the original DKG session store is empty: this trustee has no record of its key generation"
            );
            let expected =
                ConfigurationHash::from_configuration(configuration)?;
            ensure!(
                records
                    .iter()
                    .all(|predicate| predicate.get_configuration() == expected),
                "the original DKG record names a different configuration"
            );
            let mut store = self.access.store(name).await?;
            for predicate in records {
                store.persist(&predicate).await?;
            }
            BoardClient::<Ctx, _, _>::connect(
                OutageTagged::new(self.access.transport(name)),
                store,
            )
            .await
            .context("connecting to the imported board")?
        } else {
            client
        };
        self.join(client)
    }

    /// The session over a tally board read together with its parent DKG
    /// board, and the identity it takes part with, or `None` when the
    /// parent's Configuration lists none of the ring's identities.
    async fn connect_union(
        &self,
        name: &BoardName,
        parent: Option<&BoardName>,
    ) -> Result<Option<Joined<A>>> {
        let parent = parent.with_context(|| {
            format!("tally board {name} is listed without its parent board")
        })?;
        let seed = self.seed(parent).await?;
        let store = self.access.store(name).await?;
        let client = BoardClient::<Ctx, _, _>::connect_union(
            OutageTagged::new(self.access.transport(name)),
            OutageTagged::new(self.access.transport(parent)),
            store,
            seed,
        )
        .await
        .with_context(|| {
            format!("connecting to the board and its parent board {parent}")
        })?;
        self.join(client)
    }

    /// What this trustee's session over a DKG board committed to, as that
    /// session's store kept it: what braid checks the board against when one
    /// of its tally boards is read together with it. An empty store means this
    /// trustee has no record of that key generation, and the board is then
    /// never taken on trust.
    async fn seed(&self, parent: &BoardName) -> Result<Vec<Predicate>> {
        let mut seed =
            self.access.store(parent).await?.load().await.with_context(
                || format!("reading the session store of board {parent}"),
            )?;
        if seed.is_empty() {
            // Import remaps the platform board name while retaining the signed
            // configuration's immutable ID. Reuse only this trustee's own
            // observations of that original DKG; connect_union still checks
            // every parent commitment against them before the tally runs.
            let message = OutageTagged::new(self.access.transport(parent))
                .fetch_configuration()
                .await
                .with_context(|| {
                    format!(
                        "reading the configuration of parent board {parent}"
                    )
                })?;
            let configuration = message
                .verify_configuration()
                .context("verifying the parent board's configuration")?;
            let original =
                BoardName::for_dkg(&Uuid::from_u128(configuration.id));
            if original != *parent {
                seed = self.access.store(&original).await?.load().await
                    .with_context(|| format!("reading the original session store of board {original}"))?;
                let expected =
                    ConfigurationHash::from_configuration(&configuration)?;
                ensure!(
                    seed.iter()
                        .all(|predicate| predicate.get_configuration()
                            == expected),
                    "the original DKG record names a different configuration"
                );
            }
        }
        if seed.is_empty() {
            bail!(
                "the session store of parent board {parent} is empty: this \
                 trustee has no record of its key generation"
            );
        }
        Ok(seed)
    }

    /// This trustee's session over a connected board, with the identity of
    /// the ring the board's Configuration lists, or `None` when it lists none
    /// of them.
    fn join(
        &self,
        client: BoardClient<Ctx, OutageTagged<A::Transport>, A::Persistence>,
    ) -> Result<Option<Joined<A>>> {
        let Some(secrets) = self.keyring.listed_in(client.configuration())
        else {
            return Ok(None);
        };
        let identity = secrets
            .public_keys()
            .context("the public keys of the trustee's identity")?;
        let (signing_key, share_encryption) = secrets.clone().into_parts();
        let trustee = Trustee::new(
            self.name.clone(),
            signing_key,
            share_encryption,
            client.configuration(),
        )
        .context("taking part in the board's Configuration")?;
        Ok(Some((Session::new(trustee, client), identity)))
    }
}

/// One update-first cycle of a session, phase by phase.
async fn cycle<T: Transport<Ctx>, P: Persistence>(
    session: &mut Session<Ctx, T, P>,
) -> Result<()> {
    session.update().await.context("updating from the board")?;
    let messages =
        without_panics(|| session.step()).context("running the protocol")?;
    session.post(messages).await.context("posting to the board")
}

/// Backstop for native: a panic in a step becomes an error that halts that
/// board only. The browser build aborts on panic and cannot recover, so a
/// peer's message must fail with an error inside braid; this catches only
/// what that misses. The step only reads the session, and a halted session
/// is never used again.
fn without_panics<T>(step: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|payload| {
        Err(anyhow!(
            "braid panicked: {}",
            panic_message(payload.as_ref())
        ))
    })
}

/// The message a panic was raised with.
fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message
    } else {
        "a panic without a message"
    }
}

#[cfg(all(test, feature = "native"))]
mod header_tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use super::*;

    struct FixedHeaders;

    #[async_trait::async_trait(?Send)]
    impl RequestHeaders for FixedHeaders {
        async fn headers(&self) -> Result<Vec<(String, String)>> {
            Ok(vec![("Authorization".into(), "Bearer board-token".into())])
        }
    }

    /// A board service that answers one request with HTTP 503 and returns
    /// its request line and headers, lowercased. Its URL is returned only
    /// once the service has polled for a connection and found none, so a
    /// request always reaches a waiting service.
    fn board_service() -> (String, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/b4/", listener.local_addr().unwrap());
        let (polled, waiting) = mpsc::sync_channel(1);
        let server = thread::spawn(move || {
            // The client cannot know the URL yet. Feed that first empty poll
            // through the real retry path, even if the client connects quickly.
            let mut accepted = listener.accept();
            assert_eq!(
                accepted.as_ref().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            polled.send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let (mut stream, _) = loop {
                match accepted {
                    Ok(connection) => break connection,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock =>
                    {
                        assert!(Instant::now() < deadline, "no request");
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept failed: {error}"),
                }
                accepted = listener.accept();
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut head = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                head.push(line.trim_end().to_lowercase());
            }
            write!(
                stream,
                "HTTP/1.1 503 Fixture\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            )
            .unwrap();
            head
        });
        // On a timeout no URL is handed out, and the service still ends by
        // its own deadline.
        waiting
            .recv_timeout(Duration::from_secs(5))
            .expect("board service never polled");
        (url, server)
    }

    async fn request_head(boards: impl Fn(String) -> B4Boards) -> Vec<String> {
        let (url, server) = board_service();
        let board =
            BoardName::parse("dkg_d9792af071b849528aac94bc0fead5f7").unwrap();
        let error =
            boards(url).transport(&board).fetch_raw().await.unwrap_err();
        assert!(format!("{error:#}").contains("503"), "{error:#}");
        server.join().unwrap()
    }

    #[tokio::test]
    async fn b4_boards_send_their_headers_to_the_board_service_under_its_path()
    {
        let directory = tempfile::tempdir().unwrap();
        let stores = || SessionStores::new(directory.path().to_path_buf());
        let with = request_head(|url| {
            B4Boards::new(url, stores().unwrap())
                .with_headers(Arc::new(FixedHeaders))
        })
        .await;
        assert_eq!(
            with[0],
            "get /b4/boards/dkg_d9792af071b849528aac94bc0fead5f7/messages \
             http/1.1"
        );
        assert!(
            with.contains(&"authorization: bearer board-token".to_owned()),
            "{with:?}"
        );
        let without =
            request_head(|url| B4Boards::new(url, stores().unwrap())).await;
        assert!(
            !without
                .iter()
                .any(|line| line.starts_with("authorization:")),
            "{without:?}"
        );
    }
}
