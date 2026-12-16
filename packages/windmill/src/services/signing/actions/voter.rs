// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Deciding a voter's application manually (`/change-application-status`):
//! approving it, or rejecting it. Both decisions are the one protected
//! action `approve-voter` (its id is kept for the requests and signatures
//! already made), with the same Post, signers and threshold.
//!
//! The request signs the application, its status, the registry record it is
//! matched to and the decision (for a rejection, its reason and message),
//! and with them what the panel shows: when the application was submitted,
//! why it needs a person and who the registry record is. It is scoped to
//! the Post the application's area votes in (`choose_post`: refused as
//! `ambiguous-post` when the area votes in several Posts and the
//! application's label doesn't say which; an official and a TEST election on
//! the area are one Post), one request per application: a newer decision
//! (another registry record, or the other decision) replaces the waiting one
//! (PayloadChanged). Rejections the enrollment matrix makes on its own don't
//! come here and need no signatures.

use super::{event_ids, gate, refuse, subject_of, EffectProgress};
use crate::postgres::signing::{
    get_signing_request, list_waiting_signing_requests, lock_signing_event,
    lock_waiting_signing_request, SigningApprovalRow, SigningRequestRow,
};
use crate::postgres::signing_actions::{
    annotate_application, get_application_for_signing, posts_of_area, registry_user_names,
    ApplicationForSigning, AreaElection,
};
use crate::services::application::{confirm_application, get_group_names, reject_application};
use crate::services::database::{get_keycloak_pool, try_get_keycloak_pool};
use crate::services::messaging::insights::support_reference;
use crate::services::post_scope::{post_key, post_label};
use crate::services::signing::guard::{GuardOutcome, GuardRequest, RequestScope};
use crate::services::signing::log::StepSubject;
use crate::services::signing::requests::cancel_request;
use crate::services::signing::{InvalidReason, SigningCaller, SigningError, SigningResult};
use crate::services::users::check_is_user_verified;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use deadpool_postgres::Transaction;
use sequent_core::services::keycloak::{get_event_realm, get_tenant_realm};
use sequent_core::signing::{ApplicationDecision, CancelReason, SigningAction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::time::Duration;
use tracing::warn;
use uuid::Uuid;

/// How long a log step waits for Keycloak to name the voter it is about.
const VOTER_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

/// What an approve-voter request signs: an approval or a rejection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoterApprovalSubject {
    pub application_id: String,
    /// The registry record (the voter's account) the application is
    /// matched to; for a rejection, the one the request named, often none.
    pub applicant_registry_id: String,
    pub decision: ApplicationDecision,
    /// Why the application is rejected. Only a rejection carries it (and its
    /// message), so an approval signs what it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_reason: Option<String>,
    /// The rejection's message to the applicant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejection_message: Option<String>,
    /// The application's status when the request started.
    pub status: String,
    /// The day the application was submitted (YYYY-MM-DD, UTC).
    pub submitted_at: String,
    /// Why no automatic match was made, as the verification recorded it.
    pub reason: String,
    /// The registry record: "Last, First (username)".
    pub registry_record: String,
}

/// What an approve-voter request signs, `None` for any other request.
pub fn voter_approval(request: &SigningRequestRow) -> Option<VoterApprovalSubject> {
    if request.action != SigningAction::ApproveVoter {
        return None;
    }
    match subject_of(request) {
        Ok(subject) => Some(subject),
        Err(error) => {
            warn!(request_id = %request.id,
                "Could not read what an approve-voter request signs: {error:#}");
            None
        }
    }
}

/// What the steps of a voter approval log besides the request's details: the
/// application, and the support reference its voter was given for it.
pub fn approval_log_details(subject: &VoterApprovalSubject) -> Map<String, Value> {
    let mut details = Map::new();
    details.insert("application_id".into(), json!(subject.application_id));
    details.insert("decision".into(), json!(subject.decision.to_string()));
    if let Ok(application_id) = Uuid::parse_str(&subject.application_id) {
        details.insert(
            "support_reference".into(),
            json!(support_reference(&application_id)),
        );
    }
    details
}

