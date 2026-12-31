// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Two separate authorities: the quorum authorizes a private document for one
//! initiation; only the voter redeeming its Keycloak action token changes identity.
use super::{gate, is_required, refuse, subject_of};
use crate::postgres::audit_log_outbox::AuditLogTarget;
use crate::postgres::signing::{
    get_signing_post, get_signing_request, lock_signing_event, SigningRequestRow,
};
use crate::postgres::signing_actions::posts_of_area;
use crate::services::audit_log::{
    self, AdminAction, AdminChange, AuditActor, AuditObject, AuditOrigin,
};
use crate::services::database::get_keycloak_pool;
use crate::services::signing::guard::{
    GuardOutcome, GuardRequest, RequestScope, SigningRequestSummary,
};
use crate::services::signing::operational_policy::lock_signing_policy;
use crate::services::signing::{SigningCaller, SigningError, SigningResult};
use anyhow::{anyhow, ensure, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::signing::{SigningAction, SigningRequestStatus};
use sequent_core::types::hasura::core::Document;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const ACTION: SigningAction = SigningAction::AuthorizeManualVerification;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub initiation_id: Uuid,
    pub voter_id: String,
    pub requester_id: String,
    pub post_id: Uuid,
    pub area_id: Uuid,
    // Freeze the names, not values. A template edited after signing must not
    // silently disclose different protected attributes.
    pub secret_attributes: Vec<String>,
}

pub enum Delivery {
    Failed,
    Waiting(SigningRequestSummary),
    Document { id: Uuid, dispatch: bool },
}

#[derive(Clone, Copy)]
enum IssuanceChange {
    Created,
    Recovered,
    StaleRenderSettled,
    DocumentAllocated,
}

async fn stage_issuance_change(
    tx: &Transaction<'_>,
    caller: &SigningCaller,
    tenant: Uuid,
    event: Uuid,
    initiation: Uuid,
    request: Option<Uuid>,
    phase: IssuanceChange,
) -> Result<()> {
    let (action, phase, description) = match phase {
        IssuanceChange::Created => (
            AdminAction::Create,
            "created",
            "Created a manual-verification document issuance",
        ),
        IssuanceChange::Recovered => (
            AdminAction::Update,
            "recovered",
            "Recovered an existing manual-verification document",
        ),
        IssuanceChange::StaleRenderSettled => (
            AdminAction::Update,
            "stale_render_settled",
            "Settled stale manual-verification render state",
        ),
        IssuanceChange::DocumentAllocated => (
            AdminAction::Update,
            "document_allocated",
            "Allocated a private manual-verification document",
        ),
    };
    let actor = AuditActor {
        user_id: Some(caller.user_id.clone()),
        username: Some(caller.username.clone()),
        role: None,
    };
    let change = AdminChange::new(
        AuditLogTarget {
            tenant_id: tenant,
            election_event_id: Some(event),
        },
        AuditObject::new("manual_verification_issuance", initiation, None),
        action,
        actor,
        AuditOrigin::Harvest,
    )
    .with_extra(json!({"phase": phase, "signing_request_id": request}))
    .with_description(description);
    audit_log::stage(tx, &change).await?;
    Ok(())
}

async fn lock(tx: &Transaction<'_>, tenant: Uuid, event: Uuid) -> Result<()> {
    lock_signing_policy(tx).await?;
    lock_signing_event(tx, tenant, event).await
}

/// [`check_voters_reach`] for one voter, read from the process-wide Keycloak
/// database.
pub async fn check_voter_reach(
    tx: &Transaction<'_>,
    caller: &SigningCaller,
    tenant: Uuid,
    event: Uuid,
    voter: &str,
) -> SigningResult<()> {
    if !caller.limited_to_posts() {
        return Ok(());
    }
    let mut client = voter_directory().await?;
    let keycloak = client.transaction().await?;
    check_voters_reach(tx, &keycloak, caller, tenant, event, &[voter.to_owned()]).await
}

