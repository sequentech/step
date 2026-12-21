// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::audit;
use crate::services::authorization::authorize;

use sequent_core::services::connection;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::Permissions;
use sequent_core::types::scheduled_event::*;
use sequent_core::types::templates::{AudienceSelection, SendTemplateBody};

use anyhow::Result;
use rocket::http::Status;
use rocket::response::Debug;
use rocket::serde::json::Json;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;
use uuid::Uuid;
use windmill::postgres::election::{get_election_area_links, ElectionAreaLink};
use windmill::postgres::messaging::record_bulk_send_with_participation;
use windmill::postgres::scheduled_event::is_lockdown_processor;
use windmill::services::database::get_hasura_pool;
use windmill::services::electoral_log::{
    post_voter_secret_attribute_audit, ElectoralLogAdminContext,
    VoterSecretAttributeAction, VoterSecretAttributeAudit,
};
use windmill::services::signing::SigningCaller;
use windmill::services::users::{bulk_send_election_areas, ElectionArea};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

use crate::services;

#[derive(Deserialize, Debug, Clone)]
pub struct CreateEventBody {
    pub tenant_id: String,
    pub election_event_id: Option<String>,
    pub event_processor: EventProcessors,
    pub cron_config: Option<String>,
    pub event_payload: Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CreateEventOutput {
    pub id: String,
}

/// The voters a send reaches ([`bulk_send_election_areas`]), with a refusal
/// as a 403. `links` are the elections of the event and their areas, `None`
/// for a send to the tenant's users.
fn send_voter_scope(
    caller: &SigningCaller,
    audience: Option<&AudienceSelection>,
    links: Option<&[ElectionAreaLink]>,
) -> Result<Option<Vec<ElectionArea>>, (Status, String)> {
    bulk_send_election_areas(caller, audience, links)
        .map_err(|refusal| (Status::Forbidden, refusal.to_string()))
}

/// [`send_voter_scope`] for the caller of a send.
async fn authorize_send_scope(
    input: &CreateEventBody,
    claims: &JwtClaims,
    payload: &SendTemplateBody,
) -> Result<Option<Vec<ElectionArea>>, (Status, String)> {
    let caller = SigningCaller::from_claims(claims);
    if !caller.limited_to_posts() {
        return Ok(None);
    }
    let links = match input.election_event_id.as_deref() {
        Some(event_id) => {
            let mut client =
                get_hasura_pool().await.get().await.map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!("Cannot read the send's scope: {error}"),
                    )
                })?;
            let tx = client.transaction().await.map_err(|error| {
                (
                    Status::InternalServerError,
                    format!("Cannot read the send's scope: {error}"),
                )
            })?;
            Some(
                get_election_area_links(
                    &tx,
                    &claims.hasura_claims.tenant_id,
                    event_id,
                )
                .await
                .map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!("Cannot read the elections' areas: {error:?}"),
                    )
                })?,
            )
        }
        None => None,
    };
    send_voter_scope(
        &caller,
        payload.audience_selection.as_ref(),
        links.as_deref(),
    )
}

/// Stores the send's payload as a stopped, archived `SEND_TEMPLATE`
/// scheduled event and returns the payload with its `send_id`.
async fn record_send(
    input: &CreateEventBody,
    claims: &JwtClaims,
    election_areas: Option<Vec<ElectionArea>>,
) -> Result<Value, (Status, String)> {
    let internal = |error: anyhow::Error| {
        tracing::error!("could not record the send: {error:#}");
        (
            Status::InternalServerError,
            "could not record the send".to_string(),
        )
    };
    let tenant_id = Uuid::parse_str(&input.tenant_id)
        .map_err(|_| (Status::BadRequest, "invalid tenant_id".to_string()))?;
    let election_event_id = input
        .election_event_id
        .as_deref()
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| {
            (Status::BadRequest, "invalid election_event_id".to_string())
        })?;
    let mut client = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|error| internal(anyhow::anyhow!("{error}")))?;
    let tx = client
        .transaction()
        .await
        .map_err(|error| internal(error.into()))?;
    // The send's row is an admin's: the audit log keeps it as theirs.
    audit::act_for(&tx, claims).await?;
    let body: SendTemplateBody =
        serde_json::from_value(input.event_payload.clone())
            .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let permitted_elections = if election_areas.is_some()
        || windmill::services::participation_authorization::needs_participation(
            &body,
        ) {
        let event_id = input.election_event_id.as_deref().ok_or_else(|| {
            (
                Status::BadRequest,
                "Participation audiences require an election event".into(),
            )
        })?;
        Some(
            crate::services::authorization::explicit_participation_elections(
                &tx, claims, event_id,
            )
            .await?,
        )
    } else {
        None
    };
    // Re-serialization removes client-supplied grant-like/unknown fields.
    let safe_payload =
        serde_json::to_value(&body).map_err(|error| internal(error.into()))?;
    let send_id = record_bulk_send_with_participation(
        &tx,
        &tenant_id,
        election_event_id.as_ref(),
        Some(&claims.hasura_claims.user_id),
        &safe_payload,
        permitted_elections,
        election_areas,
    )
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(|error| internal(error.into()))?;
    kick_audit_log_outbox();
    let mut payload = safe_payload;
    if let Some(object) = payload.as_object_mut() {
        object
            .insert("send_id".to_string(), Value::String(send_id.to_string()));
    }
    Ok(payload)
}