/// The voter a voter approval admits, whom its steps' SYSTEM entries name:
/// the registry record it signs, with the username Keycloak has for it.
pub async fn admitted_voter(
    tenant_id: Uuid,
    election_event_id: Uuid,
    subject: &VoterApprovalSubject,
) -> StepSubject {
    let realm = get_event_realm(&tenant_id.to_string(), &election_event_id.to_string());
    let lookup = async {
        let mut client = try_get_keycloak_pool()
            .await?
            .get()
            .await
            .map_err(|error| anyhow!("Error getting the Keycloak client: {error:?}"))?;
        let transaction = client.transaction().await?;
        let names =
            registry_user_names(&transaction, &realm, &subject.applicant_registry_id).await?;
        transaction.rollback().await?;
        Ok::<_, anyhow::Error>(names.and_then(|(_, _, username)| username))
    };
    let username = match tokio::time::timeout(VOTER_LOOKUP_TIMEOUT, lookup).await {
        Ok(Ok(username)) => username,
        Ok(Err(error)) => {
            warn!(%tenant_id, %election_event_id,
                "Could not read the username of the voter a signing step is about: {error:#}");
            None
        }
        Err(_) => {
            warn!(%tenant_id, %election_event_id,
                "Timed out reading the username of the voter a signing step is about");
            None
        }
    };
    StepSubject {
        user_id: subject.applicant_registry_id.clone(),
        username,
    }
}

/// How a registry record reads.
pub fn registry_line(
    last_name: Option<&str>,
    first_name: Option<&str>,
    username: Option<&str>,
    fallback: &str,
) -> String {
    let name = [last_name, first_name]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    match (name.is_empty(), username.filter(|u| !u.is_empty())) {
        (false, Some(username)) => format!("{name} ({username})"),
        (false, None) => name,
        (true, Some(username)) => username.to_owned(),
        (true, None) => fallback.to_owned(),
    }
}

/// The election a request about a voter of an area is scoped to, among the
/// area's `elections`, given the application's `label` (`None` without one).
///
/// The area's elections may be one Post (an official election and its TEST
/// election, `post_scope`) or several. The label picks the Post when it
/// names one of them; otherwise the elections must be one Post. The request
/// is scoped to the Post's election carrying `label`, else the Post's own
/// label (the official election when the TEST one is `<LABEL>-TEST`), else
/// the first by id: always the same one, so a request can be checked again.
/// Every election of the Post is the voter's: the voter's area gives them.
pub fn choose_post(elections: &[AreaElection], label: Option<&str>) -> SigningResult<Uuid> {
    if elections.is_empty() {
        return Err(SigningError::bad_input(
            "The application's area takes part in no Post.",
        ));
    }
    let key = post_key(label);
    let of_label: Vec<&AreaElection> = elections
        .iter()
        .filter(|election| key.is_some() && post_key(election.permission_label.as_deref()) == key)
        .collect();
    let post: Vec<&AreaElection> = if of_label.is_empty() {
        elections.iter().collect()
    } else {
        of_label
    };
    let label_of_post = post_label(
        post.iter()
            .map(|election| election.permission_label.as_deref()),
    )
    .map_err(|_| {
        SigningError::invalid(
            InvalidReason::AmbiguousPost,
            "The application's area votes in more than one Post and its label doesn't say which.",
        )
    })?;
    let carrying = |wanted: Option<&str>| {
        post.iter()
            .filter(|election| wanted.is_some() && election.permission_label.as_deref() == wanted)
            .map(|election| election.id)
            .min()
    };
    Ok(carrying(label)
        .or_else(|| carrying(label_of_post.as_deref()))
        .or_else(|| post.iter().map(|election| election.id).min())
        .unwrap_or(elections[0].id))
}

/// What a person decides about an application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoterDecision {
    Approve,
    Reject {
        reason: Option<String>,
        message: Option<String>,
    },
}

impl VoterDecision {
    pub fn decision(&self) -> ApplicationDecision {
        match self {
            VoterDecision::Approve => ApplicationDecision::Approve,
            VoterDecision::Reject { .. } => ApplicationDecision::Reject,
        }
    }
}

