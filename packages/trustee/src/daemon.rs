// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The poll loop: every second, report the halts the platform has not
//! recorded, ask for this trustee's boards, follow the list and advance the
//! sessions. A runner whose keys are sealed to the HSM also registers its
//! identity, has its keys sealed, and has them opened for the actions a
//! member of the trustee authorizes.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use async_trait::async_trait;
use tokio::signal::unix::{signal, SignalKind};
use tokio::time::sleep;
use tracing::{debug, error, info};

use crate::hsm::TrusteeKeysService;
use crate::platform::{PlatformClient, Registration};
use protocol_board::sealed_keys::{
    MemberAuthorization, SealedKeysFor, SealedKeysRefusal, SealedTrusteeKeys,
    TrusteeKeysOpen, TrusteeKeysPurpose, TrusteeKeysSeal,
};
use protocol_board::trustee_sessions::{BoardAccess, SessionSet};
use protocol_board::{
    BoardName, CustodyRequest, KeyRing, ProtocolBoardKind, TrusteeAction,
    TrusteeActionFailure, TrusteeActionKind, TrusteeActionOutcome,
    TrusteeActionResult, TrusteeBoard, TrusteeEventUpdates, TrusteePublicKeys,
    TrusteeReport, TrusteeSecrets,
};

/// The pause between two cycles.
const CYCLE_PAUSE: Duration = Duration::from_secs(1);

/// The shortest wait between the platform's acknowledgement of a seal that
/// failed and the seal's next attempt.
const SEAL_RETRY_PAUSE: Duration = Duration::from_secs(60);

/// The cycles between two registrations of an identity already registered.
/// The platform may have lost it (a tenant reset restores older keys and
/// drops the runner's binding): the same keys are registered again, never
/// new ones.
const REGISTRATION_REFRESH_CYCLES: u32 = 60;

/// Run cycles until SIGTERM or SIGINT, which end the loop between two cycles.
pub(crate) async fn run<A: BoardAccess>(
    mut platform: PlatformClient,
    mut sessions: SessionSet<A>,
    trustee_name: String,
    secrets: TrusteeSecrets,
) -> Result<()> {
    let mut terminate =
        signal(SignalKind::terminate()).context("listening for SIGTERM")?;
    let mut interrupt =
        signal(SignalKind::interrupt()).context("listening for SIGINT")?;
    loop {
        poll_once(&mut platform, &mut sessions, &trustee_name, &secrets).await;
        tokio::select! {
            () = sleep(CYCLE_PAUSE) => {}
            _ = terminate.recv() => {
                info!("SIGTERM received: stopping");
                return Ok(());
            }
            _ = interrupt.recv() => {
                info!("SIGINT received: stopping");
                return Ok(());
            }
        }
    }
}

/// One cycle. A failed report is tried again next cycle; a failed list ends
/// the cycle with no session opened, closed or advanced.
async fn poll_once<A: BoardAccess>(
    platform: &mut PlatformClient,
    sessions: &mut SessionSet<A>,
    trustee_name: &str,
    secrets: &TrusteeSecrets,
) {
    for report in sessions.pending_reports() {
        match platform.report(&report).await {
            Ok(()) => {
                info!(board = %report.board, "the platform recorded the halt");
                sessions.settle(&report.board);
            }
            Err(err) => {
                error!(board = %report.board, "reporting the halt: {err:#}");
            }
        }
    }
    match platform.updates().await {
        Ok(updates) => {
            for action in updates.actions {
                match action.action {
                    TrusteeActionKind::CreateCustodyProof { request } => {
                        let outcome = if request.trustee_name != trustee_name {
                            TrusteeActionOutcome::Failed {
                                detail: "The request names another trustee"
                                    .into(),
                                code: None,
                            }
                        } else {
                            match request.attest(secrets) {
                                Ok(custody_proof_json) => {
                                    TrusteeActionOutcome::Ready {
                                        custody_proof_json,
                                    }
                                }
                                Err(error) => TrusteeActionOutcome::Failed {
                                    detail: format!("{error:#}"),
                                    code: None,
                                },
                            }
                        };
                        let result = TrusteeActionResult {
                            id: action.id,
                            request,
                            outcome,
                        };
                        if let Err(error) =
                            platform.action_result(&result).await
                        {
                            error!(action = %result.id, "Submitting trustee action result: {error:#}");
                        }
                    }
                    TrusteeActionKind::SealTrusteeKeys { .. }
                    | TrusteeActionKind::OpenTrusteeKeys { .. }
                    | TrusteeActionKind::Unknown => {
                        tracing::debug!(action = %action.id, "Skipping unsupported trustee action")
                    }
                }
            }
            sessions.reconcile(&updates.boards).await;
            sessions.advance().await;
        }
        Err(err) => error!("fetching this trustee's event updates: {err:#}"),
    }
}

/// What a runner whose keys are sealed to the HSM needs of its sessions.
#[async_trait(?Send)]
pub(crate) trait SealedSessions {
    fn pending_reports(&self) -> Vec<TrusteeReport>;
    fn settle(&mut self, board: &BoardName);
    fn keyring_mut(&mut self) -> &mut KeyRing;
    fn close_unheld(&mut self);
    async fn reconcile(&mut self, list: &[TrusteeBoard]);
    async fn reconcile_sealed(
        &mut self,
        list: &[TrusteeBoard],
        sealed: &[BoardName],
    );
    async fn advance(&mut self);
}

#[async_trait(?Send)]
impl<A: BoardAccess> SealedSessions for SessionSet<A> {
    fn pending_reports(&self) -> Vec<TrusteeReport> {
        SessionSet::pending_reports(self)
    }

    fn settle(&mut self, board: &BoardName) {
        SessionSet::settle(self, board);
    }

    fn keyring_mut(&mut self) -> &mut KeyRing {
        SessionSet::keyring_mut(self)
    }

    fn close_unheld(&mut self) {
        SessionSet::close_unheld(self);
    }

    async fn reconcile(&mut self, list: &[TrusteeBoard]) {
        SessionSet::reconcile(self, list).await;
    }

    async fn reconcile_sealed(
        &mut self,
        list: &[TrusteeBoard],
        sealed: &[BoardName],
    ) {
        SessionSet::reconcile_sealed(self, list, sealed).await;
    }

    async fn advance(&mut self) {
        SessionSet::advance(self).await;
    }
}

/// Whether the identity new keys ceremonies are to take is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegistrationState {
    Pending,
    Registered,
}

/// An answer to an action, kept until the platform acknowledges it, so that
/// a repeated action is answered again without a second call to the HSM
/// service.
struct Answer {
    result: TrusteeActionResult,
    /// The identity whose keys the answer sealed.
    sealed: Option<TrusteePublicKeys>,
    /// What follows once the platform acknowledges it.
    then: Acknowledged,
}

/// What follows an acknowledged answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Acknowledged {
    /// The action is answered for good.
    Done,
    /// A seal that failed: the action is answered again, with a new call to
    /// the HSM service, once [`SEAL_RETRY_PAUSE`] has passed since the
    /// acknowledgement. Losing a seal loses the ceremony's keys for this
    /// trustee, a seal uses no member's sign-in, and the platform keeps the
    /// first sealed file, so repeating it is safe.
    SealAgain,
}

impl Answer {
    /// An answer that ends its action once acknowledged.
    fn done(result: TrusteeActionResult) -> Answer {
        Answer {
            result,
            sealed: None,
            then: Acknowledged::Done,
        }
    }
}

/// Why an open fails, as its result says it.
type OpenFailure = (Option<TrusteeActionFailure>, String);

/// What an open is for, once the action is checked.
enum OpenPurpose {
    Check,
    Tally(BoardName),
}

/// What a runner whose keys are sealed to the HSM keeps between cycles.
pub(crate) struct SealedRunner {
    trustee_name: String,
    /// The longest that keys opened for a tally are held for its board.
    max_hold: Duration,
    /// The identity new keys ceremonies are to take.
    current: TrusteePublicKeys,
    registration: RegistrationState,
    /// The cycles since the current identity was last registered, or since
    /// a registration of it was last attempted again.
    cycles_since_registration: u32,
    /// Whether the last registration was refused as in use, so that it is
    /// logged once.
    in_use_logged: bool,
    /// Earlier identities: dropped once every listed DKG board is sealed.
    retiring: Vec<TrusteePublicKeys>,
    /// Answers the platform has not acknowledged, by action id.
    unacknowledged: BTreeMap<String, Answer>,
    /// The actions whose answers the platform acknowledged, not answered
    /// again.
    acknowledged: BTreeSet<String>,
    /// The seals that failed, by action id, and when each may be attempted
    /// again, in seconds since the Unix epoch.
    seal_again: BTreeMap<String, u64>,
    /// The actions this runner doesn't answer, so that each is logged once.
    unanswered: BTreeSet<String>,
    /// The tally boards opened keys are held for, and whether a board of the
    /// same tally session has been listed since.
    held: BTreeMap<BoardName, bool>,
}

impl SealedRunner {
    /// A runner that takes part with a fresh identity, added to `keyring`
    /// and registered on the first cycle.
    pub(crate) fn start(
        trustee_name: String,
        max_hold: Duration,
        keyring: &mut KeyRing,
    ) -> Result<SealedRunner> {
        Ok(SealedRunner {
            trustee_name,
            max_hold,
            current: fresh_identity(keyring)?,
            registration: RegistrationState::Pending,
            cycles_since_registration: 0,
            in_use_logged: false,
            retiring: Vec::new(),
            unacknowledged: BTreeMap::new(),
            acknowledged: BTreeSet::new(),
            seal_again: BTreeMap::new(),
            unanswered: BTreeSet::new(),
            held: BTreeMap::new(),
        })
    }

    async fn register(&mut self, platform: &mut PlatformClient) {
        match platform.register_keys(&self.current).await {
            Ok(Registration::Registered) => {
                info!("registered this runner's identity for the next keys ceremonies");
                self.registration = RegistrationState::Registered;
                self.cycles_since_registration = 0;
                self.in_use_logged = false;
            }
            Ok(Registration::InUse) => {
                if !self.in_use_logged {
                    info!(
                        "a running keys ceremony uses keys of this trustee \
                         that are not sealed for it: registering again on \
                         each cycle"
                    );
                    self.in_use_logged = true;
                }
            }
            Ok(Registration::Refused(code)) => {
                error!(code = %code, "the platform refused this runner's identity");
            }
            Err(err) => error!("registering this runner's identity: {err:#}"),
        }
    }

    /// Register the current identity again, with the same keys, once every
    /// [`REGISTRATION_REFRESH_CYCLES`] cycles: a tenant reset may have put
    /// older keys back in the trustee's row and dropped this runner's
    /// binding. The platform takes the same keys again without changing
    /// anything else. The identity stays registered whatever the answer: a
    /// refused or failed refresh is attempted again on the next round.
    async fn refresh(&mut self, platform: &mut PlatformClient) {
        self.cycles_since_registration =
            self.cycles_since_registration.saturating_add(1);
        if self.cycles_since_registration < REGISTRATION_REFRESH_CYCLES {
            return;
        }
        self.cycles_since_registration = 0;
        match platform.register_keys(&self.current).await {
            Ok(Registration::Registered) => {}
            Ok(Registration::InUse) => info!(
                "a running keys ceremony uses other keys of this trustee: \
                 this runner's identity is registered again later"
            ),
            Ok(Registration::Refused(code)) => {
                error!(code = %code, "the platform refused this runner's identity again");
            }
            Err(err) => {
                error!("registering this runner's identity again: {err:#}")
            }
        }
    }

