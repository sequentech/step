// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The durable queue against the migrated schema, with real signed requests.
//! Proof production must never advance the human ceremony approval.

#![recursion_limit = "256"]

#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use protocol_board::sealed_keys::{
    trustee_keys_key_id, SealedTrusteeKeys, TrusteeKeysPurpose, SEALED_TRUSTEE_KEYS_FORMAT,
};
use protocol_board::{
    generate_manager, BoardName, Committee, CustodyRequest, DkgBoard, RawTrusteeRecord,
    TrusteeActionFailure, TrusteeActionKind, TrusteeActionOutcome, TrusteeActionResult,
    TrusteeSecrets,
};
use sequent_core::services::jwt::{JwtClaims, StringOrVec};
use sequent_core::types::permissions::Permissions;
use sequent_core::types::trustee_keys::{
    TRUSTEE_KEYS_AUDIENCE, TRUSTEE_KEYS_CUSTODY_ANNOTATION, TRUSTEE_KEYS_PORTAL_CLIENT,
    TRUSTEE_SEALED_KEYS_MARKER_PREFIX,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::Once;
use uuid::Uuid;
use windmill::services::ceremonies::keys_ceremony::get_custody_request;
use windmill::services::trustee_registration::TrusteeKeysError;
use windmill::services::trustee_updates::{
    self, RetryPolicy, ServerCustodyInput, ServerCustodyReply, TrusteeRunnerRequired,
};

struct Fixture {
    tenant: Uuid,
    event: Uuid,
    keys: Uuid,
    trustee: Uuid,
    secrets: TrusteeSecrets,
    request: CustodyRequest,
    claims: JwtClaims,
}

/// The vault keeps the sealed files and the opens' tokens, encrypted with the
/// deployment's master secret.
fn master_secret() {
    static SET: Once = Once::new();
    SET.call_once(|| std::env::set_var("MASTER_SECRET", "5a".repeat(32)));
}

impl Fixture {
    async fn new(tx: &Transaction<'_>) -> Self {
        master_secret();
        let tenant = Uuid::new_v4();
        let event = Uuid::new_v4();
        let keys = Uuid::new_v4();
        let trustee = Uuid::new_v4();
        let peer = Uuid::new_v4();
        let secrets = TrusteeSecrets::generate();
        let public = secrets.public_keys().unwrap();
        let peer_public = TrusteeSecrets::generate().public_keys().unwrap();
        let committee = Committee::new(&[
            RawTrusteeRecord {
                name: "alice".into(),
                signing_public_key: Some(public.signing_public_key.clone()),
                share_encryption_public_key: Some(public.share_encryption_public_key.clone()),
            },
            RawTrusteeRecord {
                name: "bob".into(),
                signing_public_key: Some(peer_public.signing_public_key),
                share_encryption_public_key: Some(peer_public.share_encryption_public_key),
            },
        ])
        .unwrap();
        let dkg = DkgBoard::new(&keys, &generate_manager(), &committee, 2).unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant(id,slug) VALUES ($1,$2)",
            &[&tenant, &tenant.to_string()],
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO sequent_backend.election_event(id,tenant_id,encryption_protocol) VALUES ($1,$2,'RSA256')", &[&event,&tenant]).await.unwrap();
        for (id, name) in [(trustee, "alice"), (peer, "bob")] {
            tx.execute(
                "INSERT INTO sequent_backend.trustee(id,tenant_id,name) VALUES ($1,$2,$3)",
                &[&id, &tenant, &name],
            )
            .await
            .unwrap();
        }
        let status = json!({"public_key": "verified-joint-key", "public_key_hash": "verified-hash", "logs": [], "trustees": [{"name": "alice", "status": "CUSTODY_REQUEST_RETRIEVED"}, {"name": "bob", "status": "KEY_GENERATED"}]});
        tx.execute("INSERT INTO sequent_backend.keys_ceremony(id,tenant_id,election_event_id,trustee_ids,threshold,status,execution_status) VALUES ($1,$2,$3,$4,2,$5,'IN_PROGRESS')", &[&keys,&tenant,&event,&vec![trustee,peer],&status]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.protocol_board(id,tenant_id,election_event_id,keys_ceremony_id,name,manager_message) VALUES ($1,$2,$3,$4,$5,$6)", &[&Uuid::new_v4(),&tenant,&event,&keys,&dkg.name.as_str(),&dkg.configuration.to_bytes()]).await.unwrap();
        let request = CustodyRequest {
            tenant_id: tenant.to_string(),
            election_event_id: event.to_string(),
            keys_ceremony_id: keys.to_string(),
            tally_session_id: None,
            trustee_name: "alice".into(),
            signing_public_key: public.signing_public_key,
            share_encryption_public_key: public.share_encryption_public_key,
        };
        let user = Uuid::new_v4().to_string();
        let claims = serde_json::from_value(json!({
            "exp": 0, "iat": 0, "jti": "fixture", "iss": "fixture", "sub": user, "typ": "Bearer", "azp": "fixture", "acr": "1", "allowed-origins": [], "scope": "", "email_verified": false, "trustee": "alice",
            "https://hasura.io/jwt/claims": {"x-hasura-default-role": "trustee-ceremony", "x-hasura-allowed-roles": ["trustee-ceremony"], "x-hasura-tenant-id": tenant, "x-hasura-user-id": user}
        })).unwrap();
        Self {
            tenant,
            event,
            keys,
            trustee,
            secrets,
            request,
            claims,
        }
    }

    fn runner(&self) -> JwtClaims {
        let mut claims = self.claims.clone();
        claims.azp = "trustee-runner-alice".into();
        claims
            .hasura_claims
            .allowed_roles
            .push(Permissions::TRUSTEE_KEYS_REGISTER.to_string());
        claims
    }

    fn input(&self, tally: Option<Uuid>) -> ServerCustodyInput {
        ServerCustodyInput {
            election_event_id: self.event.to_string(),
            keys_ceremony_id: tally.is_none().then(|| self.keys.to_string()),
            tally_session_id: tally.map(|id| id.to_string()),
            custody_request_json: Some(serde_json::to_string(&self.request).unwrap()),
            sealed_trustee_keys_json: None,
            retry_policy: RetryPolicy::Keep,
        }
    }

    /// Alice's sealed keys file for the keys ceremony.
    fn sealed_file(&self) -> SealedTrusteeKeys {
        SealedTrusteeKeys {
            format: SEALED_TRUSTEE_KEYS_FORMAT.into(),
            tenant_id: self.tenant.to_string(),
            election_event_id: self.event.to_string(),
            trustee: "alice".into(),
            keys_ceremony_id: self.keys.to_string(),
            key_id: trustee_keys_key_id(&self.tenant.to_string(), "alice"),
            key_version: 1,
            sealed_at: "2026-11-29T00:00:00Z".into(),
            sealed: "c2VhbGVk".into(),
        }
    }

    /// A member's upload of alice's sealed keys file for the keys ceremony.
    fn sealed_upload(&self, retry_policy: RetryPolicy) -> ServerCustodyInput {
        ServerCustodyInput {
            custody_request_json: None,
            sealed_trustee_keys_json: Some(serde_json::to_string(&self.sealed_file()).unwrap()),
            retry_policy,
            ..self.input(None)
        }
    }

    /// Alice's keys are sealed to the HSM, and she is at `status` in the
    /// keys ceremony.
    async fn seal_alice(&self, tx: &Transaction<'_>, status: &str) {
        let annotations = json!({ TRUSTEE_KEYS_CUSTODY_ANNOTATION: "HSM_SEALED" });
        tx.execute(
            "UPDATE sequent_backend.trustee SET annotations=COALESCE(annotations,'{}'::jsonb) || $2 WHERE id=$1",
            &[&self.trustee, &annotations],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE sequent_backend.keys_ceremony SET status=jsonb_set(jsonb_set(status,'{trustees,0,keys_custody}','\"HSM_SEALED\"'),'{trustees,0,status}',to_jsonb($2::text)) WHERE id=$1",
            &[&self.keys, &status],
        )
        .await
        .unwrap();
    }

    /// Alice's runner answers the seal of the keys ceremony with `outcome`.
    fn seal_result(&self, outcome: TrusteeActionOutcome) -> TrusteeActionResult {
        TrusteeActionResult {
            id: format!("seal:{}", self.keys),
            request: self.request.clone(),
            outcome,
        }
    }

    /// A contest of `tally`, counted in the weight batch `batch`.
    async fn tally_contest(&self, tx: &Transaction<'_>, tally: Uuid, batch: i32) {
        let election = Uuid::new_v4();
        let area = Uuid::new_v4();
        for table in ["election", "area"] {
            let id = if table == "election" { election } else { area };
            tx.execute(
                &format!("INSERT INTO sequent_backend.{table}(id,tenant_id,election_event_id) VALUES ($1,$2,$3)"),
                &[&id, &self.tenant, &self.event],
            )
            .await
            .unwrap();
        }
        tx.execute("INSERT INTO sequent_backend.tally_session_contest(tenant_id,election_event_id,area_id,session_id,tally_session_id,election_id) VALUES ($1,$2,$3,$4,$5,$6)", &[&self.tenant,&self.event,&area,&batch,&tally,&election]).await.unwrap();
    }

    /// The claims of alice's member after a step-up signed in at `auth_time`.
    fn stepped_up(&self, auth_time: i64) -> JwtClaims {
        let mut claims = self.claims.clone();
        claims.acr = Permissions::GOLD_MFA.to_string();
        claims.auth_time = Some(auth_time);
        claims.aud = Some(StringOrVec::Single(TRUSTEE_KEYS_AUDIENCE.into()));
        claims.azp = TRUSTEE_KEYS_PORTAL_CLIENT.into();
        claims
    }

    async fn tally(&self, tx: &Transaction<'_>) -> Uuid {
        let tally = Uuid::new_v4();
        tx.execute("INSERT INTO sequent_backend.tally_session(id,tenant_id,election_event_id,keys_ceremony_id,threshold,execution_status) VALUES ($1,$2,$3,$4,2,'STARTED')", &[&tally,&self.tenant,&self.event,&self.keys]).await.unwrap();
        let status = json!({"logs": [], "trustees": [{"name": "alice", "status": "WAITING"}, {"name": "bob", "status": "WAITING"}], "elections_status": []});
        tx.execute("INSERT INTO sequent_backend.tally_session_execution(id,tenant_id,election_event_id,tally_session_id,current_message_id,status) VALUES ($1,$2,$3,$4,1,$5)", &[&Uuid::new_v4(),&self.tenant,&self.event,&tally,&status]).await.unwrap();
        tally
    }

    async fn pending(&self, tx: &Transaction<'_>, tally: Option<Uuid>) -> TrusteeActionResult {
        let updates = trustee_updates::event_updates(tx, &self.claims)
            .await
            .unwrap();
        let action = updates.actions.into_iter().find(|action| matches!(&action.action, TrusteeActionKind::CreateCustodyProof {request} if request.tally_session_id == tally.map(|id| id.to_string()))).expect("pending action");
        let TrusteeActionKind::CreateCustodyProof { request } = action.action else {
            panic!("wrong action kind")
        };
        let proof = request.attest(&self.secrets).unwrap();
        TrusteeActionResult {
            id: action.id,
            request,
            outcome: TrusteeActionOutcome::Ready {
                custody_proof_json: proof,
            },
        }
    }
}

fn assert_refused<T: std::fmt::Debug>(result: anyhow::Result<T>, expected: TrusteeKeysError) {
    assert_eq!(
        result.unwrap_err().downcast_ref::<TrusteeKeysError>(),
        Some(&expected)
    );
}

fn sealed(file: &SealedTrusteeKeys) -> TrusteeActionOutcome {
    TrusteeActionOutcome::Sealed {
        sealed_trustee_keys_json: serde_json::to_string(file).unwrap(),
    }
}

/// The annotation `key` of the row `id` of `table`.
async fn annotation(tx: &Transaction<'_>, table: &str, id: Uuid, key: &str) -> String {
    tx.query_one(
        &format!("SELECT annotations->>($2::text) FROM sequent_backend.{table} WHERE id=$1"),
        &[&id, &key],
    )
    .await
    .unwrap()
    .get(0)
}

/// Make the open alice's member asked for in `tally` one whose step-up has
/// lapsed.
async fn expire_open(tx: &Transaction<'_>, f: &Fixture, tally: Uuid) {
    let key = format!("trustee:server-custody:{}", f.trustee);
    let mut action: Value =
        serde_json::from_str(&annotation(tx, "tally_session", tally, &key).await).unwrap();
    action["expires_at"] = json!(0);
    tx.execute(
        "UPDATE sequent_backend.tally_session SET annotations=annotations || jsonb_build_object($2::text, $3::text) WHERE id=$1",
        &[&tally, &key, &action.to_string()],
    )
    .await
    .unwrap();
}

/// A trustee whose keys are sealed is asked once to seal each keys ceremony's
/// keys, between deriving the joint key and confirming custody. Its runner's
/// first sealed file is kept and marked; a damaged file, one of another
/// ceremony, a proof or a mismatched request is refused, and a failed seal is
/// asked again. The member's download is that file, or `sealed-keys-pending`
/// before it.
#[tokio::test]
async fn a_sealed_trustee_seals_each_keys_ceremony_once_and_downloads_the_sealed_file() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let file = f.sealed_file();
    let submit = |result: TrusteeActionResult| {
        let (tx, claims) = (&tx, f.runner());
        async move { trustee_updates::submit_action_result(tx, &claims, &result).await }
    };
    assert_refused(
        submit(f.seal_result(sealed(&file))).await,
        TrusteeKeysError::CustodyMismatch,
    );
    for status in ["SHARES_POSTED", "CUSTODY_CONFIRMED"] {
        f.seal_alice(&tx, status).await;
        let updates = trustee_updates::event_updates(&tx, &f.runner())
            .await
            .unwrap();
        assert!(updates.actions.is_empty(), "asked to seal at {status}");
        assert_eq!(updates.sealed_boards, Some(vec![]));
    }
    f.seal_alice(&tx, "KEY_GENERATED").await;
    let download = || {
        get_custody_request(
            &tx,
            f.claims.clone(),
            f.tenant.to_string(),
            f.event.to_string(),
            f.keys.to_string(),
        )
    };
    assert_refused(download().await, TrusteeKeysError::SealedKeysPending);
    let updates = trustee_updates::event_updates(&tx, &f.runner())
        .await
        .unwrap();
    assert_eq!(updates.sealed_boards, Some(vec![]));
    let [seal] = updates.actions.as_slice() else {
        panic!("one seal")
    };
    assert_eq!(seal.id, format!("seal:{}", f.keys));
    assert!(
        matches!(&seal.action, TrusteeActionKind::SealTrusteeKeys { request } if request == &f.request)
    );
    let untrusted = trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap();
    assert!(untrusted.actions.is_empty());
    assert_eq!(untrusted.sealed_boards, None);
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &f.seal_result(sealed(&file)),)
            .await
            .unwrap_err()
            .is::<TrusteeRunnerRequired>()
    );
    let mut other = file.clone();
    other.keys_ceremony_id = Uuid::new_v4().to_string();
    for outcome in [
        TrusteeActionOutcome::Sealed {
            sealed_trustee_keys_json: "damaged".into(),
        },
        sealed(&other),
    ] {
        assert_refused(
            submit(f.seal_result(outcome)).await,
            TrusteeKeysError::WrongFile,
        );
    }
    let mut for_tally = f.seal_result(sealed(&file));
    for_tally.request.tally_session_id = Some(Uuid::new_v4().to_string());
    let mut other_keys = f.seal_result(sealed(&file));
    other_keys.request.signing_public_key = "other".into();
    let proof = f.seal_result(TrusteeActionOutcome::Ready {
        custody_proof_json: "{}".into(),
    });
    for refused in [for_tally, other_keys, proof] {
        assert!(submit(refused).await.is_err());
    }
    submit(f.seal_result(TrusteeActionOutcome::Failed {
        detail: "unavailable".into(),
        code: Some(TrusteeActionFailure::HsmUnavailable),
    }))
    .await
    .unwrap();
    assert_eq!(
        trustee_updates::event_updates(&tx, &f.runner())
            .await
            .unwrap()
            .actions
            .len(),
        1
    );
    submit(f.seal_result(sealed(&file))).await.unwrap();
    let mut later = file.clone();
    later.sealed_at = "2026-11-30T00:00:00Z".into();
    submit(f.seal_result(sealed(&later))).await.unwrap();
    let updates = trustee_updates::event_updates(&tx, &f.runner())
        .await
        .unwrap();
    assert!(updates.actions.is_empty());
    assert_eq!(
        updates.sealed_boards,
        Some(vec![BoardName::for_dkg(&f.keys)])
    );
    let first = serde_json::to_string(&file).unwrap();
    let marker: Value = serde_json::from_str(
        &annotation(
            &tx,
            "keys_ceremony",
            f.keys,
            &format!("{TRUSTEE_SEALED_KEYS_MARKER_PREFIX}{}", f.trustee),
        )
        .await,
    )
    .unwrap();
    assert_eq!(
        marker,
        json!({
            "sealed_at": file.sealed_at,
            "key_version": 1,
            "sealed_sha256": hex::encode(Sha256::digest(first.as_bytes())),
        })
    );
    assert_eq!(download().await.unwrap(), first);
    tx.rollback().await.unwrap();
}