/// The subject of deciding `application` as `registry_user_id`.
pub async fn voter_subject(
    keycloak_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    application: &ApplicationForSigning,
    registry_user_id: &str,
    decision: &VoterDecision,
) -> Result<VoterApprovalSubject> {
    let realm = get_event_realm(&tenant_id.to_string(), &election_event_id.to_string());
    // A rejection usually names no registry record.
    let names = if registry_user_id.trim().is_empty() {
        None
    } else {
        registry_user_names(keycloak_transaction, &realm, registry_user_id).await?
    };
    let (last, first, username) = names.unwrap_or((None, None, None));
    let (rejection_reason, rejection_message) = match decision {
        VoterDecision::Approve => (None, None),
        VoterDecision::Reject { reason, message } => (reason.clone(), message.clone()),
    };
    let reason = application
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get("manual_verify_reason"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok(VoterApprovalSubject {
        application_id: application.id.to_string(),
        applicant_registry_id: registry_user_id.to_owned(),
        decision: decision.decision(),
        rejection_reason,
        rejection_message,
        status: application.status.clone(),
        submitted_at: application.created_at.format("%Y-%m-%d").to_string(),
        reason,
        registry_record: registry_line(
            last.as_deref(),
            first.as_deref(),
            username.as_deref(),
            registry_user_id,
        ),
    })
}

/// Whether approving an application runs now; see [`gate_voter_decision`].
#[allow(clippy::too_many_arguments)]
pub async fn gate_voter_approval(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    application_id: &str,
    registry_user_id: &str,
) -> SigningResult<GuardOutcome> {
    gate_voter_decision(
        hasura_transaction,
        keycloak_transaction,
        caller,
        tenant_id,
        election_event_id,
        application_id,
        registry_user_id,
        &VoterDecision::Approve,
    )
    .await
}

/// Whether a person's decision about an application (approving or
/// rejecting it) runs now; see [`super::gate`]. Both decisions are the one
/// protected action, so they wait for the same signers; a newer decision
/// replaces a waiting one. A decision already signed and about to run
/// stands: a different decision is refused until it has run.
#[allow(clippy::too_many_arguments)]
pub async fn gate_voter_decision(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    application_id: &str,
    registry_user_id: &str,
    decision: &VoterDecision,
) -> SigningResult<GuardOutcome> {
    let Some((tenant_id, election_event_id)) = event_ids(tenant_id, election_event_id) else {
        return Ok(GuardOutcome::Proceed);
    };
    // Without required signatures gate() proceeds before building the
    // request: the caller must still see the application, as Hasura's row
    // filter on its permission label shows it.
    if caller.limited_to_posts() {
        let application = match Uuid::parse_str(application_id) {
            Ok(id) => {
                get_application_for_signing(hasura_transaction, tenant_id, election_event_id, id)
                    .await?
            }
            Err(_) => None,
        };
        // A labelled caller is refused when the application is unknown too.
        if !application.is_some_and(|application| {
            caller.reaches_voter([application.permission_label.as_deref()])
        }) {
            return Err(SigningError::Forbidden(
                "This application belongs to a Post you can't access.".into(),
            ));
        }
    }
    let outcome = gate(
        hasura_transaction,
        caller,
        SigningAction::ApproveVoter,
        tenant_id,
        election_event_id,
        || async move {
            let application_id = Uuid::parse_str(application_id)
                .map_err(|_| SigningError::bad_input("The application id is not a UUID."))?;
            let application = get_application_for_signing(
                hasura_transaction,
                tenant_id,
                election_event_id,
                application_id,
            )
            .await?
            .ok_or_else(|| SigningError::NotFound("There is no such application.".into()))?;
            let posts = match application.area_id {
                Some(area_id) => {
                    posts_of_area(hasura_transaction, tenant_id, election_event_id, area_id).await?
                }
                None => vec![],
            };
            let post = choose_post(&posts, application.permission_label.as_deref())?;
            let subject = voter_subject(
                keycloak_transaction,
                tenant_id,
                election_event_id,
                &application,
                registry_user_id,
                decision,
            )
            .await?;
            let subject = serde_json::to_value(subject).map_err(anyhow::Error::from)?;
            Ok(GuardRequest {
                action: SigningAction::ApproveVoter,
                scope: RequestScope {
                    tenant_id,
                    election_event_id,
                    election_id: Some(post),
                    area_id: application.area_id,
                    trustee_id: None,
                    subject_key: Some(application.id.to_string()),
                },
                subject,
                document: None,
                config_revision: None,
            })
        },
    )
    .await?;
    // The guard answers a request already signed and about to run, even
    // for another decision: that one stands, and this one is refused.
    if let GuardOutcome::SigningRequired(summary) = &outcome {
        let request =
            get_signing_request(hasura_transaction, tenant_id, election_event_id, summary.id)
                .await?;
        let decided = json!(decision.decision().to_string());
        if request.is_some_and(|request| request.subject.get("decision") != Some(&decided)) {
            return Err(SigningError::Conflict(
                "Another decision about this application is already signed and about to run."
                    .into(),
            ));
        }
    }
    Ok(outcome)
}

/// Cancels the request waiting to decide an application that is rejected
/// without signatures (PayloadChanged). See [`cancel_waiting_decisions`].
pub async fn cancel_for_rejection(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    application_id: &str,
) -> SigningResult<usize> {
    cancel_waiting_decisions(
        hasura_transaction,
        caller,
        tenant_id,
        election_event_id,
        application_id,
        "The application was rejected.",
    )
    .await
}

/// Cancels every request waiting to decide an application that was just
/// decided without signatures (PayloadChanged), so a waiting approval and a
/// rejection never both run. It takes the event's signing lock first, so
/// call it before the route takes any other lock.
pub async fn cancel_waiting_decisions(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    application_id: &str,
    note: &str,
) -> SigningResult<usize> {
    let Some((tenant_id, election_event_id)) = event_ids(tenant_id, election_event_id) else {
        return Ok(0);
    };
    lock_signing_event(hasura_transaction, tenant_id, election_event_id).await?;
    let waiting = list_waiting_signing_requests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        SigningAction::ApproveVoter,
    )
    .await?;
    let mut cancelled = 0;
    for candidate in waiting.iter().filter(|candidate| {
        candidate
            .subject
            .get("application_id")
            .and_then(Value::as_str)
            == Some(application_id)
    }) {
        if let Some(request) = lock_waiting_signing_request(
            hasura_transaction,
            tenant_id,
            election_event_id,
            SigningAction::ApproveVoter,
            &candidate.scope_key,
        )
        .await?
        {
            cancel_request(
                hasura_transaction,
                &request,
                CancelReason::PayloadChanged,
                caller.actor(),
                Some(note),
            )
            .await?;
            cancelled += 1;
        }
    }
    Ok(cancelled)
}