    /// Answer `action`, or send its answer again, at most once per cycle. An
    /// answer the platform hasn't acknowledged is sent again as it was,
    /// without a second call to the HSM service. An acknowledged action is
    /// not answered again, except a seal that failed, which is attempted
    /// again, with a new call, once [`SEAL_RETRY_PAUSE`] has passed since the
    /// platform acknowledged the failure. An open is never attempted twice.
    /// `now` gives the time, in seconds since the Unix epoch.
    async fn act<H: TrusteeKeysService>(
        &mut self,
        platform: &mut PlatformClient,
        keyring: &mut KeyRing,
        hsm: &H,
        action: TrusteeAction,
        now: &dyn Fn() -> u64,
    ) {
        let TrusteeAction { id, action } = action;
        if self.acknowledged.contains(&id) {
            return;
        }
        if self.seal_again.get(&id).is_some_and(|due| now() < *due) {
            return;
        }
        let answer = match self.unacknowledged.remove(&id) {
            Some(answer) => answer,
            None => {
                self.seal_again.remove(&id);
                match self.answer(keyring, hsm, &id, action, now()).await {
                    Some(answer) => answer,
                    None => return,
                }
            }
        };
        match platform.action_result(&answer.result).await {
            Ok(()) => {
                if let Some(sealed) = &answer.sealed {
                    self.rotate_after_seal(keyring, sealed);
                }
                match answer.then {
                    Acknowledged::Done => {
                        self.acknowledged.insert(id);
                    }
                    Acknowledged::SealAgain => {
                        info!(action = %id, "the seal failed: it is attempted again in a minute");
                        let due =
                            now().saturating_add(SEAL_RETRY_PAUSE.as_secs());
                        self.seal_again.insert(id, due);
                    }
                }
            }
            Err(err) => {
                error!(action = %id, "Submitting trustee action result: {err:#}");
                self.unacknowledged.insert(id, answer);
            }
        }
    }

    async fn answer<H: TrusteeKeysService>(
        &mut self,
        keyring: &mut KeyRing,
        hsm: &H,
        id: &str,
        action: TrusteeActionKind,
        now: u64,
    ) -> Option<Answer> {
        match action {
            TrusteeActionKind::CreateCustodyProof { request } => {
                Some(Answer::done(TrusteeActionResult {
                    id: id.to_string(),
                    request,
                    outcome: TrusteeActionOutcome::Failed {
                        detail: "This trustee's keys are sealed to the HSM: \
                                 a member of the trustee opens them for a \
                                 custody check"
                            .into(),
                        code: Some(TrusteeActionFailure::KeysNotHeld),
                    },
                }))
            }
            TrusteeActionKind::SealTrusteeKeys { request } => {
                self.seal(keyring, hsm, id, request).await
            }
            TrusteeActionKind::OpenTrusteeKeys {
                request,
                file,
                authorization,
                board,
            } => {
                let outcome = match self
                    .open(
                        keyring,
                        hsm,
                        &request,
                        file,
                        authorization,
                        board,
                        now,
                    )
                    .await
                {
                    Ok(custody_proof_json) => {
                        TrusteeActionOutcome::Ready { custody_proof_json }
                    }
                    Err((code, detail)) => {
                        TrusteeActionOutcome::Failed { detail, code }
                    }
                };
                // An open is answered for good, whatever its outcome: the
                // member's token may already be spent.
                Some(Answer::done(TrusteeActionResult {
                    id: id.to_string(),
                    request,
                    outcome,
                }))
            }
            TrusteeActionKind::Unknown => {
                debug!(action = %id, "Skipping unsupported trustee action");
                None
            }
        }
    }

    /// Seal the keys of the ring's identity that `request` names, with one
    /// call to the HSM service per attempt. A seal that fails is attempted
    /// again later. A request for keys the ring doesn't hold is not
    /// answered.
    async fn seal<H: TrusteeKeysService>(
        &mut self,
        keyring: &KeyRing,
        hsm: &H,
        id: &str,
        request: CustodyRequest,
    ) -> Option<Answer> {
        let keys = request_keys(&request);
        let secrets = if request.trustee_name == self.trustee_name {
            keyring.by_public_keys(&keys)
        } else {
            None
        };
        let Some(secrets) = secrets else {
            if self.unanswered.insert(id.to_string()) {
                info!(action = %id, "not answering a seal of keys this runner doesn't hold");
            }
            return None;
        };
        let seal = match secrets.to_sealable() {
            Ok(sealable) => TrusteeKeysSeal::new(
                request.election_event_id.clone(),
                request.keys_ceremony_id.clone(),
                sealable.as_bytes(),
            ),
            Err(err) => {
                return Some(Answer {
                    result: TrusteeActionResult {
                        id: id.to_string(),
                        request,
                        outcome: TrusteeActionOutcome::Failed {
                            detail: format!("{err:#}"),
                            code: None,
                        },
                    },
                    sealed: None,
                    then: Acknowledged::SealAgain,
                })
            }
        };
        let answered = hsm.seal(&seal).await;
        drop(seal);
        let outcome = match answered {
            Ok(file) => match file.check(&scope_of(&request)) {
                Ok(()) => match serde_json::to_string(&file) {
                    Ok(sealed_trustee_keys_json) => {
                        TrusteeActionOutcome::Sealed {
                            sealed_trustee_keys_json,
                        }
                    }
                    Err(err) => TrusteeActionOutcome::Failed {
                        detail: format!("writing the sealed file: {err}"),
                        code: None,
                    },
                },
                Err(refusal) => TrusteeActionOutcome::Failed {
                    detail: format!(
                        "The HSM service answered with a sealed file that is \
                         not this request's: {refusal}"
                    ),
                    code: Some(TrusteeActionFailure::HsmUnavailable),
                },
            },
            Err(failure) => TrusteeActionOutcome::Failed {
                detail: failure.detail,
                code: Some(failure.code),
            },
        };
        let (sealed, then) = match outcome {
            TrusteeActionOutcome::Sealed { .. } => {
                (Some(keys), Acknowledged::Done)
            }
            _ => (None, Acknowledged::SealAgain),
        };
        Some(Answer {
            result: TrusteeActionResult {
                id: id.to_string(),
                request,
                outcome,
            },
            sealed,
            then,
        })
    }

    /// The custody proof of `request` with the keys `file` opens, with one
    /// call to the HSM service, made only once the request, the file and the
    /// authorization agree. A check's keys are dropped as soon as the proof
    /// is made; a tally's are held for its board, while any board of its
    /// tally session is listed: a session has one board per weight batch,
    /// and the keys serve them all.
    #[allow(clippy::too_many_arguments)]
    async fn open<H: TrusteeKeysService>(
        &mut self,
        keyring: &mut KeyRing,
        hsm: &H,
        request: &CustodyRequest,
        file: SealedTrusteeKeys,
        authorization: MemberAuthorization,
        board: Option<BoardName>,
        now: u64,
    ) -> Result<String, OpenFailure> {
        let purpose = open_purpose(
            &self.trustee_name,
            request,
            &file,
            &authorization,
            board,
        )?;
        let opened = hsm
            .open(&TrusteeKeysOpen {
                file,
                authorization,
            })
            .await
            .map_err(|failure| (Some(failure.code), failure.detail))?;
        let secrets = {
            let keys = opened.decode().map_err(|_| {
                (
                    Some(TrusteeActionFailure::HsmUnavailable),
                    "The HSM service answered with keys this runner cannot \
                     read"
                        .to_string(),
                )
            })?;
            TrusteeSecrets::from_opened(&keys).map_err(|_| {
                (
                    Some(TrusteeActionFailure::FileDamaged),
                    "The opened file holds no trustee keys".to_string(),
                )
            })?
        };
        drop(opened);
        if secrets.public_keys().ok() != Some(request_keys(request)) {
            return Err((
                Some(TrusteeActionFailure::FileRefused),
                "The opened keys are not the ones the request names".into(),
            ));
        }
        let proof = request
            .attest(&secrets)
            .map_err(|err| (None, format!("{err:#}")))?;
        match purpose {
            OpenPurpose::Check => drop(secrets),
            OpenPurpose::Tally(board) => {
                let until = now.saturating_add(self.max_hold.as_secs());
                keyring
                    .hold(secrets, board.clone(), until)
                    .map_err(|err| (None, format!("{err:#}")))?;
                self.held.entry(board).or_insert(false);
            }
        }
        Ok(proof)
    }

    /// Once the platform has acknowledged that the keys of the current
    /// identity are sealed, a new identity is made, to be registered; the
    /// sealed one retires.
    fn rotate_after_seal(
        &mut self,
        keyring: &mut KeyRing,
        sealed: &TrusteePublicKeys,
    ) {
        if *sealed != self.current {
            return;
        }
        match fresh_identity(keyring) {
            Ok(next) => {
                let previous = std::mem::replace(&mut self.current, next);
                self.retiring.push(previous);
                self.registration = RegistrationState::Pending;
                info!(
                    "this runner's keys are sealed to the HSM: a new identity \
                     is registered for the next keys ceremonies"
                );
            }
            Err(err) => error!("making a new identity: {err:#}"),
        }
    }

    /// Settle the answers the platform has not acknowledged whose actions
    /// it no longer lists: it recorded them, or the actions ended. Each is
    /// settled as its acknowledgement would have: a seal's rotates the
    /// identity, and an answer for good is not given again. A failed seal's
    /// is dropped, to be attempted afresh if its action is listed again.
    fn settle_unlisted(
        &mut self,
        keyring: &mut KeyRing,
        listed: &BTreeSet<String>,
    ) {
        let unlisted: Vec<String> = self
            .unacknowledged
            .keys()
            .filter(|id| !listed.contains(*id))
            .cloned()
            .collect();
        for id in unlisted {
            let Some(answer) = self.unacknowledged.remove(&id) else {
                continue;
            };
            info!(action = %id, "the platform no longer lists an action whose answer it did not acknowledge: the answer is settled");
            if let Some(sealed) = &answer.sealed {
                self.rotate_after_seal(keyring, sealed);
            }
            if answer.then == Acknowledged::Done {
                self.acknowledged.insert(id);
            }
        }
    }

    /// End the holds whose tally session had a board listed and has none
    /// listed any more, and the holds that are due.
    fn follow_holds(
        &mut self,
        keyring: &mut KeyRing,
        list: &[TrusteeBoard],
        now: u64,
    ) {
        self.held.retain(|board, seen| {
            if list
                .iter()
                .any(|listed| listed.name.same_tally_session(board))
            {
                *seen = true;
                true
            } else if *seen {
                keyring.release(board);
                info!(board = %board, "no board of its tally session is listed any more: its opened keys are released");
                false
            } else {
                true
            }
        });
        self.end_due_holds(keyring, now);
    }

    /// End the holds that are due.
    fn end_due_holds(&mut self, keyring: &mut KeyRing, now: u64) {
        for board in keyring.drop_expired(now) {
            self.held.remove(&board);
            info!(board = %board, "the hold of its opened keys ended");
        }
    }