/// Refuses a caller whose permission labels reach none of the Posts of the
/// area of any one of `voters` ([`SigningCaller::reaches_voter`]), whether or
/// not the action needs signatures. Unknown (no area, no Post) is refused too.
pub async fn check_voters_reach(
    tx: &Transaction<'_>,
    keycloak: &Transaction<'_>,
    caller: &SigningCaller,
    tenant: Uuid,
    event: Uuid,
    voters: &[String],
) -> SigningResult<()> {
    if !caller.limited_to_posts() {
        return Ok(());
    }
    // A labelled caller is refused whatever is unknown about a voter: no
    // area, an area that is not an id, or an area in no Post.
    let refuse = || {
        SigningError::Forbidden(
            match voters {
                [_] => "This voter belongs to a Post you can't access.",
                _ => "At least one of these voters belongs to a Post you can't access.",
            }
            .into(),
        )
    };
    let areas_by_voter = areas_of_voters(keycloak, tenant, event, voters).await?;
    if voters
        .iter()
        .any(|voter| !areas_by_voter.contains_key(voter))
    {
        return Err(refuse());
    }
    let areas: BTreeSet<&String> = areas_by_voter.values().flatten().collect();
    for area in areas {
        let Ok(area) = Uuid::parse_str(area) else {
            return Err(refuse());
        };
        let posts = posts_of_area(tx, tenant, event, area).await?;
        if posts.is_empty()
            || !caller.reaches_voter(posts.iter().map(|post| post.permission_label.as_deref()))
        {
            return Err(refuse());
        }
    }
    Ok(())
}

async fn voter_directory() -> SigningResult<DbClient> {
    Ok(get_keycloak_pool()
        .await
        .get()
        .await
        .context("Voter directory unavailable")?)
}

/// The areas of each of `voters` who has one in the event's realm.
async fn areas_of_voters(
    keycloak: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    voters: &[String],
) -> SigningResult<BTreeMap<String, Vec<String>>> {
    let realm = get_event_realm(&tenant.to_string(), &event.to_string());
    let rows = keycloak.query(
        "SELECT u.id,ua.value FROM user_entity u JOIN realm r ON r.id=u.realm_id JOIN user_attribute ua ON ua.user_id=u.id
         WHERE r.name=$1 AND u.id=ANY($2) AND ua.name=$3",
        &[&realm,&voters,&sequent_core::types::keycloak::AREA_ID_ATTR_NAME],
    ).await?;
    let mut areas: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in &rows {
        areas
            .entry(row.try_get(0)?)
            .or_default()
            .push(row.try_get(1)?);
    }
    Ok(areas)
}

async fn voter_areas(tenant: Uuid, event: Uuid, voter: &str) -> SigningResult<Vec<String>> {
    let mut client = voter_directory().await?;
    let keycloak = client.transaction().await?;
    let mut areas = areas_of_voters(&keycloak, tenant, event, &[voter.to_owned()]).await?;
    Ok(areas.remove(voter).unwrap_or_default())
}

async fn voter_scope(
    tx: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    voter: &str,
) -> SigningResult<(Uuid, Uuid)> {
    let rows = voter_areas(tenant, event, voter).await?;
    let [area] = rows.as_slice() else {
        return Err(SigningError::bad_input(
            "This voter must have exactly one assigned area in this election event.",
        ));
    };
    let area = Uuid::parse_str(area)
        .map_err(|_| SigningError::bad_input("The voter’s area is not valid."))?;
    // The area's elections must be one Post (an official and its TEST
    // election are); the request is scoped to the same one of them each time.
    let posts = posts_of_area(tx, tenant, event, area).await?;
    let post = super::voter::choose_post(&posts, None).map_err(|_| {
        SigningError::invalid(
            crate::services::signing::InvalidReason::AmbiguousPost,
            "The voter’s area must resolve to exactly one Post.",
        )
    })?;
    Ok((area, post))
}