/// A member's sealed upload, with a step-up and its token, queues an open for
/// a custody check or for a tally, which the runner is given with the file,
/// the token and, for a tally, its first board; its result is the upload's
/// answer. A tally's download is the sealed file. Uploads that don't fit the
/// trustee's custody, the file or the sign-in are refused, and an open whose
/// step-up lapsed fails as "sign in again".
#[tokio::test]
async fn sealed_uploads_open_keys_for_a_custody_check_and_a_tally() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let now = chrono::Local::now().timestamp();
    let bearer = Some("member-token");
    let member = f.stepped_up(now);
    let check = f.sealed_upload(RetryPolicy::RetryFailed);
    assert_refused(
        trustee_updates::request_server_custody(&tx, &member, &check, bearer).await,
        TrusteeKeysError::CustodyMismatch,
    );
    f.seal_alice(&tx, "CUSTODY_REQUEST_RETRIEVED").await;
    assert_refused(
        trustee_updates::request_server_custody(&tx, &member, &f.input(None), bearer).await,
        TrusteeKeysError::CustodyMismatch,
    );
    let mut both = f.sealed_upload(RetryPolicy::Keep);
    both.custody_request_json = f.input(None).custody_request_json;
    assert!(
        trustee_updates::request_server_custody(&tx, &member, &both, bearer)
            .await
            .is_err()
    );
    let mut bobs = f.sealed_file();
    bobs.trustee = "bob".into();
    bobs.key_id = trustee_keys_key_id(&f.tenant.to_string(), "bob");
    for file in ["damaged".to_string(), serde_json::to_string(&bobs).unwrap()] {
        let mut wrong = f.sealed_upload(RetryPolicy::Keep);
        wrong.sealed_trustee_keys_json = Some(file);
        assert_refused(
            trustee_updates::request_server_custody(&tx, &member, &wrong, bearer).await,
            TrusteeKeysError::WrongFile,
        );
    }
    for (claims, bearer) in [(&f.claims, bearer), (&member, None)] {
        assert_refused(
            trustee_updates::request_server_custody(&tx, claims, &check, bearer).await,
            TrusteeKeysError::StepUp,
        );
    }

    let tally = f.tally(&tx).await;
    f.tally_contest(&tx, tally, 3).await;
    let (event, keys, tally_id) = (f.event.to_string(), f.keys.to_string(), tally.to_string());
    let download = || trustee_updates::tally_custody_file(&tx, &f.claims, &event, &keys, &tally_id);
    assert_refused(download().await, TrusteeKeysError::SealedKeysPending);
    trustee_updates::submit_action_result(
        &tx,
        &f.runner(),
        &f.seal_result(sealed(&f.sealed_file())),
    )
    .await
    .unwrap();
    assert_eq!(
        download().await.unwrap(),
        serde_json::to_string(&f.sealed_file()).unwrap()
    );

    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &member, &check, bearer)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    let for_tally = ServerCustodyInput {
        keys_ceremony_id: None,
        tally_session_id: Some(tally_id.clone()),
        ..f.sealed_upload(RetryPolicy::RetryFailed)
    };
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.stepped_up(now + 1), &for_tally, bearer)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    let human = trustee_updates::event_updates(&tx, &member).await.unwrap();
    assert!(human
        .actions
        .iter()
        .all(|action| !matches!(action.action, TrusteeActionKind::OpenTrusteeKeys { .. })));
    let mut opens: Vec<_> = trustee_updates::event_updates(&tx, &f.runner())
        .await
        .unwrap()
        .actions
        .into_iter()
        .filter_map(|action| match action.action {
            TrusteeActionKind::OpenTrusteeKeys {
                request,
                file,
                authorization,
                board,
            } => Some((action.id, request, file, authorization, board)),
            _ => None,
        })
        .collect();
    opens.sort_by_key(|(_, request, ..)| request.tally_session_id.is_some());
    let expected = [
        (None, TrusteeKeysPurpose::Check {}, None),
        (
            Some(tally_id.clone()),
            TrusteeKeysPurpose::Tally {
                tally_session_id: tally_id.clone(),
            },
            Some(BoardName::for_tally(&tally, 3)),
        ),
    ];
    assert_eq!(opens.len(), expected.len());
    for ((_, request, file, authorization, board), (scope, purpose, first_board)) in
        opens.iter().zip(expected)
    {
        let scoped = CustodyRequest {
            tally_session_id: scope,
            ..f.request.clone()
        };
        assert_eq!(request, &scoped);
        assert_eq!(file, &f.sealed_file());
        assert_eq!(authorization.token, "member-token");
        assert_eq!(authorization.member, f.claims.sub);
        assert_eq!(authorization.election_event_id, event);
        assert_eq!(authorization.keys_ceremony_id, keys);
        assert_eq!(authorization.purpose, purpose);
        assert_eq!(board, &first_board);
    }
    let (id, request, ..) = opens.swap_remove(0);
    let proof = request.attest(&f.secrets).unwrap();
    let ready = TrusteeActionResult {
        id,
        request,
        outcome: TrusteeActionOutcome::Ready {
            custody_proof_json: proof.clone(),
        },
    };
    trustee_updates::submit_action_result(&tx, &f.runner(), &ready)
        .await
        .unwrap();
    let polled = f.stepped_up(now + 2);
    let ServerCustodyReply::Ready { custody_proof_json } = trustee_updates::request_server_custody(
        &tx,
        &polled,
        &f.sealed_upload(RetryPolicy::Keep),
        bearer,
    )
    .await
    .unwrap() else {
        panic!("the open's proof")
    };
    assert_eq!(custody_proof_json, proof);

    expire_open(&tx, &f, tally).await;
    assert!(trustee_updates::event_updates(&tx, &f.runner())
        .await
        .unwrap()
        .actions
        .is_empty());
    let poll = ServerCustodyInput {
        retry_policy: RetryPolicy::Keep,
        ..for_tally
    };
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &polled, &poll, bearer)
            .await
            .unwrap(),
        ServerCustodyReply::Failed {
            code: Some(TrusteeActionFailure::SignInAgain),
            ..
        }
    ));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn server_proof_is_durable_idempotent_and_leaves_human_approval_pending() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    assert!(trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap()
        .actions
        .is_empty());
    let input = f.input(None);
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    let result = f.pending(&tx, None).await;
    trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
        .await
        .unwrap();
    assert_eq!(f.pending(&tx, None).await.id, result.id);
    let mut bad = result.clone();
    bad.id = Uuid::new_v4().to_string();
    assert!(trustee_updates::submit_action_result(&tx, &f.claims, &bad)
        .await
        .is_err());
    bad = result.clone();
    bad.outcome = TrusteeActionOutcome::Ready {
        custody_proof_json: "invalid".into(),
    };
    assert!(trustee_updates::submit_action_result(&tx, &f.claims, &bad)
        .await
        .is_err());
    let mut other = f.claims.clone();
    other.trustee = Some("bob".into());
    assert!(trustee_updates::submit_action_result(&tx, &other, &result)
        .await
        .is_err());
    other = f.claims.clone();
    other.hasura_claims.tenant_id = Uuid::new_v4().to_string();
    assert!(trustee_updates::submit_action_result(&tx, &other, &result)
        .await
        .is_err());
    trustee_updates::submit_action_result(&tx, &f.claims, &result)
        .await
        .unwrap();
    trustee_updates::submit_action_result(&tx, &f.claims, &result)
        .await
        .unwrap();
    assert!(trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap()
        .actions
        .is_empty());
    let reply = trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
        .await
        .unwrap();
    let ServerCustodyReply::Ready { custody_proof_json } = reply else {
        panic!("missing durable proof")
    };
    assert!(f.request.verifies(&custody_proof_json).unwrap());
    let status: Value = tx
        .query_one(
            "SELECT status FROM sequent_backend.keys_ceremony WHERE id=$1",
            &[&f.keys],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(status["trustees"][0]["status"], "CUSTODY_REQUEST_RETRIEVED");
    let mut replaced = result;
    replaced.outcome = TrusteeActionOutcome::Failed {
        detail: "replace proof".into(),
        code: None,
    };
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &replaced)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
}