    /// Drop the earlier identities once the new one is registered and an
    /// answer that knows the sealed boards has every listed DKG board sealed.
    fn retire(
        &mut self,
        keyring: &mut KeyRing,
        list: &[TrusteeBoard],
        sealed: Option<&[BoardName]>,
    ) {
        if self.retiring.is_empty()
            || self.registration != RegistrationState::Registered
        {
            return;
        }
        let Some(sealed) = sealed else {
            return;
        };
        let all_sealed = list
            .iter()
            .filter(|board| matches!(board.kind, ProtocolBoardKind::DKG))
            .all(|board| sealed.contains(&board.name));
        if !all_sealed {
            return;
        }
        for keys in self.retiring.drain(..) {
            keyring.drop_fresh(&keys);
        }
        info!("every listed keys ceremony has this trustee's keys sealed: earlier identities dropped");
    }
}

/// Add a fresh identity to `keyring`, and give its public keys.
fn fresh_identity(keyring: &mut KeyRing) -> Result<TrusteePublicKeys> {
    let secrets = TrusteeSecrets::generate();
    let keys = secrets.public_keys()?;
    keyring.add_fresh(secrets)?;
    Ok(keys)
}

/// The public keys `request` names.
fn request_keys(request: &CustodyRequest) -> TrusteePublicKeys {
    TrusteePublicKeys {
        signing_public_key: request.signing_public_key.clone(),
        share_encryption_public_key: request
            .share_encryption_public_key
            .clone(),
    }
}

/// The tenant, election event, trustee and keys ceremony `request` names.
fn scope_of(request: &CustodyRequest) -> SealedKeysFor<'_> {
    SealedKeysFor {
        tenant_id: &request.tenant_id,
        election_event_id: &request.election_event_id,
        trustee: &request.trustee_name,
        keys_ceremony_id: &request.keys_ceremony_id,
    }
}

/// What an open is for, if the request is this trustee's and the request,
/// the file and the authorization name the same tenant, election event,
/// keys ceremony and trustee, and, for a tally, the same tally session and a
/// board. A damaged file is FILE_DAMAGED; any other mismatch, FILE_REFUSED.
fn open_purpose(
    trustee_name: &str,
    request: &CustodyRequest,
    file: &SealedTrusteeKeys,
    authorization: &MemberAuthorization,
    board: Option<BoardName>,
) -> Result<OpenPurpose, OpenFailure> {
    let refused = |detail: &str| {
        (Some(TrusteeActionFailure::FileRefused), detail.to_string())
    };
    if request.trustee_name != trustee_name {
        return Err(refused("The request names another trustee"));
    }
    file.check(&scope_of(request)).map_err(|refusal| {
        let code = match refusal {
            SealedKeysRefusal::Format
            | SealedKeysRefusal::NotBase64
            | SealedKeysRefusal::TooLarge => TrusteeActionFailure::FileDamaged,
            SealedKeysRefusal::Tenant
            | SealedKeysRefusal::ElectionEvent
            | SealedKeysRefusal::Trustee
            | SealedKeysRefusal::KeysCeremony
            | SealedKeysRefusal::KeyId
            | SealedKeysRefusal::KeyVersion => {
                TrusteeActionFailure::FileRefused
            }
        };
        (Some(code), refusal.to_string())
    })?;
    if authorization.election_event_id != request.election_event_id
        || authorization.keys_ceremony_id != request.keys_ceremony_id
    {
        return Err(refused(
            "The authorization is for another election event or keys ceremony",
        ));
    }
    match (
        &authorization.purpose,
        request.tally_session_id.as_deref(),
        board,
    ) {
        (TrusteeKeysPurpose::Check {}, None, None) => Ok(OpenPurpose::Check),
        (
            TrusteeKeysPurpose::Tally { tally_session_id },
            Some(requested),
            Some(board),
        ) if tally_session_id == requested => Ok(OpenPurpose::Tally(board)),
        _ => Err(refused("The authorization is for another purpose or tally")),
    }
}

/// Seconds since the Unix epoch.
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Run sealed cycles until SIGTERM or SIGINT, which end the loop between two
/// cycles.
pub(crate) async fn run_sealed<S: SealedSessions, H: TrusteeKeysService>(
    mut platform: PlatformClient,
    mut sessions: S,
    hsm: H,
    mut runner: SealedRunner,
) -> Result<()> {
    let mut terminate =
        signal(SignalKind::terminate()).context("listening for SIGTERM")?;
    let mut interrupt =
        signal(SignalKind::interrupt()).context("listening for SIGINT")?;
    loop {
        poll_once_sealed(
            &mut platform,
            &mut sessions,
            &hsm,
            &mut runner,
            &unix_now,
        )
        .await;
        tokio::select! {
            () = sleep(CYCLE_PAUSE) => {}
            _ = terminate.recv() => {
                info!("SIGTERM received: stopping");
                return Ok(());
            }
            _ = interrupt.recv() => {
                info!("SIGINT received: stopping");
                return Ok(());
            }
        }
    }
}

/// One cycle of a runner whose keys are sealed to the HSM: report the halts
/// the platform has not recorded, register the current identity until it is
/// taken (and the same one again from time to time), answer the actions, settle the unacknowledged answers whose
/// actions are no longer listed, follow the list (with the sealed boards only
/// when the answer has them), end the holds that are over, drop the retired
/// identities, close the sessions over keys no longer held, and advance the
/// rest. A failed update ends the cycle with nothing answered, opened or
/// advanced, once the holds that are due have ended and the sessions over
/// their keys have closed. `now` gives the time, in seconds since the Unix
/// epoch, and is read each time the cycle needs it.
async fn poll_once_sealed<S: SealedSessions, H: TrusteeKeysService>(
    platform: &mut PlatformClient,
    sessions: &mut S,
    hsm: &H,
    runner: &mut SealedRunner,
    now: &dyn Fn() -> u64,
) {
    for report in sessions.pending_reports() {
        match platform.report(&report).await {
            Ok(()) => {
                info!(board = %report.board, "the platform recorded the halt");
                sessions.settle(&report.board);
            }
            Err(err) => {
                error!(board = %report.board, "reporting the halt: {err:#}");
            }
        }
    }
    match runner.registration {
        RegistrationState::Pending => runner.register(platform).await,
        RegistrationState::Registered => runner.refresh(platform).await,
    }
    let TrusteeEventUpdates {
        boards,
        actions,
        sealed_boards,
    } = match platform.sealed_updates().await {
        Ok(updates) => updates,
        Err(err) => {
            error!("fetching this trustee's event updates: {err:#}");
            // Opened keys are not held past their deadline while the
            // platform cannot be reached.
            runner.end_due_holds(sessions.keyring_mut(), now());
            sessions.close_unheld();
            return;
        }
    };
    let listed: BTreeSet<String> =
        actions.iter().map(|action| action.id.clone()).collect();
    // Each action, and the member's token it may carry, is dropped as soon
    // as it is answered.
    for action in actions {
        runner
            .act(platform, sessions.keyring_mut(), hsm, action, now)
            .await;
    }
    runner.settle_unlisted(sessions.keyring_mut(), &listed);
    match &sealed_boards {
        Some(sealed) => sessions.reconcile_sealed(&boards, sealed).await,
        None => sessions.reconcile(&boards).await,
    }
    runner.follow_holds(sessions.keyring_mut(), &boards, now());
    runner.retire(sessions.keyring_mut(), &boards, sealed_boards.as_deref());
    sessions.close_unheld();
    sessions.advance().await;
}

#[cfg(test)]
mod sealed_tests {
    //! The cycles of a runner whose keys are sealed to the HSM, against the
    //! fake platform, a fake HSM service and sessions that record what they are
    //! told.

    use std::cell::RefCell;
    use std::io;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use protocol_board::sealed_keys::{
        OpenedTrusteeKeys, SEALED_TRUSTEE_KEYS_FORMAT,
    };
    use protocol_board::trustee_sessions::{B4Boards, SessionStores};
    use protocol_board::TrusteeReportKind;
    use serde_json::{json, Value};

    use super::*;
    use crate::hsm::HsmFailure;
    use crate::platform::tests::{
        graphql_body, platform, platform_with, Request, TOKEN,
    };

    const NAME: &str = "trustee1";
    const ACKNOWLEDGED: &str =
        r#"{"data":{"submit_trustee_action_result":{"accepted":true}}}"#;
    const REPORTED: &str =
        r#"{"data":{"report_trustee_board":{"accepted":true}}}"#;
    /// Not a real token: a recognisable text to look for.
    const MEMBER_TOKEN: &str = "MemberTokenValue81c4";
    const DKG: &str = "dkg_d9792af071b849528aac94bc0fead5f7";
    const OTHER_DKG: &str = "dkg_1a2b3c4d5e6f40718293a4b5c6d7e8f9";
    const TALLY: &str = "tally_0f6a3b2c9d8e4f10a1b2c3d4e5f60718_3";
    /// Another weight batch's board of `TALLY`'s session.
    const TALLY_NEXT_BATCH: &str = "tally_0f6a3b2c9d8e4f10a1b2c3d4e5f60718_4";
    /// A board of another tally session, of the same batch as `TALLY`.
    const OTHER_TALLY: &str = "tally_1a2b3c4d5e6f40718293a4b5c6d7e8f9_3";
    const MAX_HOLD: Duration = Duration::from_secs(3600);
    const NOW: u64 = 1_800_000_000;

    /// An HSM service that records its calls and gives the answers it is told.
    #[derive(Default)]
    struct FakeHsm {
        /// The seals asked for: election event, keys ceremony and keys.
        seals: RefCell<Vec<(String, String, String)>>,
        /// The member's token of each open asked for.
        opens: RefCell<Vec<String>>,
        sealed: RefCell<Option<Result<SealedTrusteeKeys, HsmFailure>>>,
        /// The opened keys, base64 encoded.
        opened: RefCell<Option<Result<String, HsmFailure>>>,
    }

    impl FakeHsm {
        fn sealing(answer: Result<SealedTrusteeKeys, HsmFailure>) -> FakeHsm {
            let hsm = FakeHsm::default();
            *hsm.sealed.borrow_mut() = Some(answer);
            hsm
        }

        fn opening(answer: Result<String, HsmFailure>) -> FakeHsm {
            let hsm = FakeHsm::default();
            *hsm.opened.borrow_mut() = Some(answer);
            hsm
        }
    }

    #[async_trait(?Send)]
    impl TrusteeKeysService for FakeHsm {
        async fn seal(
            &self,
            request: &TrusteeKeysSeal,
        ) -> Result<SealedTrusteeKeys, HsmFailure> {
            self.seals.borrow_mut().push((
                request.election_event_id.clone(),
                request.keys_ceremony_id.clone(),
                request.keys.clone(),
            ));
            self.sealed.borrow().clone().expect("no seal was expected")
        }

        async fn open(
            &self,
            request: &TrusteeKeysOpen,
        ) -> Result<OpenedTrusteeKeys, HsmFailure> {
            self.opens
                .borrow_mut()
                .push(request.authorization.token.clone());
            self.opened
                .borrow()
                .clone()
                .expect("no open was expected")
                .map(|keys| OpenedTrusteeKeys { keys })
        }
    }

    /// How the sessions were told to follow a list.
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Reconciled {
        WithoutSealed(Vec<BoardName>),
        WithSealed(Vec<BoardName>, Vec<BoardName>),
    }