/// A retried initiation is never transferred to another voter, account or
/// event, even if that account can otherwise perform the same action.
pub async fn initiate(
    tx: &Transaction<'_>,
    caller: &SigningCaller,
    tenant: Uuid,
    event: Uuid,
    voter: &str,
    initiation: Uuid,
    names: &[String],
    recover_request: Option<Uuid>,
) -> SigningResult<Delivery> {
    lock(tx, tenant, event).await?;
    if let Some(expected) = recover_request {
        let row = tx.query_opt("SELECT 1 FROM sequent_backend.manual_verification_issuance i
            JOIN sequent_backend.signing_request r ON (r.tenant_id,r.election_event_id,r.id)=(i.tenant_id,i.election_event_id,i.request_id)
            WHERE i.initiation_id=$1 AND i.tenant_id=$2 AND i.election_event_id=$3 AND i.requester_id=$4 AND i.voter_id=$5
              AND i.request_id=$6 AND i.authorized_at IS NOT NULL AND r.status='executed' AND r.action='authorize-manual-verification'
            FOR KEY SHARE OF i,r",
            &[&initiation,&tenant,&event,&caller.user_id,&voter,&expected]).await?;
        if row.is_none() {
            return Err(SigningError::NotFound(
                "No completed authorization matches this initiation.".into(),
            ));
        }
    }
    // A lost worker cannot strand an unminted claim or mint a second token.
    // If it committed the document but died before recording readiness, recover
    // that same document. Never repeat a mint that may have already happened.
    let recovered = tx.query_opt("UPDATE sequent_backend.manual_verification_issuance i SET ready_at=clock_timestamp()
        WHERE initiation_id=$1 AND tenant_id=$2 AND election_event_id=$3 AND requester_id=$4 AND voter_id=$5
          AND minted_at IS NOT NULL AND ready_at IS NULL AND failed_at IS NULL
          AND EXISTS(SELECT FROM sequent_backend.document d WHERE d.id=i.document_id AND d.tenant_id=i.tenant_id
                     AND d.election_event_id=i.election_event_id AND d.is_public IS FALSE
                     AND (i.request_id IS NULL OR d.annotations->>'purpose'='signed-manual-verification')) RETURNING i.request_id",
         &[&initiation,&tenant,&event,&caller.user_id,&voter]).await?;
    if let Some(row) = recovered {
        stage_issuance_change(
            tx,
            caller,
            tenant,
            event,
            initiation,
            row.try_get(0)?,
            IssuanceChange::Recovered,
        )
        .await?;
    }
    let settled = tx.query_opt("UPDATE sequent_backend.manual_verification_issuance SET
          render_started_at=CASE WHEN minted_at IS NULL THEN NULL ELSE render_started_at END,
          proof_sha256=CASE WHEN minted_at IS NULL THEN NULL ELSE proof_sha256 END,
          failed_at=CASE WHEN minted_at IS NOT NULL THEN clock_timestamp() END
        WHERE initiation_id=$1 AND tenant_id=$2 AND election_event_id=$3 AND requester_id=$4 AND voter_id=$5
          AND render_started_at < clock_timestamp()-interval '30 minutes' AND ready_at IS NULL AND failed_at IS NULL RETURNING request_id",
         &[&initiation,&tenant,&event,&caller.user_id,&voter]).await?;
    if let Some(row) = settled {
        stage_issuance_change(
            tx,
            caller,
            tenant,
            event,
            initiation,
            row.try_get(0)?,
            IssuanceChange::StaleRenderSettled,
        )
        .await?;
    }
    let saved = tx
        .query_opt(
            "SELECT tenant_id, election_event_id, requester_id, voter_id, request_id, document_id,
                secret_attributes, failed_at IS NOT NULL AS failed, ready_at IS NOT NULL AS ready,
                render_started_at IS NOT NULL AS started, post_id
         FROM sequent_backend.manual_verification_issuance WHERE initiation_id=$1 FOR UPDATE",
            &[&initiation],
        )
        .await
        .map_err(anyhow::Error::from)?;
    if let Some(row) = saved {
        let matches = row.get::<_, Uuid>("tenant_id") == tenant
            && row.get::<_, Uuid>("election_event_id") == event
            && row.get::<_, String>("requester_id") == caller.user_id
            && row.get::<_, String>("voter_id") == voter;
        if !matches {
            return Err(SigningError::Forbidden(
                "This is not your initiation.".into(),
            ));
        }
        if row.get::<_, bool>("failed") {
            return Ok(Delivery::Failed);
        }
        if row.get::<_, Vec<String>>("secret_attributes") != names {
            return Err(SigningError::Conflict(
                "Issuance failed or the report template changed; start a new authorization.".into(),
            ));
        }
        if let Some(post) = row.get::<_, Option<Uuid>>("post_id") {
            let p = get_signing_post(tx, tenant, event, post)
                .await?
                .context("Post does not exist")?;
            if !caller.reaches(p.permission_label.as_deref()) {
                return Err(SigningError::Forbidden(
                    "This Post is not accessible.".into(),
                ));
            }
        }
        if let Some(id) = row.get::<_, Option<Uuid>>("request_id") {
            let req = get_signing_request(tx, tenant, event, id)
                .await?
                .context("Signing request is missing")?;
            match req.status {
                SigningRequestStatus::Waiting | SigningRequestStatus::Completed => {
                    return Ok(Delivery::Waiting((&req).into()))
                }
                SigningRequestStatus::Executed => {
                    check_settled_authority(tx, &req, initiation).await?
                }
                other => {
                    return Err(SigningError::Closed {
                        status: other,
                        message: "This authorization is closed.".into(),
                    })
                }
            }
        } else if is_required(tx, tenant, event, ACTION).await? {
            return Err(SigningError::Conflict(
                "Signatures are now required; start a new authorization.".into(),
            ));
        }
        if let Some(id) = row.get::<_, Option<Uuid>>("document_id") {
            return Ok(Delivery::Document {
                id,
                dispatch: !row.get::<_, bool>("ready") && !row.get::<_, bool>("started"),
            });
        }
    } else {
        // Without required signatures gate() proceeds before building the
        // request, so the Post is checked here too.
        check_voter_reach(tx, caller, tenant, event, voter).await?;
        // gate() checks effective policy, the user's permission labels and the
        // exact server-built Post before entering the standard quorum ledger.
        let outcome = gate(tx, caller, ACTION, tenant, event, || async {
            let (area_id, post_id) = voter_scope(tx, tenant, event, voter).await?;
            let subject = Subject {
                initiation_id: initiation,
                voter_id: voter.to_owned(),
                requester_id: caller.user_id.clone(),
                post_id,
                area_id,
                secret_attributes: names.to_vec(),
            };
            Ok(GuardRequest {
                action: ACTION,
                scope: RequestScope {
                    tenant_id: tenant,
                    election_event_id: event,
                    election_id: Some(post_id),
                    area_id: None,
                    trustee_id: None,
                    subject_key: Some(initiation.to_string()),
                },
                subject: serde_json::to_value(subject).map_err(anyhow::Error::from)?,
                document: None,
                config_revision: None,
            })
        })
        .await?;
        let request = match &outcome {
            GuardOutcome::SigningRequired(s) => Some(s.id),
            GuardOutcome::Proceed => None,
        };
        let post = if let Some(id) = request {
            get_signing_request(tx, tenant, event, id)
                .await?
                .context("Signing request missing")?
                .election_id
        } else {
            None
        };
        tx.execute("INSERT INTO sequent_backend.manual_verification_issuance
                (initiation_id, tenant_id, election_event_id, requester_id, voter_id, post_id, request_id, authorized_at, secret_attributes)
             VALUES ($1,$2,$3,$4,$5,$6,$7,CASE WHEN $7::uuid IS NULL THEN clock_timestamp() END,$8)",&[&initiation,&tenant,&event,&caller.user_id,&voter,&post,&request,&names]).await.map_err(anyhow::Error::from)?;
        stage_issuance_change(
            tx,
            caller,
            tenant,
            event,
            initiation,
            request,
            IssuanceChange::Created,
        )
        .await?;
        if let GuardOutcome::SigningRequired(s) = outcome {
            return Ok(Delivery::Waiting(s));
        }
    }
    let id = Uuid::new_v4();
    let allocated = tx
        .query_opt(
            "UPDATE sequent_backend.manual_verification_issuance SET document_id=$2
          WHERE initiation_id=$1 AND authorized_at IS NOT NULL AND document_id IS NULL RETURNING request_id",
            &[&initiation, &id],
        )
        .await
        .map_err(anyhow::Error::from)?;
    let Some(row) = allocated else {
        return Err(SigningError::Conflict(
            "Authorization has not settled.".into(),
        ));
    };
    stage_issuance_change(
        tx,
        caller,
        tenant,
        event,
        initiation,
        row.try_get(0)?,
        IssuanceChange::DocumentAllocated,
    )
    .await?;
    Ok(Delivery::Document { id, dispatch: true })
}

async fn verify_subject(
    tx: &Transaction<'_>,
    req: &SigningRequestRow,
    initiation: Uuid,
) -> Result<()> {
    ensure!(
        super::super::operational_device::matches_canonical_request(req),
        "Manual verification signing payload changed"
    );
    let s: Subject = subject_of(req)?;
    let expected_scope = RequestScope {
        tenant_id: req.tenant_id,
        election_event_id: req.election_event_id,
        election_id: Some(s.post_id),
        area_id: None,
        trustee_id: None,
        subject_key: Some(initiation.to_string()),
    };
    ensure!(
        req.scope_key == expected_scope.scope_key()
            && req.document_id.is_none()
            && req.document_sha256.is_none(),
        "Manual verification scope changed"
    );
    let binding=tx.query_opt("SELECT 1 FROM sequent_backend.manual_verification_issuance
        WHERE initiation_id=$1 AND tenant_id=$2 AND election_event_id=$3 AND requester_id=$4 AND voter_id=$5
          AND post_id=$6 AND request_id=$7 AND secret_attributes=$8",
        &[&initiation,&req.tenant_id,&req.election_event_id,&s.requester_id,&s.voter_id,&s.post_id,&req.id,&s.secret_attributes]).await?;
    ensure!(binding.is_some(), "Manual verification initiation changed");
    let (area, post) = voter_scope(tx, req.tenant_id, req.election_event_id, &s.voter_id).await?;
    ensure!(
        req.action == ACTION
            && s.initiation_id == initiation
            && req.requested_by == s.requester_id
            && req.election_id == Some(post)
            && s.post_id == post
            && s.area_id == area
            && req.area_id.is_none()
            && req.trustee_id.is_none(),
        "Manual verification scope changed"
    );
    Ok(())
}

/// In the existing quorum executor transaction; no callout, credential,
/// enrollment decision or PDF is an effect of signing.
pub async fn settle(tx: &Transaction<'_>, req: &SigningRequestRow) -> Result<Value> {
    let s: Subject = subject_of(req)?;
    verify_subject(tx, req, s.initiation_id)
        .await
        .map_err(|_| {
            refuse(
                "manual-verification-target-changed",
                "The manual verification target changed.",
            )
        })?;
    let changed=tx.execute("UPDATE sequent_backend.manual_verification_issuance SET authorized_at=COALESCE(authorized_at,clock_timestamp())
          WHERE initiation_id=$1 AND tenant_id=$2 AND election_event_id=$3
            AND voter_id=$4 AND requester_id=$5 AND post_id=$6 AND request_id=$7
            AND secret_attributes=$8 AND document_id IS NULL",&[&s.initiation_id,&req.tenant_id,&req.election_event_id,&s.voter_id,&req.requested_by,&s.post_id,&req.id,&s.secret_attributes]).await?;
    ensure!(
        changed == 1,
        "Manual verification initiation no longer matches"
    );
    Ok(json!({"manual_verification_authorized":true}))
}

// Secret proof for one rendering attempt. Do not derive Debug or Serialize.
pub struct RenderPermit {
    pub initiation: Uuid,
    pub proof: Uuid,
    pub signed: bool,
}

pub async fn claim_render(
    tx: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    voter: &str,
    doc: Uuid,
    secret_names: &[String],
) -> Result<Option<RenderPermit>> {
    lock(tx, tenant, event).await?;
    let proof = Uuid::new_v4();
    let hash = Sha256::digest(proof.as_bytes()).to_vec();
    let row = tx
        .query_opt(
            "UPDATE sequent_backend.manual_verification_issuance i
        SET render_started_at=clock_timestamp(), proof_sha256=$6
        WHERE tenant_id=$1 AND election_event_id=$2 AND voter_id=$3 AND document_id=$4
          AND secret_attributes=$5 AND authorized_at IS NOT NULL AND render_started_at IS NULL
          AND failed_at IS NULL AND (request_id IS NULL OR EXISTS (
            SELECT 1 FROM sequent_backend.signing_request r WHERE r.id=i.request_id
              AND r.action='authorize-manual-verification' AND r.status='executed'))
        RETURNING initiation_id, request_id",
            &[&tenant, &event, &voter, &doc, &secret_names, &hash],
        )
        .await?;
    let Some(row) = row else { return Ok(None) };
    let init = row.get(0);
    let req = row.get(1);
    check_requirement(tx, tenant, event, init, req).await?;
    Ok(Some(RenderPermit {
        initiation: init,
        proof,
        signed: req.is_some(),
    }))
}

/// The approval may have settled long before the requester returns or the voter
/// opens the document. A once-valid legacy approval cannot authorize a new
/// credential under a later hardware floor. Read under the current policy
/// lock; use the same frozen/current quorum checks as the signed executor.
async fn check_settled_authority(
    tx: &Transaction<'_>,
    req: &SigningRequestRow,
    init: Uuid,
) -> Result<()> {
    use crate::postgres::signing::{list_signing_approvals, SigningApprovalRow};
    use crate::services::signing::guard::effective_rule_in_mode;
    use crate::services::signing::operational_policy::local_scope::request_mode_and_latch;
    use crate::services::signing::operational_policy::OperationalSigningMode;
    use crate::services::signing::operational_quorum::has_operational_quorum;
    use sequent_core::signing::SigningRule;

    ensure!(
        req.status == SigningRequestStatus::Executed,
        "Authorization not settled"
    );
    verify_subject(tx, req, init).await?;
    let (mode, latch) = request_mode_and_latch(tx, req).await?;
    let current =
        effective_rule_in_mode(tx, req.tenant_id, req.election_event_id, ACTION, mode).await?;
    // A revised, still-required policy must authorize its own initiation.
    ensure!(
        !current.is_required() || current.revision == req.rule_revision,
        "Manual verification policy changed; start a new authorization"
    );
    let frozen: SigningRule = serde_json::from_value(req.rule_snapshot.clone())?;
    ensure!(
        frozen.action == ACTION
            && frozen.is_required()
            && frozen.validate().is_ok()
            && i32::from(frozen.required()) == req.required,
        "Invalid frozen verification rule"
    );
    let current_minimum = if current.is_required() {
        i64::from(current.required())
    } else {
        0
    };
    let approvals =
        list_signing_approvals(tx, req.tenant_id, req.election_event_id, req.id).await?;
    let distinct = approvals
        .iter()
        .map(|row| &row.user_id)
        .collect::<std::collections::HashSet<_>>();
    ensure!(
        distinct.len() == approvals.len()
            && i64::try_from(distinct.len())?
                >= i64::from(req.required).max(current_minimum).max(1),
        "Verification approval quorum is unavailable"
    );
    ensure!(
        latch.is_some() || !approvals.iter().any(SigningApprovalRow::is_direct_demo),
        "Verification approval scope is unavailable"
    );
    if mode == OperationalSigningMode::HsmRequired {
        ensure!(
            has_operational_quorum(tx, req, &approvals, current_minimum).await?,
            "Current hardware approvals are required for manual verification"
        );
    }
    Ok(())
}

async fn check_requirement(
    tx: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    init: Uuid,
    req: Option<Uuid>,
) -> Result<()> {
    if let Some(req) = req {
        let r = get_signing_request(tx, tenant, event, req)
            .await?
            .context("Signing request unavailable")?;
        check_settled_authority(tx, &r, init).await?;
    } else {
        ensure!(
            !is_required(tx, tenant, event, ACTION).await?,
            "Manual verification requires authorization"
        );
    }
    Ok(())
}

pub async fn finish_render(
    tx: &Transaction<'_>,
    permit: &RenderPermit,
    success: bool,
) -> Result<()> {
    let sql = if success {
        "UPDATE sequent_backend.manual_verification_issuance SET ready_at=COALESCE(ready_at,clock_timestamp())
          WHERE initiation_id=$1 AND proof_sha256=$2 AND minted_at IS NOT NULL AND failed_at IS NULL"
    } else {
        "UPDATE sequent_backend.manual_verification_issuance SET failed_at=clock_timestamp()
          WHERE initiation_id=$1 AND proof_sha256=$2 AND ready_at IS NULL"
    };
    ensure!(
        tx.execute(
            sql,
            &[
                &permit.initiation,
                &Sha256::digest(permit.proof.as_bytes()).to_vec()
            ]
        )
        .await?
            == 1,
        "Could not settle verification document"
    );
    Ok(())
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Issue,
    Redeem,
}

/// Called by the Keycloak realm's service account before signing a bearer
/// link and before mutating the account. Legacy unbound links are accepted
/// only while this event affirmatively needs no manual-verification quorum.
pub async fn authorize_token(
    tx: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    voter: &str,
    phase: Phase,
    init: Option<Uuid>,
    proof: Option<Uuid>,
) -> Result<Option<(Uuid, Option<Uuid>)>> {
    lock(tx, tenant, event).await?;
    ensure!(
        tx.query_opt(
            "SELECT 1 FROM sequent_backend.election_event WHERE tenant_id=$1 AND id=$2",
            &[&tenant, &event]
        )
        .await?
        .is_some(),
        "Unknown event"
    );
    let (init, proof) = match (init, proof) {
        (Some(i), Some(p)) => (i, p),
        (None, None) => {
            ensure!(
                !is_required(tx, tenant, event, ACTION).await?,
                "Signed authorization required"
            );
            return Ok(None);
        }
        _ => return Err(anyhow!("Incomplete authorization")),
    };
    let digest = Sha256::digest(proof.as_bytes()).to_vec();
    let row=tx.query_opt("SELECT request_id FROM sequent_backend.manual_verification_issuance WHERE initiation_id=$1 AND tenant_id=$2 AND election_event_id=$3 AND voter_id=$4
          AND proof_sha256=$5 AND failed_at IS NULL AND authorized_at IS NOT NULL FOR UPDATE",&[&init,&tenant,&event,&voter,&digest]).await?.context("Issuance not authorized")?;
    let request_id = row.try_get(0)?;
    check_requirement(tx, tenant, event, init, request_id).await?;
    let transition=match phase {
        Phase::Issue=>"UPDATE sequent_backend.manual_verification_issuance SET minted_at=clock_timestamp() WHERE initiation_id=$1 AND minted_at IS NULL
              AND render_started_at > clock_timestamp()-interval '10 minutes'",
        Phase::Redeem=>"UPDATE sequent_backend.manual_verification_issuance SET redeemed_at=clock_timestamp() WHERE initiation_id=$1
              AND ready_at IS NOT NULL AND redeemed_at IS NULL",
    };
    ensure!(
        tx.execute(transition, &[&init]).await? == 1,
        "Issuance is not in the required state"
    );
    Ok(Some((init, request_id)))
}

/// Whether the issuance ledger binds `doc` as a signed manual-verification
/// PDF. The ledger reserves the document id before the PDF exists, so this
/// binding, unlike the document's editable annotations, cannot be cleared.
pub async fn is_signed_issuance(tx: &Transaction<'_>, doc: Uuid) -> Result<bool> {
    Ok(tx
        .query_one(
            "SELECT EXISTS(SELECT FROM sequent_backend.manual_verification_issuance
              WHERE document_id=$1 AND request_id IS NOT NULL)",
            &[&doc],
        )
        .await?
        .get(0))
}

/// Whether `caller` may read `document` at all: any document but a signed
/// manual-verification PDF, which only its initiating operator may read. The
/// PDF is recognised by its `purpose` or by its issuance ledger binding.
pub async fn may_read_document(
    tx: &Transaction<'_>,
    document: &Document,
    caller: &SigningCaller,
) -> Result<bool> {
    let id = Uuid::parse_str(&document.id).ok();
    let signed = document.is_signed_manual_verification()
        || match id {
            Some(id) => is_signed_issuance(tx, id).await?,
            None => false,
        };
    match (signed, id) {
        (false, _) => Ok(true),
        (true, Some(id)) => may_download(tx, id, caller).await,
        (true, None) => Ok(false),
    }
}

/// A signed manual-verification PDF is a private handoff for the initiating
/// operator, not an ordinary report another document reader can retrieve.
pub async fn may_download(tx: &Transaction<'_>, doc: Uuid, caller: &SigningCaller) -> Result<bool> {
    let row=tx.query_opt("SELECT tenant_id, election_event_id, requester_id, post_id,
                 ready_at IS NOT NULL AS ready, initiation_id, request_id
          FROM sequent_backend.manual_verification_issuance WHERE document_id=$1 AND request_id IS NOT NULL",&[&doc]).await?;
    let Some(row) = row else { return Ok(false) };
    lock(tx, row.get("tenant_id"), row.get("election_event_id")).await?;
    let post = get_signing_post(
        tx,
        row.get("tenant_id"),
        row.get("election_event_id"),
        row.get("post_id"),
    )
    .await?
    .context("Post unavailable")?;
    if row.get::<_, String>("requester_id") != caller.user_id || !row.get::<_, bool>("ready") {
        return Ok(false);
    }
    let req = get_signing_request(
        tx,
        row.get("tenant_id"),
        row.get("election_event_id"),
        row.get("request_id"),
    )
    .await?
    .context("Authorization unavailable")?;
    if req.status != SigningRequestStatus::Executed {
        return Ok(false);
    }
    check_settled_authority(tx, &req, row.get("initiation_id")).await?;
    Ok(row.get::<_, String>("requester_id") == caller.user_id
        && row.get::<_, bool>("ready")
        && caller.roles.contains(
            &sequent_core::types::permissions::Permissions::VOTER_MANUALLY_VERIFY.to_string(),
        )
        && caller.reaches(post.permission_label.as_deref()))
}