fn authorize_create_report(
    claims: &JwtClaims,
    input: &CreateEventBody,
) -> Result<(), (Status, String)> {
    authorize(
        claims,
        true,
        Some(input.tenant_id.clone()),
        vec![Permissions::REPORT_GENERATE],
    )
}

#[instrument(skip(claims, body))]
#[post("/scheduled-event", format = "json", data = "<body>")]
pub async fn create_scheduled_event(
    body: Json<CreateEventBody>,
    claims: JwtClaims,
) -> Result<Json<CreateEventOutput>, (Status, String)> {
    let mut input = body.into_inner();
    if is_lockdown_processor(&input.event_processor) {
        return Err((
            Status::BadRequest,
            "Use manage-election-dates to schedule an event-wide start or end of lockdown.".into(),
        ));
    }
    match input.event_processor.clone() {
        EventProcessors::SEND_TEMPLATE => {
            authorize(
                &claims,
                true,
                Some(input.tenant_id.clone()),
                vec![Permissions::NOTIFICATION_SEND],
            )?;
            let payload: SendTemplateBody = serde_json::from_value(
                input.event_payload.clone(),
            )
            .map_err(|error| {
                (
                    Status::BadRequest,
                    format!("Invalid send-template payload: {error}"),
                )
            })?;
            // Refused here, with a 400, rather than when the task runs.
            if let Some(reason) = payload.audience_refusal() {
                return Err((Status::BadRequest, reason.to_string()));
            }
            let election_areas =
                authorize_send_scope(&input, &claims, &payload).await?;
            if !payload.secret_attribute_names.is_empty() {
                authorize(
                    &claims,
                    true,
                    Some(input.tenant_id.clone()),
                    vec![Permissions::VOTER_SECRET_ATTRIBUTE_READ],
                )?;
                let election_event_id =
                    input.election_event_id.as_deref().ok_or_else(|| {
                        (
                            Status::BadRequest,
                            "Encrypted voter attributes require an election event"
                                .to_string(),
                        )
                    })?;
                post_voter_secret_attribute_audit(
                    &input.tenant_id,
                    election_event_id,
                    &ElectoralLogAdminContext::from_claims(&claims),
                    VoterSecretAttributeAction::Communication,
                    VoterSecretAttributeAudit {
                        voter_id: None,
                        voter_username: None,
                        attribute_names: &payload.secret_attribute_names,
                        document_id: None,
                    },
                )
                .await
                .map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!("Failed to record the secret-attribute electoral-log entry: {error:#}"),
                    )
                })?;
            }
            // What the administrator sent is kept, so a notice that fails
            // for a moment is sent again with that content, never with the
            // template as stored now. Its ID is the send's ID.
            input.event_payload =
                record_send(&input, &claims, election_areas).await?;
        }
        EventProcessors::CREATE_REPORT => {
            authorize_create_report(&claims, &input)?;
        }
        _ => {}
    };

    let element_id =
        services::worker::process_scheduled_event(input.clone(), claims)
            .await
            .map_err(|e| (Status::BadRequest, format!("{:?}", e)))?;

    Ok(Json(CreateEventOutput { id: element_id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::test_claims::{
        admin_claims, CALLER_TENANT_ID, OTHER_TENANT_ID,
    };

    fn create_report(tenant_id: &str) -> CreateEventBody {
        CreateEventBody {
            tenant_id: tenant_id.to_string(),
            election_event_id: Some("event".to_string()),
            event_processor: EventProcessors::CREATE_REPORT,
            cron_config: None,
            event_payload: Value::Null,
        }
    }

    #[test]
    fn create_report_rejects_tenant_other_than_callers() {
        let claims = admin_claims(CALLER_TENANT_ID, &["report-generate"]);
        let result =
            authorize_create_report(&claims, &create_report(OTHER_TENANT_ID));
        assert_eq!(result.unwrap_err().0, Status::Unauthorized);
    }

    #[test]
    fn create_report_requires_report_generate() {
        let claims = admin_claims(CALLER_TENANT_ID, &["admin-user"]);
        let result =
            authorize_create_report(&claims, &create_report(CALLER_TENANT_ID));
        assert_eq!(result.unwrap_err().0, Status::Unauthorized);
    }

    #[test]
    fn create_report_accepts_callers_tenant_with_report_generate() {
        let claims = admin_claims(CALLER_TENANT_ID, &["report-generate"]);
        assert!(authorize_create_report(
            &claims,
            &create_report(CALLER_TENANT_ID)
        )
        .is_ok());
    }
}

#[cfg(test)]
mod send_voter_scope_tests {
    use super::*;
    use crate::test_claims::Claims;

    fn sender(labels: &[&str]) -> SigningCaller {
        SigningCaller::from_claims(
            &Claims::new("tenant", "sender")
                .roles(["notification-send"])
                .permission_labels(labels)
                .build(),
        )
    }

    /// Two Posts, each with its election in its own area.
    fn links() -> Vec<ElectionAreaLink> {
        ["a", "b"]
            .into_iter()
            .map(|post| ElectionAreaLink {
                election_id: format!("election-{post}"),
                external_id: Some(format!("ELECTION-{post}")),
                permission_label: Some(format!("post-{post}")),
                area_id: Some(format!("area-{post}")),
            })
            .collect()
    }

    fn election_area(post: &str) -> ElectionArea {
        ElectionArea {
            area_id: format!("area-{post}"),
            election_alias: format!("ELECTION-{post}"),
        }
    }

    const EVENT_WIDE: [Option<AudienceSelection>; 4] = [
        Some(AudienceSelection::ALL_USERS),
        Some(AudienceSelection::VOTED),
        Some(AudienceSelection::NOT_VOTED),
        None,
    ];

    #[test]
    fn a_send_by_a_sender_reaching_every_post_keeps_to_the_event_level_list() {
        let expected = Some(vec![election_area("a"), election_area("b")]);
        for audience in EVENT_WIDE
            .iter()
            .chain([&Some(AudienceSelection::SELECTED)])
        {
            assert_eq!(
                send_voter_scope(
                    &sender(&["post-a", "post-b"]),
                    audience.as_ref(),
                    Some(&links())
                )
                .unwrap(),
                expected,
                "{audience:?}"
            );
        }
    }

    #[test]
    fn a_sender_missing_a_post_may_not_send_to_every_voter_of_the_event() {
        for audience in &EVENT_WIDE {
            let error = send_voter_scope(
                &sender(&["post-a"]),
                audience.as_ref(),
                Some(&links()),
            )
            .unwrap_err();
            assert_eq!(error.0, Status::Forbidden, "{audience:?}");
        }
    }

    #[test]
    fn a_send_to_selected_voters_keeps_to_the_senders_elections() {
        assert_eq!(
            send_voter_scope(
                &sender(&["post-a"]),
                Some(&AudienceSelection::SELECTED),
                Some(&links())
            )
            .unwrap(),
            Some(vec![election_area("a")])
        );
        assert_eq!(
            send_voter_scope(
                &sender(&["post-c"]),
                Some(&AudienceSelection::SELECTED),
                Some(&links())
            )
            .unwrap(),
            Some(vec![])
        );
    }

    #[test]
    fn a_labelled_sender_may_not_message_the_tenants_users() {
        for audience in EVENT_WIDE
            .iter()
            .chain([&Some(AudienceSelection::SELECTED)])
        {
            let error = send_voter_scope(
                &sender(&["post-a", "post-b"]),
                audience.as_ref(),
                None,
            )
            .unwrap_err();
            assert_eq!(error.0, Status::Forbidden, "{audience:?}");
        }
    }

    #[test]
    fn an_unlabelled_sender_is_unchanged() {
        for audience in EVENT_WIDE
            .iter()
            .chain([&Some(AudienceSelection::SELECTED)])
        {
            for event_links in [Some(links()), None] {
                assert_eq!(
                    send_voter_scope(
                        &sender(&[]),
                        audience.as_ref(),
                        event_links.as_deref()
                    )
                    .unwrap(),
                    None,
                    "{audience:?}"
                );
            }
        }
    }
}
