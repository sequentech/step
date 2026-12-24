// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Design Publish ([`SigningAction::PublishDesign`]): marks a generated
//! publication as the signed design, before the keys ceremony, **not for
//! voting**.
//!
//! It is signed by Publish's signers under Publish's rule, but it is its own
//! action over its own subject
//! ([`design_publication_subject`]), so its signatures never authorize a
//! Publish. It only sets the publication's design_published_* columns: it
//! never sets published_at, publishes no files, emits no ElectionPublished
//! and starts no lifecycle or enrollment sync. Voters never receive the
//! ballots, and nothing casts, opens or tallies them, until the normal
//! Publish, which still requires verified election keys.

use super::configuration::{
    canonical_text, ensure_no_newer_publication_is_being_signed, publication_refusal, target_key,
};
use super::{event_ids, gate, refuse, refuse_with_reasons, EffectProgress};
use crate::postgres::ballot_publication::get_ballot_publication_by_id;
use crate::postgres::signing::SigningRequestRow;
use crate::postgres::trusted_write;
use crate::services::ballot_styles::ballot_publication::ensure_no_newer_publication_is_published;
use crate::services::ballot_styles::design_check::check_publication_designs;
use crate::services::ballot_styles::design_publication::design_publication_subject;
use crate::services::signing::guard::{GuardOutcome, GuardRequest, RequestScope};
use crate::services::signing::{InvalidReason, SigningCaller, SigningError, SigningResult};
use anyhow::Result;
use deadpool_postgres::Transaction;
use sequent_core::signing::SigningAction;
use sequent_core::types::hasura::core::BallotPublication;
use serde_json::{json, Value};
use uuid::Uuid;

const ACTION: SigningAction = SigningAction::PublishDesign;

/// What the signers of a Design Publish of `publication` approve, as of now.
async fn current_subject(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    publication: &BallotPublication,
) -> Result<Value> {
    if publication.deleted_at.is_some() {
        // Publishing a later one retires the earlier ones: say so.
        ensure_no_newer_publication_is_published(hasura_transaction, publication)
            .await
            .map_err(publication_refusal)?;
    }
    if !publication.is_generated.unwrap_or(false) || publication.deleted_at.is_some() {
        return Err(refuse(
            "publication-superseded",
            "Only a generated, current ballot publication can be design published.",
        ));
    }
    let check = check_publication_designs(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &publication.id,
    )
    .await?;
    design_publication_subject(
        check.as_ref(),
        &publication.id,
        publication.election_id.as_deref(),
    )
    .map_err(design_refusal)
}

/// A Design Publish its approval check refused, as a refusal that shows
/// people why.
pub(super) fn design_refusal(error: anyhow::Error) -> anyhow::Error {
    let reason = error.to_string();
    refuse_with_reasons("design-not-approved", reason.clone(), vec![reason])
}

/// Whether Design Publish can run now (`Proceed`, when Publish's rule needs
/// no signatures), else the signing request for the publication's design.
/// The caller has checked that `caller` may publish the publication (its
/// write permission and Post), as for Publish.
pub async fn gate_design_publication(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> SigningResult<GuardOutcome> {
    let (tenant, event) = event_ids(tenant_id, election_event_id)
        .ok_or_else(|| SigningError::bad_input("The tenant and event must be UUIDs."))?;
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?
    .ok_or_else(|| SigningError::NotFound("There is no such ballot publication.".into()))?;
    gate(
        hasura_transaction,
        caller,
        ACTION,
        tenant,
        event,
        || async move {
            let election_id = publication.election_id.as_deref();
            let scope = RequestScope {
                tenant_id: tenant,
                election_event_id: event,
                election_id: election_id.and_then(|id| Uuid::parse_str(id).ok()),
                area_id: None,
                trustee_id: None,
                subject_key: Some(format!("design:{}", target_key(election_id))),
            };
            ensure_no_newer_publication_is_being_signed(
                hasura_transaction,
                ACTION,
                &scope,
                &publication,
            )
            .await?;
            let subject = current_subject(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &publication,
            )
            .await
            .map_err(|error| SigningError::invalid(InvalidReason::Transition, error.to_string()))?;
            Ok(GuardRequest {
                action: ACTION,
                scope,
                subject,
                document: None,
                config_revision: None,
            })
        },
    )
    .await
}

/// Design publishes `ballot_publication_id`: checks it is still exactly what
/// `signed` approved (when signatures were needed), then records it once.
/// A repeat of a publication already design published changes nothing.
pub async fn design_publish(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    ballot_publication_id: &str,
    signed: Option<&Value>,
    by: &str,
    signing_request_id: Option<Uuid>,
) -> Result<Value> {
    let tenant = tenant_id.to_string();
    let event = election_event_id.to_string();
    let publication =
        get_ballot_publication_by_id(hasura_transaction, &tenant, &event, ballot_publication_id)
            .await?
            .ok_or_else(|| {
                refuse(
                    "publication-missing",
                    "The ballot publication no longer exists.",
                )
            })?;
    let current = current_subject(hasura_transaction, &tenant, &event, &publication).await?;
    if let Some(signed) = signed {
        if canonical_text(signed) != canonical_text(&current) {
            return Err(refuse(
                "payload-changed",
                "The publication's design changed since its Design Publish was signed.",
            ));
        }
    }
    let publication_id = Uuid::parse_str(&publication.id)?;
    trusted_write(hasura_transaction).await?;
    let recorded = hasura_transaction
        .execute(
            "UPDATE sequent_backend.ballot_publication
             SET design_published_at = clock_timestamp(),
                 design_published_by = $4,
                 design_signing_request_id = $5
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
               AND design_published_at IS NULL",
            &[
                &tenant_id,
                &election_event_id,
                &publication_id,
                &by,
                &signing_request_id,
            ],
        )
        .await?;
    Ok(json!({
        "ballot_publication_id": publication.id,
        "design_published": true,
        // Nothing was written when it already was: no second record.
        "already_design_published": recorded == 0,
        "for_voting": false,
        "design_digests": current["design_digests"],
    }))
}

/// The signed request's effect.
pub async fn execute(
    hasura_transaction: &Transaction<'_>,
    request: &SigningRequestRow,
    _progress: &EffectProgress,
) -> Result<Value> {
    let ballot_publication_id = request
        .subject
        .get("ballot_publication_id")
        .and_then(Value::as_str)
        .ok_or_else(|| refuse("payload-changed", "The request names no publication."))?
        .to_string();
    design_publish(
        hasura_transaction,
        request.tenant_id,
        request.election_event_id,
        &ballot_publication_id,
        Some(&request.subject),
        &request.requested_by,
        Some(request.id),
    )
    .await
}