/// Polling a sealed upload doesn't spend the member's sign-in again. Once an
/// open spent it, a new open with it or with an older sign-in is refused, and
/// a new sign-in opens.
#[tokio::test]
async fn a_step_up_sign_in_opens_sealed_keys_once() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    f.seal_alice(&tx, "CUSTODY_REQUEST_RETRIEVED").await;
    let now = chrono::Local::now().timestamp();
    let bearer = Some("member-token");
    let upload = f.sealed_upload(RetryPolicy::RetryFailed);
    for input in [&upload, &f.sealed_upload(RetryPolicy::Keep)] {
        assert!(matches!(
            trustee_updates::request_server_custody(&tx, &f.stepped_up(now), input, bearer)
                .await
                .unwrap(),
            ServerCustodyReply::Pending
        ));
    }
    let open = trustee_updates::event_updates(&tx, &f.runner())
        .await
        .unwrap()
        .actions
        .into_iter()
        .find(|action| matches!(action.action, TrusteeActionKind::OpenTrusteeKeys { .. }))
        .expect("pending open");
    let TrusteeActionKind::OpenTrusteeKeys { request, .. } = open.action else {
        panic!("wrong action kind")
    };
    let failed = TrusteeActionResult {
        id: open.id,
        request,
        outcome: TrusteeActionOutcome::Failed {
            detail: "unavailable".into(),
            code: Some(TrusteeActionFailure::HsmUnavailable),
        },
    };
    trustee_updates::submit_action_result(&tx, &f.runner(), &failed)
        .await
        .unwrap();
    for auth_time in [now, now - 1] {
        assert_refused(
            trustee_updates::request_server_custody(&tx, &f.stepped_up(auth_time), &upload, bearer)
                .await,
            TrusteeKeysError::StepUp,
        );
    }
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.stepped_up(now + 1), &upload, bearer)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn same_saved_file_requests_fresh_proofs_for_each_tally_and_cancelled_work_is_rejected() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let first = f.tally(&tx).await;
    let second = f.tally(&tx).await;
    for tally in [first, second] {
        assert!(matches!(
            trustee_updates::request_server_custody(&tx, &f.claims, &f.input(Some(tally)), None)
                .await
                .unwrap(),
            ServerCustodyReply::Pending
        ));
    }
    let first_result = f.pending(&tx, Some(first)).await;
    let second_result = f.pending(&tx, Some(second)).await;
    assert_ne!(first_result.id, second_result.id);
    let mut replay = second_result.clone();
    replay.outcome = first_result.outcome.clone();
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &replay)
            .await
            .is_err()
    );
    trustee_updates::submit_action_result(&tx, &f.claims, &first_result)
        .await
        .unwrap();
    let status: Value = tx
        .query_one(
            "SELECT status FROM sequent_backend.tally_session_execution WHERE tally_session_id=$1",
            &[&first],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(status["trustees"][0]["status"], "WAITING");
    tx.execute(
        "UPDATE sequent_backend.tally_session SET execution_status='CANCELLED' WHERE id=$1",
        &[&second],
    )
    .await
    .unwrap();
    assert!(trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap()
        .actions
        .is_empty());
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &second_result)
            .await
            .is_err()
    );
    assert!(
        trustee_updates::request_server_custody(&tx, &f.claims, &f.input(Some(second)), None)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn failed_work_retries_with_a_new_id_and_rejects_the_old_result() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let mut input = f.input(None);
    trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
        .await
        .unwrap();
    let mut failure = f.pending(&tx, None).await;
    failure.outcome = TrusteeActionOutcome::Failed {
        detail: "mismatched runner keys".into(),
        code: None,
    };
    trustee_updates::submit_action_result(&tx, &f.claims, &failure)
        .await
        .unwrap();
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap(),
        ServerCustodyReply::Failed { .. }
    ));
    input.retry_policy = RetryPolicy::RetryFailed;
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    assert_ne!(f.pending(&tx, None).await.id, failure.id);
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &failure)
            .await
            .is_err()
    );
    let mut wrong_file = f.request.clone();
    wrong_file.trustee_name = "bob".into();
    input.custody_request_json = Some(serde_json::to_string(&wrong_file).unwrap());
    assert!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_valid_current_file_can_replace_stale_work_after_an_event_import() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let mut old_request = f.request.clone();
    old_request.election_event_id = Uuid::new_v4().to_string();
    let key = format!("trustee:server-custody:{}", f.trustee);
    let annotations = json!({key: json!({"id": "old-action", "request": old_request, "requested_by": "old-user", "outcome": null}).to_string()});
    tx.execute(
        "UPDATE sequent_backend.keys_ceremony SET annotations=$2 WHERE id=$1",
        &[&f.keys, &annotations],
    )
    .await
    .unwrap();
    assert!(trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap()
        .actions
        .is_empty());
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &f.input(None), None)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    assert_ne!(f.pending(&tx, None).await.id, "old-action");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn malformed_stored_work_does_not_stop_board_discovery_and_can_be_requeued() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let key = format!("trustee:server-custody:{}", f.trustee);
    let annotations = json!({key: "malformed imported action"});
    tx.execute(
        "UPDATE sequent_backend.keys_ceremony SET annotations=$2 WHERE id=$1",
        &[&f.keys, &annotations],
    )
    .await
    .unwrap();
    let updates = trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap();
    assert!(updates.actions.is_empty());
    assert!(updates
        .boards
        .iter()
        .any(|board| board.name.as_str() == format!("dkg_{}", f.keys.simple())));
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &f.input(None), None)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    let result = f.pending(&tx, None).await;
    assert_eq!(result.request, f.request);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn publishing_a_generated_ballot_still_requires_completed_human_custody() {
    use windmill::domain::publication_files::{publication_root, FILES_ANNOTATION};
    use windmill::services::ballot_styles::ballot_publication::{
        update_publish_ballot, BallotPublicationValidationError,
    };
    use windmill::services::scheduled_outcome::PublicationLifecycle;

    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let election = Uuid::new_v4();
    let area = Uuid::new_v4();
    let publication = Uuid::new_v4();
    let style = Uuid::new_v4();
    tx.execute("INSERT INTO sequent_backend.election(id,tenant_id,election_event_id,keys_ceremony_id) VALUES ($1,$2,$3,$4)", &[&election,&f.tenant,&f.event,&f.keys]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.area(id,tenant_id,election_event_id,name) VALUES ($1,$2,$3,'fixture')", &[&area,&f.tenant,&f.event]).await.unwrap();
    let annotations =
        json!({FILES_ANNOTATION: publication_root(f.tenant, f.event, publication, Uuid::new_v4())});
    windmill::postgres::trusted_write(&tx).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.ballot_publication(id,tenant_id,election_event_id,election_ids,is_generated,annotations) VALUES ($1,$2,$3,$4,true,$5)", &[&publication,&f.tenant,&f.event,&vec![election],&annotations]).await.unwrap();
    let mut ballot = json!({"id":style,"tenant_id":f.tenant,"election_event_id":f.event,"election_id":election,"area_id":area,"contests":[],"public_key":{"public_key":"verified-joint-key","is_demo":false,"keys_ceremony_id":f.keys}});
    tx.execute("INSERT INTO sequent_backend.ballot_style(id,tenant_id,election_event_id,election_id,area_id,ballot_publication_id,ballot_eml) VALUES ($1,$2,$3,$4,$5,$6,$7)", &[&style,&f.tenant,&f.event,&election,&area,&publication,&ballot.to_string()]).await.unwrap();
    // Both the verified native key and a cached demo fallback must hit the
    // actual publication handler's custody guard before any publication write.
    for demo in [false, true] {
        ballot["public_key"]["is_demo"] = json!(demo);
        tx.execute(
            "UPDATE sequent_backend.ballot_style SET ballot_eml=$2 WHERE id=$1",
            &[&style, &ballot.to_string()],
        )
        .await
        .unwrap();
        let error = update_publish_ballot(
            &tx,
            Uuid::new_v4().to_string(),
            "fixture".into(),
            f.tenant.to_string(),
            f.event.to_string(),
            publication.to_string(),
            &PublicationLifecycle::Current,
        )
        .await
        .unwrap_err();
        assert!(error.is::<BallotPublicationValidationError>(), "{error:#}");
        assert!(
            error
                .to_string()
                .contains("must complete before ballot publication"),
            "{error:#}"
        );
        let published: Option<chrono::DateTime<chrono::Utc>> = tx
            .query_one(
                "SELECT published_at FROM sequent_backend.ballot_publication WHERE id=$1",
                &[&publication],
            )
            .await
            .unwrap()
            .get(0);
        assert!(published.is_none());
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn active_tally_download_recovers_current_scope_without_advancing_custody() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let confirmed = json!([
        {"name": "alice", "status": "CUSTODY_CONFIRMED"},
        {"name": "bob", "status": "CUSTODY_CONFIRMED"}
    ]);
    tx.execute(
        "UPDATE sequent_backend.keys_ceremony SET execution_status='SUCCESS', status=jsonb_set(status,'{trustees}',$2) WHERE id=$1",
        &[&f.keys, &confirmed],
    )
    .await
    .unwrap();
    let tally = f.tally(&tx).await;
    let file = trustee_updates::tally_custody_file(
        &tx,
        &f.claims,
        &f.event.to_string(),
        &f.keys.to_string(),
        &tally.to_string(),
    )
    .await
    .unwrap();
    let request: CustodyRequest = serde_json::from_str(&file).unwrap();
    assert_eq!(request, f.request);
    assert!(trustee_updates::event_updates(&tx, &f.claims)
        .await
        .unwrap()
        .actions
        .is_empty());
    let row = tx
        .query_one(
            "SELECT execution_status,status,annotations FROM sequent_backend.keys_ceremony WHERE id=$1",
            &[&f.keys],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>("execution_status"), "SUCCESS");
    assert_eq!(row.get::<_, Value>("status")["trustees"], confirmed);
    assert!(row.get::<_, Option<Value>>("annotations").is_none());
    let row = tx
        .query_one(
            "SELECT status FROM sequent_backend.tally_session_execution WHERE tally_session_id=$1",
            &[&tally],
        )
        .await
        .unwrap();
    assert_eq!(
        row.get::<_, Value>("status")["trustees"][0]["status"],
        "WAITING"
    );
    assert!(trustee_updates::tally_custody_file(
        &tx,
        &f.claims,
        &f.event.to_string(),
        &Uuid::new_v4().to_string(),
        &tally.to_string()
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("keys ceremony"));
    let mut foreign = f.claims.clone();
    foreign.trustee = Some("unknown".into());
    assert!(trustee_updates::tally_custody_file(
        &tx,
        &foreign,
        &f.event.to_string(),
        &f.keys.to_string(),
        &tally.to_string()
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("Trustee not part of the keys ceremony"));
    tx.execute(
        "UPDATE sequent_backend.tally_session SET execution_status='CANCELLED' WHERE id=$1",
        &[&tally],
    )
    .await
    .unwrap();
    assert!(trustee_updates::tally_custody_file(
        &tx,
        &f.claims,
        &f.event.to_string(),
        &f.keys.to_string(),
        &tally.to_string()
    )
    .await
    .unwrap_err()
    .to_string()
    .contains("Unexpected status CANCELLED"));
}

#[tokio::test]
async fn imported_ceremony_accepts_the_original_saved_file_and_signs_only_current_scope() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let tally = f.tally(&tx).await;
    let mut original = f.request.clone();
    original.tenant_id = Uuid::new_v4().to_string();
    original.election_event_id = Uuid::new_v4().to_string();
    original.keys_ceremony_id = Uuid::new_v4().to_string();
    let row = tx
        .query_one(
            "SELECT manager_message FROM sequent_backend.protocol_board WHERE keys_ceremony_id=$1",
            &[&f.keys],
        )
        .await
        .unwrap();
    let configuration =
        protocol_board::SignedConfiguration::parse(&row.get::<_, Vec<u8>>(0)).unwrap();
    let provenance = json!({"configuration_hash": configuration.hash().to_string(), "scopes": [{
        "tenant_id": original.tenant_id,
        "election_event_id": original.election_event_id,
        "keys_ceremony_id": original.keys_ceremony_id
    }]});
    tx.execute(
        "UPDATE sequent_backend.keys_ceremony SET annotations=$2 WHERE id=$1",
        &[
            &f.keys,
            &json!({"protocol:imported-ceremony-origins": provenance}),
        ],
    )
    .await
    .unwrap();
    let mut input = f.input(Some(tally));
    input.custody_request_json = Some(serde_json::to_string(&original).unwrap());
    assert!(matches!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap(),
        ServerCustodyReply::Pending
    ));
    let result = f.pending(&tx, Some(tally)).await;
    let mut current = f.request.clone();
    current.tally_session_id = Some(tally.to_string());
    assert_eq!(result.request, current);
    let mut replay = result.clone();
    replay.outcome = TrusteeActionOutcome::Ready {
        custody_proof_json: original.attest(&f.secrets).unwrap(),
    };
    assert!(
        trustee_updates::submit_action_result(&tx, &f.claims, &replay)
            .await
            .is_err()
    );
    trustee_updates::submit_action_result(&tx, &f.claims, &result)
        .await
        .unwrap();
    for field in [
        "tenant_id",
        "election_event_id",
        "keys_ceremony_id",
        "trustee_name",
        "signing_public_key",
        "share_encryption_public_key",
        "tally_session_id",
    ] {
        let mut wrong = serde_json::to_value(&original).unwrap();
        wrong[field] = json!("wrong");
        input.custody_request_json = Some(wrong.to_string());
        let error = trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("does not match this trustee"),
            "{field}: {error}"
        );
    }
    tx.execute("UPDATE sequent_backend.keys_ceremony SET annotations=$2 WHERE id=$1", &[&f.keys, &json!({"protocol:imported-ceremony-origins": {"configuration_hash": "wrong", "scopes": provenance["scopes"]}})]).await.unwrap();
    input.custody_request_json = Some(serde_json::to_string(&original).unwrap());
    assert!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .is_err()
    );

    tx.execute(
        "UPDATE sequent_backend.keys_ceremony SET annotations=$2 WHERE id=$1",
        &[
            &f.keys,
            &json!({"trustee:imported-custody-files": provenance}),
        ],
    )
    .await
    .unwrap();
    assert!(
        trustee_updates::request_server_custody(&tx, &f.claims, &input, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("does not match this trustee")
    );
}

#[tokio::test]
async fn imports_preserve_ceremony_origins_and_unrelated_annotations() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let f = Fixture::new(&tx).await;
    let mut original = windmill::postgres::keys_ceremony::get_keys_ceremony_by_id(
        &tx,
        &f.tenant.to_string(),
        &f.event.to_string(),
        &f.keys.to_string(),
    )
    .await
    .unwrap();
    let board = windmill::services::protocol_board::load_dkg_board(
        &tx,
        &original.tenant_id,
        &original.election_event_id,
        &original.id,
    )
    .await
    .unwrap();
    let earlier = json!({"tenant_id": Uuid::new_v4().to_string(), "election_event_id": Uuid::new_v4().to_string(), "keys_ceremony_id": Uuid::new_v4().to_string()});
    original.annotations = Some(json!({
        "unrelated": "preserved",
        "protocol:imported-ceremony-origins": {
            "configuration_hash": board.configuration.hash().as_str(),
            "scopes": [earlier]
        }
    }));
    let mut imported = original.clone();
    imported.id = Uuid::new_v4().to_string();
    imported.election_event_id = Uuid::new_v4().to_string();
    trustee_updates::preserve_imported_ceremony_origins(
        &original,
        &mut imported,
        &board.configuration,
    )
    .unwrap();
    let annotations = imported.annotations.unwrap();
    let origins = &annotations["protocol:imported-ceremony-origins"];
    assert_eq!(
        origins["configuration_hash"],
        board.configuration.hash().as_str()
    );
    assert_eq!(
        origins["scopes"],
        json!([
            earlier,
            {"tenant_id": original.tenant_id, "election_event_id": original.election_event_id, "keys_ceremony_id": original.id}
        ])
    );
    assert_eq!(annotations["unrelated"], "preserved");
    // Malformed origin metadata must be rejected.
    original.annotations.as_mut().unwrap()["protocol:imported-ceremony-origins"] =
        json!({"configuration_hash": board.configuration.hash().as_str()});
    let mut next = original.clone();
    assert!(trustee_updates::preserve_imported_ceremony_origins(
        &original,
        &mut next,
        &board.configuration
    )
    .unwrap_err()
    .to_string()
    .contains("Invalid imported ceremony origins"));
}