/// What approving a voter reaches outside the database: Keycloak, and the
/// messages that send the credentials.
#[async_trait]
pub trait VoterApprover: Send + Sync {
    /// Whether the registry record is already a verified voter.
    async fn is_verified(&self, realm: &str, user_id: &str) -> Result<bool>;

    /// The groups of the person approving, as the application records them.
    async fn group_names(&self, tenant_realm: &str, user_id: &str) -> Result<Vec<String>>;

    /// Confirms the application: updates the voter and sends the
    /// credentials.
    #[allow(clippy::too_many_arguments)]
    async fn confirm(
        &self,
        hasura_transaction: &Transaction<'_>,
        application_id: &str,
        tenant_id: &str,
        election_event_id: &str,
        registry_user_id: &str,
        admin_id: &str,
        admin_name: &str,
        group_names: &[String],
    ) -> Result<()>;

    /// Rejects the application: marks it rejected and sends the
    /// disapproval notice.
    #[allow(clippy::too_many_arguments)]
    async fn reject(
        &self,
        hasura_transaction: &Transaction<'_>,
        application_id: &str,
        tenant_id: &str,
        election_event_id: &str,
        registry_user_id: &str,
        admin_id: &str,
        rejection_reason: Option<String>,
        rejection_message: Option<String>,
        admin_name: &str,
        group_names: &[String],
    ) -> Result<()>;
}

/// Today's services.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeycloakVoterApprover;

#[async_trait]
impl VoterApprover for KeycloakVoterApprover {
    async fn is_verified(&self, realm: &str, user_id: &str) -> Result<bool> {
        let mut client = get_keycloak_pool()
            .await
            .get()
            .await
            .map_err(|error| anyhow!("Error getting the Keycloak client: {error:?}"))?;
        let transaction = client.transaction().await?;
        let verified = check_is_user_verified(&transaction, realm, user_id).await?;
        transaction.rollback().await?;
        Ok(verified)
    }

    async fn group_names(&self, tenant_realm: &str, user_id: &str) -> Result<Vec<String>> {
        get_group_names(tenant_realm, user_id).await
    }