    #[derive(Default)]
    struct FakeSessions {
        keyring: KeyRing,
        /// The halts the platform has not recorded.
        reports: Vec<TrusteeReport>,
        reconciled: Vec<Reconciled>,
        advanced: usize,
        /// The sessions a test opened, by board, with the identity each takes
        /// part with.
        open: BTreeMap<BoardName, TrusteePublicKeys>,
        /// The boards of the sessions open when the sessions last advanced.
        open_when_advanced: Vec<BoardName>,
    }

    fn names(list: &[TrusteeBoard]) -> Vec<BoardName> {
        list.iter().map(|board| board.name.clone()).collect()
    }

    #[async_trait(?Send)]
    impl SealedSessions for FakeSessions {
        fn pending_reports(&self) -> Vec<TrusteeReport> {
            self.reports.clone()
        }

        fn settle(&mut self, board: &BoardName) {
            self.reports.retain(|report| report.board != *board);
        }

        fn keyring_mut(&mut self) -> &mut KeyRing {
            &mut self.keyring
        }

        fn close_unheld(&mut self) {
            let keyring = &self.keyring;
            self.open.retain(|_, identity| {
                keyring.by_public_keys(identity).is_some()
            });
        }

        async fn reconcile(&mut self, list: &[TrusteeBoard]) {
            self.reconciled.push(Reconciled::WithoutSealed(names(list)));
        }

        async fn reconcile_sealed(
            &mut self,
            list: &[TrusteeBoard],
            sealed: &[BoardName],
        ) {
            self.reconciled
                .push(Reconciled::WithSealed(names(list), sealed.to_vec()));
        }

        async fn advance(&mut self) {
            self.advanced += 1;
            self.open_when_advanced = self.open.keys().cloned().collect();
        }
    }

    fn board(name: &str) -> BoardName {
        BoardName::parse(name).unwrap()
    }