    async fn confirm(
        &self,
        hasura_transaction: &Transaction<'_>,
        application_id: &str,
        tenant_id: &str,
        election_event_id: &str,
        registry_user_id: &str,
        admin_id: &str,
        admin_name: &str,
        group_names: &[String],
    ) -> Result<()> {
        confirm_application(
            hasura_transaction,
            application_id,
            tenant_id,
            election_event_id,
            registry_user_id,
            admin_id,
            admin_name,
            &group_names.to_vec(),
        )
        .await?;
        Ok(())
    }

    async fn reject(
        &self,
        hasura_transaction: &Transaction<'_>,
        application_id: &str,
        tenant_id: &str,
        election_event_id: &str,
        registry_user_id: &str,
        admin_id: &str,
        rejection_reason: Option<String>,
        rejection_message: Option<String>,
        admin_name: &str,
        group_names: &[String],
    ) -> Result<()> {
        reject_application(
            hasura_transaction,
            application_id,
            tenant_id,
            election_event_id,
            registry_user_id,
            admin_id,
            rejection_reason,
            rejection_message,
            admin_name,
            &group_names.to_vec(),
        )
        .await?;
        Ok(())
    }
}

/// The effect of a signed voter decision. An approval: once the application
/// is as it was signed and its registry record not verified yet, the person
/// who started it confirms it (and is its verifier), which issues the
/// voter's credentials. A rejection: once the application is as it was
/// signed, the person who started it rejects it with the signed reason and
/// message, which sends the disapproval notice. Either way the application
/// keeps the signing request and its signers.
pub async fn approve(
    hasura_transaction: &Transaction<'_>,
    request: &SigningRequestRow,
    approvals: &[SigningApprovalRow],
    voters: &dyn VoterApprover,
    progress: &EffectProgress,
) -> Result<Value> {
    let subject: VoterApprovalSubject = subject_of(request)?;
    let application_id = Uuid::parse_str(&subject.application_id)?;
    let application = get_application_for_signing(
        hasura_transaction,
        request.tenant_id,
        request.election_event_id,
        application_id,
    )
    .await?
    .ok_or_else(|| refuse("application-missing", "The application no longer exists."))?;
    if application.status != subject.status {
        return Err(refuse(
            "application-changed",
            format!(
                "The application is {} now, not {}.",
                application.status, subject.status
            ),
        ));
    }
    let tenant_id = request.tenant_id.to_string();
    let election_event_id = request.election_event_id.to_string();
    let rejecting = subject.decision == ApplicationDecision::Reject;
    if !rejecting
        && voters
            .is_verified(
                &get_event_realm(&tenant_id, &election_event_id),
                &subject.applicant_registry_id,
            )
            .await?
    {
        return Err(refuse(
            "already-verified",
            "The registry record is already an approved voter.",
        ));
    }
    let group_names = voters
        .group_names(&get_tenant_realm(&tenant_id), &request.requested_by)
        .await?;
    let mut signers: Vec<&str> = approvals
        .iter()
        .map(|approval| approval.username.as_str())
        .collect();
    signers.sort();
    annotate_application(
        hasura_transaction,
        request.tenant_id,
        request.election_event_id,
        application_id,
        &json!({
            "signing_request_id": request.id,
            "signing_code": request.code,
            "signed_by": signers,
        }),
    )
    .await?;
    let admin_name = request
        .requested_by_name
        .clone()
        .unwrap_or_else(|| request.requested_by_username.clone());
    progress.reach_outside();
    if rejecting {
        voters
            .reject(
                hasura_transaction,
                &subject.application_id,
                &tenant_id,
                &election_event_id,
                &subject.applicant_registry_id,
                &request.requested_by,
                subject.rejection_reason.clone(),
                subject.rejection_message.clone(),
                &admin_name,
                &group_names,
            )
            .await?;
        return Ok(json!({
            "application_id": subject.application_id,
            "decision": subject.decision.to_string(),
        }));
    }
    voters
        .confirm(
            hasura_transaction,
            &subject.application_id,
            &tenant_id,
            &election_event_id,
            &subject.applicant_registry_id,
            &request.requested_by,
            &admin_name,
            &group_names,
        )
        .await?;
    Ok(json!({
        "application_id": subject.application_id,
        "applicant_registry_id": subject.applicant_registry_id,
    }))
}