    /// A runner whose identity is registered.
    fn registered(sessions: &mut FakeSessions) -> SealedRunner {
        let mut runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, &mut sessions.keyring)
                .unwrap();
        runner.registration = RegistrationState::Registered;
        runner
    }

    fn request(
        keys: &TrusteePublicKeys,
        tally_session_id: Option<&str>,
    ) -> CustodyRequest {
        CustodyRequest {
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            tally_session_id: tally_session_id.map(str::to_string),
            trustee_name: NAME.into(),
            signing_public_key: keys.signing_public_key.clone(),
            share_encryption_public_key: keys
                .share_encryption_public_key
                .clone(),
        }
    }

    fn sealed_file() -> SealedTrusteeKeys {
        SealedTrusteeKeys {
            format: SEALED_TRUSTEE_KEYS_FORMAT.into(),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            trustee: NAME.into(),
            keys_ceremony_id: "ceremony".into(),
            key_id: "trustee-keys/tenant/trustee1".into(),
            key_version: 1,
            sealed_at: "2026-11-28T10:00:00Z".into(),
            sealed: "AAECAwQFBgcICQoLDA0ODw==".into(),
        }
    }

    fn authorization(purpose: TrusteeKeysPurpose) -> MemberAuthorization {
        MemberAuthorization {
            token: MEMBER_TOKEN.into(),
            member: "member-1".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            purpose,
        }
    }

    fn tally_purpose() -> TrusteeKeysPurpose {
        TrusteeKeysPurpose::Tally {
            tally_session_id: "tally".into(),
        }
    }

    fn seal_action(id: &str, request: CustodyRequest) -> TrusteeAction {
        TrusteeAction {
            id: id.into(),
            action: TrusteeActionKind::SealTrusteeKeys { request },
        }
    }

    fn open_action(
        id: &str,
        request: CustodyRequest,
        file: SealedTrusteeKeys,
        purpose: TrusteeKeysPurpose,
        board: Option<&str>,
    ) -> TrusteeAction {
        TrusteeAction {
            id: id.into(),
            action: TrusteeActionKind::OpenTrusteeKeys {
                request,
                file,
                authorization: authorization(purpose),
                board: board.map(self::board),
            },
        }
    }

    /// An open for a custody check of the keys of `secrets`.
    fn check_action(id: &str, secrets: &TrusteeSecrets) -> TrusteeAction {
        open_action(
            id,
            request(&secrets.public_keys().unwrap(), None),
            sealed_file(),
            TrusteeKeysPurpose::Check {},
            None,
        )
    }

    /// The keys of `secrets` as the HSM service opens them.
    fn opened_keys(secrets: &TrusteeSecrets) -> String {
        let sealable = secrets.to_sealable().unwrap();
        TrusteeKeysSeal::new(String::new(), String::new(), sealable.as_bytes())
            .keys
            .clone()
    }

    /// The platform's answer to the updates query.
    fn updates(
        boards: &[(&str, Option<&str>)],
        actions: Vec<TrusteeAction>,
        sealed: Option<&[&str]>,
    ) -> String {
        let boards: Vec<TrusteeBoard> = boards
            .iter()
            .map(|(name, parent)| TrusteeBoard::of(name, *parent).unwrap())
            .collect();
        let mut updates = json!({"boards": boards, "actions": actions});
        if let Some(sealed) = sealed {
            updates["sealed_boards"] = json!(sealed);
        }
        json!({"data": {"trustee_event_updates": updates}}).to_string()
    }

    fn registration(status: &str) -> String {
        json!({"data": {"register_trustee_keys": {"status": status}}})
            .to_string()
    }

    fn result(call: &Request) -> Value {
        graphql_body(call)["variables"]["result"].clone()
    }

    fn failure(code: TrusteeActionFailure, detail: &str) -> HsmFailure {
        HsmFailure {
            code,
            detail: detail.into(),
        }
    }

    async fn cycle(
        client: &mut PlatformClient,
        sessions: &mut FakeSessions,
        hsm: &FakeHsm,
        runner: &mut SealedRunner,
    ) {
        cycle_at(client, sessions, hsm, runner, NOW).await;
    }

    /// A cycle whose time is `now` throughout.
    async fn cycle_at<S: SealedSessions>(
        client: &mut PlatformClient,
        sessions: &mut S,
        hsm: &FakeHsm,
        runner: &mut SealedRunner,
        now: u64,
    ) {
        poll_once_sealed(client, sessions, hsm, runner, &|| now).await;
    }

    #[tokio::test]
    async fn a_seal_answers_with_the_services_file_and_a_new_identity_follows()
    {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = runner.current.clone();
        let answer = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&sealed, None))],
            Some(&[]),
        );
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);
        let hsm = FakeHsm::sealing(Ok(sealed_file()));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 3);
        let result = result(&calls[2]);
        assert_eq!(result["id"], "seal");
        assert_eq!(result["status"], "SEALED");
        let file: SealedTrusteeKeys = serde_json::from_str(
            result["sealed_trustee_keys_json"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(file, sealed_file());
        // One seal, of the keys file of the identity the request names.
        let secrets = sessions.keyring.by_public_keys(&sealed).unwrap();
        assert_eq!(
            *hsm.seals.borrow(),
            vec![(
                "event".to_string(),
                "ceremony".to_string(),
                opened_keys(secrets)
            )]
        );
        // A new identity is to be registered; the sealed one is still held.
        assert_ne!(runner.current, sealed);
        assert_eq!(runner.registration, RegistrationState::Pending);
        assert!(sessions.keyring.by_public_keys(&runner.current).is_some());
        assert_eq!(
            sessions.reconciled,
            vec![Reconciled::WithSealed(vec![board(DKG)], Vec::new())]
        );
        assert_eq!(sessions.advanced, 1);
    }

    #[tokio::test]
    async fn a_seal_of_keys_the_runner_does_not_hold_is_not_answered() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let other = TrusteeSecrets::generate().public_keys().unwrap();
        let mut another_trustee = request(&runner.current, None);
        another_trustee.trustee_name = "trustee2".into();
        let answer = updates(
            &[],
            vec![
                seal_action("other-keys", request(&other, None)),
                seal_action("other-trustee", another_trustee),
            ],
            Some(&[]),
        );
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, &answer)]);
        let hsm = FakeHsm::default();

        for _ in 0..2 {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        }

        assert_eq!(server.join().unwrap().len(), 3, "no result was sent");
        assert!(hsm.seals.borrow().is_empty());
    }

    #[tokio::test]
    async fn an_open_for_a_check_attests_and_forgets_the_keys() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let answer =
            updates(&[], vec![check_action("check", &sealed)], Some(&[]));
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let result = result(&server.join().unwrap()[2]);
        assert_eq!(result["status"], "READY");
        assert!(request(&keys, None)
            .verifies(result["custody_proof_json"].as_str().unwrap())
            .unwrap());
        assert_eq!(*hsm.opens.borrow(), vec![MEMBER_TOKEN.to_string()]);
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(runner.held.is_empty());
    }

    #[tokio::test]
    async fn an_open_for_a_tally_holds_the_keys_while_its_session_is_listed_or_until_the_hold_ends(
    ) {
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let open = || {
            open_action(
                "tally",
                request(&keys, Some("tally")),
                sealed_file(),
                tally_purpose(),
                Some(TALLY),
            )
        };
        let listed = [(DKG, None), (TALLY, Some(DKG))];

        // Another batch's board of the session keeps the hold after the
        // first leaves the list; another session's board does not.
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let first = updates(&listed, vec![open()], Some(&[DKG]));
        let next_batch = updates(
            &[(DKG, None), (TALLY_NEXT_BATCH, Some(DKG))],
            Vec::new(),
            Some(&[DKG]),
        );
        let other_session = updates(
            &[(DKG, None), (OTHER_TALLY, Some(DKG))],
            Vec::new(),
            Some(&[DKG]),
        );
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (200, &next_batch),
            (200, &other_session),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert!(sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_some());
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert!(sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_some());
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(runner.held.is_empty());
        let calls = server.join().unwrap();
        let result = result(&calls[2]);
        assert_eq!(result["status"], "READY");
        assert!(request(&keys, Some("tally"))
            .verifies(result["custody_proof_json"].as_str().unwrap())
            .unwrap());
        assert_eq!(hsm.opens.borrow().len(), 1);

        // The hold ends while the board is still listed.
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let first = updates(&listed, vec![open()], Some(&[DKG]));
        let later = updates(&listed, Vec::new(), Some(&[DKG]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (200, &later),
            (200, &later),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        let almost = NOW + MAX_HOLD.as_secs() - 1;
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, almost).await;
        assert!(sessions.keyring.holds(&board(TALLY)));
        let due = NOW + MAX_HOLD.as_secs();
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, due).await;
        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(runner.held.is_empty());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn an_open_whose_request_file_or_authorization_disagree_is_refused_without_calling_the_service(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let keys = TrusteeSecrets::generate().public_keys().unwrap();
        let check = || request(&keys, None);
        let tally = || request(&keys, Some("tally"));
        let file = |change: fn(&mut SealedTrusteeKeys)| {
            let mut file = sealed_file();
            change(&mut file);
            file
        };
        let mut another_event = open_action(
            "another-event",
            check(),
            sealed_file(),
            TrusteeKeysPurpose::Check {},
            None,
        );
        if let TrusteeActionKind::OpenTrusteeKeys { authorization, .. } =
            &mut another_event.action
        {
            authorization.election_event_id = "another-event".into();
        }
        let mut another_trustee = check();
        another_trustee.trustee_name = "trustee2".into();
        let cases = [
            (another_event, "FILE_REFUSED"),
            (
                open_action(
                    "file-of-another-event",
                    check(),
                    file(|file| {
                        file.election_event_id = "another-event".into()
                    }),
                    TrusteeKeysPurpose::Check {},
                    None,
                ),
                "FILE_REFUSED",
            ),
            (
                open_action(
                    "file-of-another-ceremony",
                    check(),
                    file(|file| file.keys_ceremony_id = "another".into()),
                    TrusteeKeysPurpose::Check {},
                    None,
                ),
                "FILE_REFUSED",
            ),
            (
                open_action(
                    "not-a-sealed-file",
                    check(),
                    file(|file| file.format = "another-format".into()),
                    TrusteeKeysPurpose::Check {},
                    None,
                ),
                "FILE_DAMAGED",
            ),
            (
                open_action(
                    "another-trustee",
                    another_trustee,
                    sealed_file(),
                    TrusteeKeysPurpose::Check {},
                    None,
                ),
                "FILE_REFUSED",
            ),
            (
                open_action(
                    "check-of-a-tally",
                    tally(),
                    sealed_file(),
                    TrusteeKeysPurpose::Check {},
                    None,
                ),
                "FILE_REFUSED",
            ),
            (
                open_action(
                    "tally-without-board",
                    tally(),
                    sealed_file(),
                    tally_purpose(),
                    None,
                ),
                "FILE_REFUSED",
            ),
            (
                open_action(
                    "another-tally",
                    request(&keys, Some("another-tally")),
                    sealed_file(),
                    tally_purpose(),
                    Some(TALLY),
                ),
                "FILE_REFUSED",
            ),
        ];
        let expected: Vec<(String, &str)> = cases
            .iter()
            .map(|(action, code)| (action.id.clone(), *code))
            .collect();
        let answer = updates(
            &[],
            cases.into_iter().map(|(action, _)| action).collect(),
            Some(&[]),
        );
        let mut answers = vec![(200, TOKEN), (200, answer.as_str())];
        answers.extend(expected.iter().map(|_| (200, ACKNOWLEDGED)));
        let (mut client, server) = platform(answers);
        let hsm = FakeHsm::default();

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        for ((id, code), call) in expected.iter().zip(&calls[2..]) {
            let result = result(call);
            assert_eq!(result["id"], *id);
            assert_eq!(result["status"], "FAILED", "{id}");
            assert_eq!(result["code"], *code, "{id}");
        }
        assert!(hsm.opens.borrow().is_empty());
    }

    #[tokio::test]
    async fn the_services_refusals_and_unusable_keys_map_to_failure_codes() {
        let sealed = TrusteeSecrets::generate();
        let not_a_keys_file = {
            let seal = TrusteeKeysSeal::new(
                String::new(),
                String::new(),
                b"not = \"a keys file\"",
            );
            seal.keys.clone()
        };
        let cases = [
            (
                Err(failure(
                    TrusteeActionFailure::SignInAgain,
                    "The HSM service answered 401 (step_up): sign in again",
                )),
                "SIGN_IN_AGAIN",
            ),
            (
                Err(failure(
                    TrusteeActionFailure::HsmUnavailable,
                    "The HSM service could not be reached",
                )),
                "HSM_UNAVAILABLE",
            ),
            (Ok(opened_keys(&TrusteeSecrets::generate())), "FILE_REFUSED"),
            (Ok("not base64!".to_string()), "HSM_UNAVAILABLE"),
            (Ok(not_a_keys_file), "FILE_DAMAGED"),
        ];
        for (opened, code) in cases {
            let mut sessions = FakeSessions::default();
            let mut runner = registered(&mut sessions);
            let answer =
                updates(&[], vec![check_action("check", &sealed)], Some(&[]));
            let (mut client, server) = platform(vec![
                (200, TOKEN),
                (200, &answer),
                (200, ACKNOWLEDGED),
            ]);
            let hsm = FakeHsm::opening(opened.clone());
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
            let result = result(&server.join().unwrap()[2]);
            assert_eq!(result["status"], "FAILED", "{code}");
            assert_eq!(result["code"], code);
            if let Err(failure) = opened {
                assert_eq!(result["detail"], failure.detail);
            }
            assert_eq!(hsm.opens.borrow().len(), 1);
            assert!(sessions
                .keyring
                .by_public_keys(&sealed.public_keys().unwrap())
                .is_none());
        }

        // A seal the service refuses fails with its code, and nothing rotates.
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let current = runner.current.clone();
        let answer = updates(
            &[],
            vec![seal_action("seal", request(&current, None))],
            Some(&[]),
        );
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);
        let hsm = FakeHsm::sealing(Err(failure(
            TrusteeActionFailure::HsmUnavailable,
            "The HSM service answered 503 (device): busy",
        )));
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        let result = result(&server.join().unwrap()[2]);
        assert_eq!(result["status"], "FAILED");
        assert_eq!(result["code"], "HSM_UNAVAILABLE");
        assert_eq!(runner.current, current);
        assert_eq!(runner.registration, RegistrationState::Registered);
    }

    #[tokio::test]
    async fn a_failed_seal_is_attempted_again_after_a_minute_and_a_success_then_rotates(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let current = runner.current.clone();
        let answer = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&current, None))],
            Some(&[]),
        );
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            // It fails.
            (200, &answer),
            (200, ACKNOWLEDGED),
            // Within the minute: not attempted.
            (200, &answer),
            // After it: attempted again, and sealed.
            (200, &answer),
            (200, ACKNOWLEDGED),
            // Sealed for good: the new identity registers, no more seals.
            (200, &taken),
            (200, &answer),
        ]);
        let hsm = FakeHsm::sealing(Err(failure(
            TrusteeActionFailure::HsmUnavailable,
            "The HSM service answered 503 (device): busy",
        )));
        let retry = SEAL_RETRY_PAUSE.as_secs();

        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        assert_eq!(hsm.seals.borrow().len(), 1);
        assert_eq!(runner.current, current);
        cycle_at(
            &mut client,
            &mut sessions,
            &hsm,
            &mut runner,
            NOW + retry - 1,
        )
        .await;
        assert_eq!(hsm.seals.borrow().len(), 1, "not within the minute");
        *hsm.sealed.borrow_mut() = Some(Ok(sealed_file()));
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW + retry)
            .await;
        assert_eq!(hsm.seals.borrow().len(), 2, "attempted again");
        // The success rotates the identity as a first success does.
        assert_ne!(runner.current, current);
        assert_eq!(runner.registration, RegistrationState::Pending);
        assert!(sessions.keyring.by_public_keys(&current).is_some());
        assert!(sessions.keyring.by_public_keys(&runner.current).is_some());
        cycle_at(
            &mut client,
            &mut sessions,
            &hsm,
            &mut runner,
            NOW + 10 * retry,
        )
        .await;
        assert_eq!(hsm.seals.borrow().len(), 2, "sealed for good");

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 8);
        assert_eq!(result(&calls[2])["status"], "FAILED");
        assert_eq!(result(&calls[2])["code"], "HSM_UNAVAILABLE");
        assert_eq!(result(&calls[5])["status"], "SEALED");
        assert_eq!(runner.registration, RegistrationState::Registered);
    }

    #[tokio::test]
    async fn a_failed_open_is_not_attempted_again_whatever_the_time() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let answer =
            updates(&[], vec![check_action("check", &sealed)], Some(&[]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &answer),
            (200, ACKNOWLEDGED),
            (200, &answer),
            (200, &answer),
        ]);
        let hsm = FakeHsm::opening(Err(failure(
            TrusteeActionFailure::HsmUnavailable,
            "The HSM service could not be reached",
        )));

        for now in [NOW, NOW + SEAL_RETRY_PAUSE.as_secs(), NOW + 86_400] {
            cycle_at(&mut client, &mut sessions, &hsm, &mut runner, now).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 5, "the failed open is answered once");
        assert_eq!(result(&calls[2])["code"], "HSM_UNAVAILABLE");
        assert_eq!(hsm.opens.borrow().len(), 1, "one open per action");
    }

    #[tokio::test]
    async fn an_unacknowledged_answer_is_sent_again_without_a_second_call() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let answer =
            updates(&[], vec![check_action("check", &sealed)], Some(&[]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &answer),
            (503, "temporarily unavailable"),
            (200, &answer),
            (200, ACKNOWLEDGED),
            (200, &answer),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));

        for _ in 0..3 {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(
            calls.len(),
            6,
            "an acknowledged action is not answered again"
        );
        assert_eq!(result(&calls[2]), result(&calls[4]));
        assert_eq!(result(&calls[4])["status"], "READY");
        assert_eq!(hsm.opens.borrow().len(), 1, "one open per action");
    }

    #[tokio::test]
    async fn a_custody_proof_request_fails_as_keys_not_held() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let custody = TrusteeAction {
            id: "custody".into(),
            action: TrusteeActionKind::CreateCustodyProof {
                request: request(&runner.current, None),
            },
        };
        let answer = updates(&[], vec![custody], Some(&[]));
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);

        cycle(&mut client, &mut sessions, &FakeHsm::default(), &mut runner)
            .await;

        let result = result(&server.join().unwrap()[2]);
        assert_eq!(result["status"], "FAILED");
        assert_eq!(result["code"], "KEYS_NOT_HELD");
    }

    #[tokio::test]
    async fn rotation_registers_the_new_identity_before_dropping_the_old_one_and_waits_for_unsealed_ceremonies(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let old = runner.current.clone();
        let sealing = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&old, None))],
            Some(&[]),
        );
        let one_sealed = updates(&[(DKG, None)], Vec::new(), Some(&[DKG]));
        let other_unsealed = updates(
            &[(DKG, None), (OTHER_DKG, None)],
            Vec::new(),
            Some(&[DKG]),
        );
        let without_sealed =
            updates(&[(DKG, None), (OTHER_DKG, None)], Vec::new(), None);
        let all_sealed = updates(
            &[(DKG, None), (OTHER_DKG, None)],
            Vec::new(),
            Some(&[DKG, OTHER_DKG]),
        );
        let in_use = registration("TRUSTEE_KEYS_IN_USE");
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            // The old identity's keys are sealed: a new identity follows.
            (200, TOKEN),
            (200, &sealing),
            (200, ACKNOWLEDGED),
            // Its registration waits: the old one is kept.
            (200, &in_use),
            (200, &one_sealed),
            // Registered, but another ceremony is not sealed yet.
            (200, &taken),
            (200, &other_unsealed),
            // An answer that doesn't know the sealed boards decides nothing.
            (200, &without_sealed),
            // Every listed DKG board is sealed.
            (200, &all_sealed),
        ]);
        let hsm = FakeHsm::sealing(Ok(sealed_file()));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        let new = runner.current.clone();
        assert_ne!(new, old);
        sessions.open.insert(board(DKG), old.clone());
        for expected_old_held in [true, true, true, false] {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
            assert_eq!(
                sessions.keyring.by_public_keys(&old).is_some(),
                expected_old_held
            );
            assert!(sessions.keyring.by_public_keys(&new).is_some());
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 9);
        for index in [3, 5] {
            assert_eq!(
                graphql_body(&calls[index])["variables"]["registration"]
                    ["signing_public_key"],
                new.signing_public_key
            );
        }
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert!(runner.retiring.is_empty());
        // The session over the dropped identity closed before the sessions
        // advanced.
        assert!(sessions.open_when_advanced.is_empty());
    }

    /// A seal whose acknowledgement was lost is settled once the platform
    /// stops listing it: the identity rotates, and the seal is neither sent
    /// again nor attempted again.
    #[tokio::test]
    async fn a_seal_whose_acknowledgement_was_lost_rotates_once_the_platform_stops_listing_it(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let old = runner.current.clone();
        let sealing = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&old, None))],
            Some(&[]),
        );
        let stored = updates(&[(DKG, None)], Vec::new(), Some(&[DKG]));
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &sealing),
            // The platform stores the sealed file, but its answer is lost.
            (503, "temporarily unavailable"),
            (200, &stored),
            (200, &taken),
            (200, &sealing),
        ]);
        let hsm = FakeHsm::sealing(Ok(sealed_file()));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert_eq!(runner.current, old, "not rotated before it is settled");
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        let new = runner.current.clone();
        assert_ne!(new, old);
        assert_eq!(runner.registration, RegistrationState::Pending);
        assert!(sessions.keyring.by_public_keys(&old).is_some());
        // Listed again, the settled seal is not answered again.
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 6, "the lost answer is not sent again");
        assert_eq!(
            graphql_body(&calls[4])["variables"]["registration"]
                ["signing_public_key"],
            new.signing_public_key
        );
        assert_eq!(hsm.seals.borrow().len(), 1, "one seal");
    }

    #[tokio::test]
    async fn a_registration_in_use_is_tried_again_each_cycle_while_the_cycle_goes_on(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, &mut sessions.keyring)
                .unwrap();
        let custody = TrusteeAction {
            id: "custody".into(),
            action: TrusteeActionKind::CreateCustodyProof {
                request: request(&runner.current, None),
            },
        };
        let with_action = updates(&[(DKG, None)], vec![custody], Some(&[]));
        let quiet = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let in_use = registration("TRUSTEE_KEYS_IN_USE");
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &in_use),
            (200, &with_action),
            (200, ACKNOWLEDGED),
            (200, &in_use),
            (200, &quiet),
            (200, &taken),
            (200, &quiet),
            (200, &quiet),
        ]);
        let hsm = FakeHsm::default();

        for _ in 0..4 {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 9);
        assert_eq!(result(&calls[3])["code"], "KEYS_NOT_HELD");
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert_eq!(sessions.advanced, 4);
    }

    /// A tenant reset may put older keys back in the trustee's row while
    /// this runner, already registered, holds newer ones: the runner
    /// registers its same current identity again once every
    /// `REGISTRATION_REFRESH_CYCLES` cycles, never a new one, and stays
    /// registered whatever the platform answers.
    #[tokio::test]
    async fn a_registered_runner_registers_the_same_identity_again_periodically(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let identity = runner.current.clone();
        runner.cycles_since_registration = REGISTRATION_REFRESH_CYCLES - 2;
        let quiet = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let taken = registration("REGISTERED");
        let in_use = registration("TRUSTEE_KEYS_IN_USE");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            // Not due yet.
            (200, &quiet),
            // Due: the same keys again, then the cycle goes on.
            (200, &taken),
            (200, &quiet),
            // Not due again until a full round has passed.
            (200, &quiet),
            // Due again: a refusal keeps the identity registered.
            (200, &in_use),
            (200, &quiet),
            // And a failure too.
            (500, "the platform failed"),
            (200, &quiet),
        ]);
        let hsm = FakeHsm::default();

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        runner.cycles_since_registration = REGISTRATION_REFRESH_CYCLES - 1;
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        runner.cycles_since_registration = REGISTRATION_REFRESH_CYCLES - 1;
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 9);
        for call in [2, 5, 7] {
            let body = graphql_body(&calls[call]);
            assert!(
                body["query"]
                    .as_str()
                    .unwrap()
                    .contains("register_trustee_keys"),
                "{call}"
            );
            let registration = &body["variables"]["registration"];
            assert_eq!(
                registration["signing_public_key"],
                identity.signing_public_key.as_str()
            );
            assert_eq!(
                registration["share_encryption_public_key"],
                identity.share_encryption_public_key.as_str()
            );
            assert_eq!(registration["keys_custody"], "HSM_SEALED");
        }
        for call in [1, 3, 4, 6, 8] {
            assert!(graphql_body(&calls[call])["query"]
                .as_str()
                .unwrap()
                .contains("trustee_event_updates"));
        }
        assert_eq!(runner.current, identity);
        assert!(runner.retiring.is_empty());
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert_eq!(sessions.advanced, 5);
    }

    #[tokio::test]
    async fn only_an_answer_with_the_sealed_boards_reconciles_with_them() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let without = updates(&[(DKG, None)], Vec::new(), None);
        let with = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &without), (200, &with)]);

        for _ in 0..2 {
            cycle(&mut client, &mut sessions, &FakeHsm::default(), &mut runner)
                .await;
        }

        server.join().unwrap();
        assert_eq!(
            sessions.reconciled,
            vec![
                Reconciled::WithoutSealed(vec![board(DKG)]),
                Reconciled::WithSealed(vec![board(DKG)], Vec::new()),
            ]
        );
    }

    #[tokio::test]
    async fn a_halt_is_reported_until_the_platform_records_it() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        sessions.reports.push(TrusteeReport {
            board: board(DKG),
            kind: TrusteeReportKind::HALTED,
            detail: "rewritten board".into(),
        });
        let quiet = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            // The report fails: the cycle goes on.
            (500, "the platform failed"),
            (200, &quiet),
            // Reported again, and recorded.
            (200, REPORTED),
            (200, &quiet),
            // Nothing left to report.
            (200, &quiet),
        ]);
        let hsm = FakeHsm::default();

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert_eq!(sessions.reports.len(), 1, "not settled by a failure");
        for _ in 0..2 {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 6, "a recorded halt is not reported again");
        let report = graphql_body(&calls[1]);
        assert!(report["query"]
            .as_str()
            .unwrap()
            .contains("report_trustee_board"));
        assert_eq!(report["variables"]["report"]["board"], DKG);
        assert_eq!(report, graphql_body(&calls[3]));
        assert!(sessions.reports.is_empty());
        assert_eq!(sessions.advanced, 3);
    }

    #[tokio::test]
    async fn failed_updates_end_the_cycle_with_nothing_followed_or_advanced() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let quiet = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (503, "unavailable"),
            // The next cycle goes on.
            (200, &quiet),
        ]);
        let hsm = FakeHsm::default();

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        assert!(sessions.reconciled.is_empty());
        assert_eq!(sessions.advanced, 0);
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        assert_eq!(server.join().unwrap().len(), 3, "not registered again");
        assert_eq!(
            sessions.reconciled,
            vec![Reconciled::WithSealed(vec![board(DKG)], Vec::new())]
        );
        assert_eq!(sessions.advanced, 1);
    }

    #[tokio::test]
    async fn a_refused_or_failed_registration_is_tried_again_while_the_cycle_goes_on(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, &mut sessions.keyring)
                .unwrap();
        let quiet = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let refused = registration("TRUSTEE_NOT_FOUND");
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &refused),
            (200, &quiet),
            (503, "unavailable"),
            (200, &quiet),
            (200, &taken),
            (200, &quiet),
        ]);
        let hsm = FakeHsm::default();

        for expected in [
            RegistrationState::Pending,
            RegistrationState::Pending,
            RegistrationState::Registered,
        ] {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
            assert_eq!(runner.registration, expected);
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 7);
        for index in [1, 3, 5] {
            assert_eq!(
                graphql_body(&calls[index])["variables"]["registration"]
                    ["signing_public_key"],
                runner.current.signing_public_key
            );
        }
        assert_eq!(sessions.advanced, 3);
    }

    #[tokio::test]
    async fn an_action_of_a_kind_the_runner_does_not_know_is_not_answered() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let custody = TrusteeAction {
            id: "custody".into(),
            action: TrusteeActionKind::CreateCustodyProof {
                request: request(&runner.current, None),
            },
        };
        let mut answer: Value =
            serde_json::from_str(&updates(&[], vec![custody], Some(&[])))
                .unwrap();
        answer["data"]["trustee_event_updates"]["actions"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"id": "future", "kind": "FUTURE_ACTION"}));
        let answer = answer.to_string();
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &answer),
            (200, ACKNOWLEDGED),
            (200, &answer),
        ]);
        let hsm = FakeHsm::default();

        for _ in 0..2 {
            cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 4, "only the custody check is answered");
        assert_eq!(result(&calls[2])["id"], "custody");
        assert_eq!(sessions.advanced, 2);
    }

    #[tokio::test]
    async fn a_sealed_file_that_is_not_the_requests_fails_the_seal_and_keeps_the_identity(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let current = runner.current.clone();
        let answer = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&current, None))],
            Some(&[]),
        );
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);
        let mut another_ceremonys = sealed_file();
        another_ceremonys.keys_ceremony_id = "another-ceremony".into();
        let hsm = FakeHsm::sealing(Ok(another_ceremonys));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        let sent = result(&calls[2]);
        assert_eq!(sent["status"], "FAILED");
        assert_eq!(sent["code"], "HSM_UNAVAILABLE");
        assert!(
            sent["detail"]
                .as_str()
                .unwrap()
                .contains("not this request's"),
            "{sent}"
        );
        assert!(sent.get("sealed_trustee_keys_json").is_none());
        assert_eq!(runner.current, current, "no new identity follows");
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert_eq!(
            runner.seal_again.get("seal"),
            Some(&(NOW + SEAL_RETRY_PAUSE.as_secs()))
        );
    }

    /// Two keys ceremonies took the same identity: once the first seal has
    /// rotated it, the second seals the earlier identity's keys and rotates
    /// nothing.
    #[tokio::test]
    async fn a_seal_of_an_earlier_identitys_keys_rotates_nothing() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let earlier = runner.current.clone();
        let mut second = request(&earlier, None);
        second.keys_ceremony_id = "ceremony-2".into();
        let mut second_file = sealed_file();
        second_file.keys_ceremony_id = "ceremony-2".into();
        let listed = [(DKG, None), (OTHER_DKG, None)];
        let first = updates(
            &listed,
            vec![seal_action("seal-1", request(&earlier, None))],
            Some(&[]),
        );
        let both = updates(
            &listed,
            vec![
                seal_action("seal-1", request(&earlier, None)),
                seal_action("seal-2", second),
            ],
            Some(&[DKG]),
        );
        let taken = registration("REGISTERED");
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (200, &taken),
            (200, &both),
            (200, ACKNOWLEDGED),
        ]);
        let hsm = FakeHsm::sealing(Ok(sealed_file()));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
        let next = runner.current.clone();
        assert_ne!(next, earlier);
        *hsm.sealed.borrow_mut() = Some(Ok(second_file));
        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 6);
        assert_eq!(result(&calls[5])["id"], "seal-2");
        assert_eq!(result(&calls[5])["status"], "SEALED");
        assert_eq!(hsm.seals.borrow().len(), 2);
        assert_eq!(runner.current, next);
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert_eq!(runner.retiring, vec![earlier.clone()]);
        assert!(sessions.keyring.by_public_keys(&earlier).is_some());
    }

    #[tokio::test]
    async fn keys_opened_for_a_board_not_listed_yet_are_held_until_the_hold_ends(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let open = open_action(
            "tally",
            request(&keys, Some("tally")),
            sealed_file(),
            tally_purpose(),
            Some(TALLY),
        );
        let first = updates(&[(DKG, None)], vec![open], Some(&[DKG]));
        let later = updates(&[(DKG, None)], Vec::new(), Some(&[DKG]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (200, &later),
            (200, &later),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
        let due = NOW + MAX_HOLD.as_secs();

        for now in [NOW, due - 1] {
            cycle_at(&mut client, &mut sessions, &hsm, &mut runner, now).await;
            assert!(sessions.keyring.holds(&board(TALLY)));
            assert_eq!(runner.held.get(&board(TALLY)), Some(&false));
        }
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, due).await;

        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(runner.held.is_empty());
        server.join().unwrap();
    }

    /// A hold that is due while the platform cannot be reached: the cycle
    /// whose update fails still drops the opened keys from the ring and
    /// closes the sessions over them, and leaves the rest as it is.
    #[tokio::test]
    async fn a_cycle_whose_update_fails_still_ends_the_holds_that_are_due() {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let open = open_action(
            "tally",
            request(&keys, Some("tally")),
            sealed_file(),
            tally_purpose(),
            Some(TALLY),
        );
        let first = updates(
            &[(DKG, None), (OTHER_DKG, None), (TALLY, Some(DKG))],
            vec![open],
            Some(&[DKG]),
        );
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (503, "unavailable"),
            (503, "unavailable"),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
        let due = NOW + MAX_HOLD.as_secs();

        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        sessions.open.insert(board(TALLY), keys.clone());
        sessions
            .open
            .insert(board(OTHER_DKG), runner.current.clone());
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, due - 1).await;
        assert!(sessions.keyring.holds(&board(TALLY)));
        assert_eq!(sessions.open.len(), 2);
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, due).await;

        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(runner.held.is_empty());
        assert_eq!(
            sessions.open,
            BTreeMap::from([(board(OTHER_DKG), runner.current.clone())])
        );
        assert!(sessions.keyring.by_public_keys(&runner.current).is_some());
        assert_eq!(sessions.reconciled.len(), 1);
        assert_eq!(sessions.advanced, 1);
        assert_eq!(server.join().unwrap().len(), 5);
    }

    /// A clock the test and the fake platform move, and the cycle reads.
    fn shared_clock(start: u64) -> Arc<AtomicU64> {
        Arc::new(AtomicU64::new(start))
    }

    /// The pause before a failed seal is attempted again starts when the
    /// platform acknowledges the failure, not when the cycle began.
    #[tokio::test]
    async fn a_failed_seals_pause_starts_when_the_platform_acknowledges_the_failure(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let current = runner.current.clone();
        let answer = updates(
            &[(DKG, None)],
            vec![seal_action("seal", request(&current, None))],
            Some(&[]),
        );
        let acknowledged_at = NOW + 30;
        let clock = shared_clock(NOW);
        let moved = Arc::clone(&clock);
        let (mut client, server) = platform_with(
            vec![
                (200, TOKEN),
                (200, &answer),
                (200, ACKNOWLEDGED),
                (200, &answer),
            ],
            // The failed result is acknowledged 30 seconds into the cycle.
            move |request| {
                if request == 2 {
                    moved.store(acknowledged_at, Ordering::SeqCst);
                }
            },
        );
        let hsm = FakeHsm::sealing(Err(failure(
            TrusteeActionFailure::HsmUnavailable,
            "The HSM service answered 503 (device): busy",
        )));
        let now = || clock.load(Ordering::SeqCst);
        let retry = SEAL_RETRY_PAUSE.as_secs();

        poll_once_sealed(&mut client, &mut sessions, &hsm, &mut runner, &now)
            .await;
        assert_eq!(
            runner.seal_again.get("seal"),
            Some(&(acknowledged_at + retry))
        );
        clock.store(NOW + retry, Ordering::SeqCst);
        poll_once_sealed(&mut client, &mut sessions, &hsm, &mut runner, &now)
            .await;

        assert_eq!(
            hsm.seals.borrow().len(),
            1,
            "not attempted again within a minute of the acknowledgement"
        );
        assert_eq!(server.join().unwrap().len(), 4);
    }

    /// A hold whose deadline passes while the update is on its way ends in
    /// that cycle, whether the update fails or answers.
    #[tokio::test]
    async fn a_hold_due_by_the_time_the_update_returns_ends_in_that_cycle() {
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let listed = [(DKG, None), (TALLY, Some(DKG))];
        let first = updates(
            &listed,
            vec![open_action(
                "tally",
                request(&keys, Some("tally")),
                sealed_file(),
                tally_purpose(),
                Some(TALLY),
            )],
            Some(&[DKG]),
        );
        let later = updates(&listed, Vec::new(), Some(&[DKG]));
        let due = NOW + MAX_HOLD.as_secs();
        for (case, update) in
            [("fails", (503, "unavailable")), ("answers", (200, &*later))]
        {
            let mut sessions = FakeSessions::default();
            let mut runner = registered(&mut sessions);
            let clock = shared_clock(NOW);
            let moved = Arc::clone(&clock);
            let (mut client, server) = platform_with(
                vec![(200, TOKEN), (200, &first), (200, ACKNOWLEDGED), update],
                // The second cycle's update returns once the hold is due.
                move |request| {
                    if request == 3 {
                        moved.store(due, Ordering::SeqCst);
                    }
                },
            );
            let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
            let now = || clock.load(Ordering::SeqCst);

            poll_once_sealed(
                &mut client,
                &mut sessions,
                &hsm,
                &mut runner,
                &now,
            )
            .await;
            sessions.open.insert(board(TALLY), keys.clone());
            clock.store(due - 1, Ordering::SeqCst);
            poll_once_sealed(
                &mut client,
                &mut sessions,
                &hsm,
                &mut runner,
                &now,
            )
            .await;

            assert!(!sessions.keyring.holds(&board(TALLY)), "{case}");
            assert!(sessions.keyring.by_public_keys(&keys).is_none(), "{case}");
            assert!(runner.held.is_empty(), "{case}");
            assert!(sessions.open.is_empty(), "{case}");
            assert_eq!(server.join().unwrap().len(), 4, "{case}");
        }
    }

    /// A hold that ends in a cycle whose update answers closes the session
    /// over its keys before the sessions advance; a session over keys still
    /// held stays.
    #[tokio::test]
    async fn a_session_over_keys_whose_hold_ended_closes_before_the_sessions_advance(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let sealed = TrusteeSecrets::generate();
        let keys = sealed.public_keys().unwrap();
        let listed = [(DKG, None), (OTHER_DKG, None), (TALLY, Some(DKG))];
        let first = updates(
            &listed,
            vec![open_action(
                "tally",
                request(&keys, Some("tally")),
                sealed_file(),
                tally_purpose(),
                Some(TALLY),
            )],
            Some(&[DKG]),
        );
        let later = updates(&listed, Vec::new(), Some(&[DKG]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &first),
            (200, ACKNOWLEDGED),
            (200, &later),
        ]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&sealed)));
        let due = NOW + MAX_HOLD.as_secs();

        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        sessions.open.insert(board(TALLY), keys.clone());
        sessions
            .open
            .insert(board(OTHER_DKG), runner.current.clone());
        cycle_at(&mut client, &mut sessions, &hsm, &mut runner, due).await;

        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert_eq!(sessions.open_when_advanced, vec![board(OTHER_DKG)]);
        assert_eq!(sessions.advanced, 2);
        server.join().unwrap();
    }

    /// The ring keeps one identity per signing key: opened keys that pair
    /// the runner's signing key with another share key are not held.
    #[tokio::test]
    async fn opened_keys_that_pair_the_runners_signing_key_with_another_share_key_are_not_held(
    ) {
        let mut sessions = FakeSessions::default();
        let mut runner = registered(&mut sessions);
        let own = sessions
            .keyring
            .by_public_keys(&runner.current)
            .unwrap()
            .to_toml()
            .unwrap();
        let other = TrusteeSecrets::generate().to_toml().unwrap();
        let mixed = TrusteeSecrets::parse(&format!(
            "{}\n{}\n",
            own.lines().next().unwrap(),
            other.lines().nth(1).unwrap()
        ))
        .unwrap();
        let keys = mixed.public_keys().unwrap();
        assert_eq!(keys.signing_public_key, runner.current.signing_public_key);
        let answer = updates(
            &[(DKG, None), (TALLY, Some(DKG))],
            vec![open_action(
                "tally",
                request(&keys, Some("tally")),
                sealed_file(),
                tally_purpose(),
                Some(TALLY),
            )],
            Some(&[DKG]),
        );
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &answer), (200, ACKNOWLEDGED)]);
        let hsm = FakeHsm::opening(Ok(opened_keys(&mixed)));

        cycle(&mut client, &mut sessions, &hsm, &mut runner).await;

        let result = result(&server.join().unwrap()[2]);
        assert_eq!(result["status"], "FAILED");
        assert!(
            result["detail"]
                .as_str()
                .unwrap()
                .contains("another identity with this signing key"),
            "{result}"
        );
        assert!(result.get("custody_proof_json").is_none());
        assert!(!sessions.keyring.holds(&board(TALLY)));
        assert!(sessions.keyring.by_public_keys(&keys).is_none());
        assert!(sessions.keyring.by_public_keys(&runner.current).is_some());
        assert!(runner.held.is_empty());
    }

    /// The sessions a runner really drives, with their stores in `directory`.
    fn own_sessions(directory: &tempfile::TempDir) -> SessionSet<B4Boards> {
        SessionSet::with_keyring(
            NAME.into(),
            KeyRing::default(),
            B4Boards::new(
                "http://127.0.0.1:1".into(),
                SessionStores::new(directory.path().to_path_buf()).unwrap(),
            ),
        )
    }

    #[tokio::test]
    async fn the_cycle_drives_the_runners_own_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let mut sessions = own_sessions(&directory);
        let mut runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, sessions.keyring_mut())
                .unwrap();
        let taken = registration("REGISTERED");
        let with = updates(&[], Vec::new(), Some(&[]));
        let without = updates(&[], Vec::new(), None);
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &taken),
            (200, &with),
            (200, &without),
        ]);
        let hsm = FakeHsm::default();

        for _ in 0..2 {
            cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        }

        assert_eq!(server.join().unwrap().len(), 4);
        assert_eq!(runner.registration, RegistrationState::Registered);
        assert!(sessions
            .keyring_mut()
            .by_public_keys(&runner.current)
            .is_some());
        assert!(sessions.pending_reports().is_empty());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    /// The runner's own sessions: a board that halts is reported on each
    /// cycle, whether or not the answer has the sealed boards, until the
    /// platform records it.
    #[tokio::test]
    async fn the_runners_own_sessions_report_a_halt_on_each_cycle_until_the_platform_records_it(
    ) {
        let directory = tempfile::tempdir().unwrap();
        // A store that cannot be opened halts its board.
        std::fs::create_dir(directory.path().join(format!("{DKG}.sqlite")))
            .unwrap();
        let mut sessions = own_sessions(&directory);
        let mut runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, sessions.keyring_mut())
                .unwrap();
        runner.registration = RegistrationState::Registered;
        let listed = updates(&[(DKG, None)], Vec::new(), Some(&[]));
        let without_sealed = updates(&[(DKG, None)], Vec::new(), None);
        let ended = updates(&[], Vec::new(), Some(&[]));
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &listed),
            (500, "the platform failed"),
            (200, &without_sealed),
            (200, REPORTED),
            (200, &ended),
            (200, &ended),
        ]);
        let hsm = FakeHsm::default();

        for _ in 0..4 {
            cycle_at(&mut client, &mut sessions, &hsm, &mut runner, NOW).await;
        }

        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 7);
        let report = &graphql_body(&calls[2])["variables"]["report"];
        assert_eq!(report["board"], DKG);
        assert_eq!(report["kind"], "HALTED");
        let detail = report["detail"].as_str().unwrap();
        assert!(detail.contains("cannot be opened"), "{detail}");
        assert!(
            !detail.contains(directory.path().to_str().unwrap()),
            "{detail}"
        );
        assert_eq!(graphql_body(&calls[4])["variables"]["report"], *report);
        assert!(sessions.pending_reports().is_empty());
        assert!(sessions
            .keyring_mut()
            .by_public_keys(&runner.current)
            .is_some());
    }

    #[tokio::test]
    async fn the_loop_registers_and_asks_for_updates_before_its_first_pause() {
        let directory = tempfile::tempdir().unwrap();
        let mut sessions = own_sessions(&directory);
        let runner =
            SealedRunner::start(NAME.into(), MAX_HOLD, sessions.keyring_mut())
                .unwrap();
        let taken = registration("REGISTERED");
        let quiet = updates(&[], Vec::new(), Some(&[]));
        let (client, server) =
            platform(vec![(200, TOKEN), (200, &taken), (200, &quiet)]);
        let served =
            tokio::task::spawn_blocking(move || server.join().unwrap());

        let running = run_sealed(client, sessions, FakeHsm::default(), runner);
        tokio::pin!(running);
        let calls = tokio::select! {
            ended = &mut running => panic!("the loop ended: {ended:?}"),
            calls = served => calls.unwrap(),
        };
        // The rest of the first cycle; the pause after it is longer.
        let paused =
            tokio::time::timeout(Duration::from_millis(200), &mut running)
                .await;

        assert!(paused.is_err(), "the loop ended: {paused:?}");
        assert_eq!(calls.len(), 3);
        for (call, query) in
            [(1, "register_trustee_keys"), (2, "trustee_event_updates")]
        {
            assert!(graphql_body(&calls[call])["query"]
                .as_str()
                .unwrap()
                .contains(query));
        }
    }

    /// Everything the log is written to.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Runs `run` with a subscriber that writes every event and the fields of
    /// every new span, at every level, and returns its output and the log, as
    /// sequent-core's log tests capture it.
    async fn with_captured_logs<T>(
        run: impl std::future::Future<Output = T>,
    ) -> (T, String) {
        use tracing::instrument::WithSubscriber as _;

        // While one subscriber is alive, tracing asks only the thread that
        // reaches a log line first whether the line is logged, and remembers
        // the answer: another test's thread, which has no subscriber, answers
        // no for this test too. With a second subscriber alive, tracing asks
        // every subscriber instead, whichever thread comes first.
        let _second = tracing::Dispatch::new(
            tracing::subscriber::NoSubscriber::default(),
        );
        let logs = Captured::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)
            .with_writer(move || writer.clone())
            .finish();
        let output = run.with_subscriber(subscriber).await;
        let contents = logs.0.lock().unwrap().clone();
        (output, String::from_utf8_lossy(&contents).into_owned())
    }

    #[tokio::test]
    async fn no_log_line_result_or_error_holds_the_token_or_the_keys() {
        let sealed = TrusteeSecrets::generate();
        let keys_file = sealed.to_toml().unwrap();
        let opened = opened_keys(&sealed);
        let (sent, log) = with_captured_logs(every_kind_of_open(&sealed)).await;

        assert!(log.contains("Submitting trustee action result"), "{log}");
        let signing_key = keys_file
            .lines()
            .next()
            .and_then(|line| line.split('"').nth(1))
            .unwrap()
            .to_string();
        for text in std::iter::once(&log).chain(&sent) {
            for secret in [MEMBER_TOKEN, opened.as_str(), signing_key.as_str()]
            {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
        }
    }

    /// Opens of the keys of `sealed` for a check and a tally, answered with the
    /// keys, a refusal and another trustee's keys, each first result refused by
    /// the platform and sent again. The bodies sent to the platform.
    async fn every_kind_of_open(sealed: &TrusteeSecrets) -> Vec<String> {
        let opened = opened_keys(sealed);
        let mut sent = Vec::new();
        for answer in [
            Ok(opened.clone()),
            Err(failure(
                TrusteeActionFailure::SignInAgain,
                "The HSM service answered 401 (step_up): sign in again",
            )),
            Ok(opened_keys(&TrusteeSecrets::generate())),
        ] {
            let mut sessions = FakeSessions::default();
            let mut runner = registered(&mut sessions);
            let tally = open_action(
                "tally",
                request(&sealed.public_keys().unwrap(), Some("tally")),
                sealed_file(),
                tally_purpose(),
                Some(TALLY),
            );
            let answer_json = updates(
                &[(TALLY, Some(DKG))],
                vec![check_action("check", sealed), tally],
                None,
            );
            // The first result is refused, so it is logged and sent again.
            let (mut client, server) = platform(vec![
                (200, TOKEN),
                (200, &answer_json),
                (500, "the platform failed"),
                (200, ACKNOWLEDGED),
                (200, &answer_json),
                (200, ACKNOWLEDGED),
            ]);
            let hsm = FakeHsm::opening(answer);
            for _ in 0..2 {
                cycle(&mut client, &mut sessions, &hsm, &mut runner).await;
            }
            for call in server.join().unwrap().iter().skip(1) {
                sent.push(graphql_body(call).to_string());
            }
        }
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::tests::{graphql_body, platform, TOKEN};
    use protocol_board::trustee_sessions::{B4Boards, SessionStores};
    use protocol_board::CustodyRequest;
    use serde_json::json;

    const ACKNOWLEDGED: &str =
        r#"{"data":{"submit_trustee_action_result":{"accepted":true}}}"#;

    fn request(secrets: &TrusteeSecrets) -> CustodyRequest {
        let keys = secrets.public_keys().unwrap();
        CustodyRequest {
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            tally_session_id: Some("tally".into()),
            trustee_name: "trustee1".into(),
            signing_public_key: keys.signing_public_key,
            share_encryption_public_key: keys.share_encryption_public_key,
        }
    }

    fn updates(request: &CustodyRequest) -> String {
        json!({"data": {"trustee_event_updates": {
        "boards": [],
        "actions": [
            {"id": "future", "kind": "FUTURE_ACTION"},
            {"id": "custody", "kind": "CREATE_CUSTODY_PROOF", "request": request}
        ]
    }}}).to_string()
    }

    fn sessions(
        secrets: &TrusteeSecrets,
        directory: &tempfile::TempDir,
    ) -> SessionSet<B4Boards> {
        SessionSet::new(
            "trustee1".into(),
            secrets.clone(),
            B4Boards::new(
                "http://127.0.0.1:1".into(),
                SessionStores::new(directory.path().to_path_buf()).unwrap(),
            ),
        )
    }

    #[tokio::test]
    async fn polling_signs_the_scoped_request_and_skips_unknown_actions() {
        let secrets = TrusteeSecrets::generate();
        let request = request(&secrets);
        let response = updates(&request);
        let (mut client, server) =
            platform(vec![(200, TOKEN), (200, &response), (200, ACKNOWLEDGED)]);
        let directory = tempfile::tempdir().unwrap();
        let mut sessions = sessions(&secrets, &directory);
        poll_once(&mut client, &mut sessions, "trustee1", &secrets).await;
        let calls = server.join().unwrap();
        assert_eq!(calls.len(), 3, "Unknown actions must not submit a result");
        let result = &graphql_body(&calls[2])["variables"]["result"];
        assert_eq!(result["id"], "custody");
        assert_eq!(result["request"], serde_json::to_value(&request).unwrap());
        assert_eq!(result["status"], "READY");
        assert!(request
            .verifies(result["custody_proof_json"].as_str().unwrap())
            .unwrap());
        assert!(sessions.pending_reports().is_empty());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn polling_reports_wrong_trustees_and_mismatched_local_keys_without_a_proof(
    ) {
        let secrets = TrusteeSecrets::generate();
        let valid = request(&secrets);
        let other_keys = TrusteeSecrets::generate().public_keys().unwrap();
        for (field, value, detail) in [
            (
                "trustee_name",
                "another-trustee",
                "The request names another trustee",
            ),
            (
                "signing_public_key",
                other_keys.signing_public_key.as_str(),
                "local trustee keys do not match the custody request",
            ),
            (
                "share_encryption_public_key",
                other_keys.share_encryption_public_key.as_str(),
                "local trustee keys do not match the custody request",
            ),
        ] {
            let mut changed = serde_json::to_value(&valid).unwrap();
            changed[field] = json!(value);
            let request: CustodyRequest =
                serde_json::from_value(changed.clone()).unwrap();
            let response = updates(&request);
            let (mut client, server) = platform(vec![
                (200, TOKEN),
                (200, &response),
                (200, ACKNOWLEDGED),
            ]);
            let directory = tempfile::tempdir().unwrap();
            let mut sessions = sessions(&secrets, &directory);
            poll_once(&mut client, &mut sessions, "trustee1", &secrets).await;
            let calls = server.join().unwrap();
            assert_eq!(
                graphql_body(&calls[2])["variables"]["result"],
                json!({
                    "id": "custody", "request": changed, "status": "FAILED", "detail": detail
                })
            );
        }
    }

    #[tokio::test]
    async fn polling_resubmits_an_unacknowledged_action_on_the_next_cycle() {
        let secrets = TrusteeSecrets::generate();
        let request = request(&secrets);
        let response = updates(&request);
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, &response),
            (503, "temporarily unavailable"),
            (200, &response),
            (200, ACKNOWLEDGED),
        ]);
        let directory = tempfile::tempdir().unwrap();
        let mut sessions = sessions(&secrets, &directory);
        for _ in 0..2 {
            poll_once(&mut client, &mut sessions, "trustee1", &secrets).await;
        }
        let calls = server.join().unwrap();
        for index in [2, 4] {
            let result = &graphql_body(&calls[index])["variables"]["result"];
            assert_eq!(result["id"], "custody");
            assert_eq!(result["status"], "READY");
            assert!(request
                .verifies(result["custody_proof_json"].as_str().unwrap())
                .unwrap());
        }
    }

    #[tokio::test]
    async fn a_failed_update_does_not_submit_action_results() {
        let secrets = TrusteeSecrets::generate();
        let (mut client, server) =
            platform(vec![(200, TOKEN), (503, "unavailable")]);
        let directory = tempfile::tempdir().unwrap();
        let mut sessions = sessions(&secrets, &directory);
        poll_once(&mut client, &mut sessions, "trustee1", &secrets).await;
        assert_eq!(server.join().unwrap().len(), 2);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
