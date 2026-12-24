// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::types::*;
use crate::postgres::area::get_event_areas;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::election_event::update_election_event_annotations;
use crate::postgres::election_event::{get_all_tenant_election_events, ElectionEventDatafix};
use crate::services::consolidation::eml_generator::ValidateAnnotations;
use crate::services::electoral_log::ElectoralLog;
use crate::services::protocol_manager::get_event_board;
use crate::services::users::get_users_by_username;
use anyhow::{anyhow, Result};
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::{ExtApiName, ExtApiRequestDirection};
use sequent_core::ballot::Annotations;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::types::hasura::core::{Area, ElectionEvent};
use sequent_core::types::keycloak::{
    ATTR_RESET_VALUE, VOTED_CHANNEL, VOTED_CHANNEL_INTERNET_VALUE,
};
use std::collections::HashMap;
use tracing::{error, instrument, warn};
use uuid::Uuid;

/// Datafix annotations must never be published.
pub const DATAFIX_ANNOTATIONS_PREFIX: &str = "datafix:";
pub const DATAFIX_ID_KEY: &str = "datafix:id";
pub const DATAFIX_PSW_POLICY_KEY: &str = "datafix:password_policy";
pub const DATAFIX_VOTERVIEW_REQ_KEY: &str = "datafix:voterview_request";
/// Last `Sequence` (from a reconciliation file's `#META` line) actually applied
/// for this event — the monotonic gate against importing a stale file. Kept
/// per-provider under its own annotation key (like the three above), not a
/// dedicated `election_event` column, since a future non-Datafix voter
/// registry integration would need its own independent sequence, not share
/// this one.
pub const DATAFIX_LAST_APPLIED_SEQUENCE_KEY: &str = "datafix:last_applied_sequence";
/// Whether the most recent reconciliation apply had per-row failures. A true
/// value permits retrying that same Sequence; a successful apply clears it.
pub const DATAFIX_LAST_APPLY_HAD_FAILURES_KEY: &str = "datafix:last_apply_had_failures";
/// A `DatafixSetVotedConflictPolicy` value. When absent the event uses the
/// policy's default.
pub const DATAFIX_SET_VOTED_CONFLICT_POLICY_KEY: &str = "datafix:set_voted_conflict_policy";
/// Lifetime of the per-voter Datafix advisory lock. Must exceed the slowest
/// VoterView round-trip so the lock outlives an in-flight SOAP call.
pub const DATAFIX_VOTER_LOCK_SECS: i64 = 300;

/// Advisory-lock key that serializes all Datafix work for one
/// voter within an event — outbound `SetVoted`, disable-release, inbound
/// mark/unmark, and reconciliation apply all take this same lock, so none of
/// them can interleave for the same voter.
#[instrument(skip_all)]
pub fn datafix_voter_lock_key(tenant_id: &str, election_event_id: &str, voter_id: &Uuid) -> String {
    format!("datafix-voter-{tenant_id}-{election_event_id}-{voter_id}")
}

/// Strips Datafix annotations so they are not published. Takes the
/// annotations themselves, so it serves both a typed row and one held as JSON
/// in a publication payload.
pub fn remove_datafix_annotations(annotations: Option<&mut serde_json::Value>) {
    if let Some(serde_json::Value::Object(map)) = annotations {
        map.retain(|key, _| !key.starts_with(DATAFIX_ANNOTATIONS_PREFIX));
    }
}

/// Returns true if the voter is recorded as having voted via Sequent´s system -
/// this is if VOTED_CHANNEL attribute is set to VOTED_CHANNEL_INTERNET_VALUE.
/// A voter can hold a valid online ballot without it, so this is not a test
/// for the ballot itself.
#[instrument(skip_all)]
pub fn voted_via_internet(attributes: &HashMap<String, Vec<String>>) -> bool {
    match attributes.iter().find(|tupple| tupple.0.eq(VOTED_CHANNEL)) {
        Some((_, v)) => {
            matches!(v.last(), Some(channel) if channel.eq_ignore_ascii_case(VOTED_CHANNEL_INTERNET_VALUE))
        }
        None => false,
    }
}

/// Returns true if the voter has voted via a secondary channel, PAPER, PHONE, ETC -
/// this is if VOTED_CHANNEL attribute is set to anything else than Internet.
#[instrument(skip_all)]
pub fn voted_via_not_internet_channel(attributes: &HashMap<String, Vec<String>>) -> bool {
    match attributes.iter().find(|tupple| tupple.0.eq(VOTED_CHANNEL)) {
        Some((_, v)) => {
            matches!(v.last(), Some(channel) if !channel.eq_ignore_ascii_case(ATTR_RESET_VALUE) && !channel.eq_ignore_ascii_case(VOTED_CHANNEL_INTERNET_VALUE) && !channel.is_empty())
        }
        None => false,
    }
}
/// Gets the election_event_id and the DatafixAnnotations of the event that has the datafix id in its annotations.
#[instrument(skip(hasura_transaction))]
pub async fn get_event_id_and_datafix_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    requester_datafix_id: &str,
) -> Result<(String, DatafixAnnotations), DatafixError> {
    let election_events = get_all_tenant_election_events(hasura_transaction, tenant_id)
        .await
        .map_err(|err| {
            error!("Error getting election events: {err:?}");
            DatafixError::internal(format!("Error getting election events: {err}"))
        })?;

    let mut matching_events = find_events_by_datafix_id(&election_events, requester_datafix_id);

    // A Datafix id shared by several events is a configuration mistake that
    // makes the request impossible to attribute, so it is rejected instead of
    // silently served by whichever event happens to be found first.
    if matching_events.len() > 1 {
        let event_ids: Vec<String> = matching_events
            .into_iter()
            .map(|(event_id, _)| event_id)
            .collect();
        let error = ambiguous_datafix_id_error(requester_datafix_id, event_ids);
        error!("{}", error.detail);
        return Err(error);
    }

    matching_events.pop().ok_or_else(|| {
        warn!("Datafix annotations not found. Requested datafix ID: {requester_datafix_id}");
        DatafixError::new(
            DatafixErrorCode::EventNotFound,
            format!("Datafix event not found for datafix id {requester_datafix_id}"),
        )
    })
}

/// Every event whose `datafix:id` annotation matches the requester's, so the
/// caller can tell the single configured event from an ambiguous one. Events
/// without the Datafix marker, and those whose Datafix configuration does not
/// deserialize, are skipped.
#[instrument(skip(election_events))]
fn find_events_by_datafix_id(
    election_events: &[ElectionEventDatafix],
    requester_datafix_id: &str,
) -> Vec<(String, DatafixAnnotations)> {
    election_events
        .iter()
        .filter(|event| {
            event
                .0
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.get(DATAFIX_ID_KEY))
                .is_some()
        })
        .filter_map(|event| match event.get_annotations() {
            Ok(annotations) => Some((event.0.id.clone(), annotations)),
            Err(err) => {
                error!(
                    "Error deserializing datafix annotations of event {}: {err}",
                    event.0.id
                );
                None
            }
        })
        .filter(|(_, annotations)| requester_datafix_id.eq(&annotations.id))
        .collect()
}

/// The failure answered when several events are configured with the same
/// Datafix id: an internal error naming every event holding it, since the
/// misconfiguration is on the Sequent side and only an administrator can fix
/// it. The ids travel with the error so the failure is audited in every one
/// of those events.
#[instrument(skip_all)]
fn ambiguous_datafix_id_error(requester_datafix_id: &str, event_ids: Vec<String>) -> DatafixError {
    let detail = format!(
        "Datafix id {requester_datafix_id} is configured in {} election events ({}), so the target event is ambiguous",
        event_ids.len(),
        event_ids.join(", ")
    );
    DatafixError::ambiguous(detail, event_ids)
}

/// Composes WARD[-SCHOOLSUPPORT]-000 for Datafix API requests and
/// reconciliation. Missing or empty school support is omitted; the incoming
/// poll is ignored. All values are uppercased.
#[instrument(skip_all)]
pub(crate) fn compose_area_name(voter_info: &VoterInformationBody) -> String {
    let mut parts = vec![voter_info.ward.clone()];

    if let Some(schoolboard) = &voter_info.schoolboard {
        if !schoolboard.is_empty() {
            parts.push(schoolboard.clone());
        }
    }

    parts.push(DATAFIX_POLL.to_string());

    parts.join("-").to_uppercase()
}

/// An event area resolved from the ward, school support code and poll of a
/// Datafix request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedArea {
    pub id: String,
    pub name: String,
}

/// Returns the area matching the request. If it cannot find the area id by name returns an error.
/// Area names use WARD[-SCHOOLSUPPORT]-000, uppercased.
#[instrument(skip_all)]
pub async fn find_user_area_by_name(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_info: &VoterInformationBody,
) -> Result<ResolvedArea, DatafixError> {
    let event_areas = event_areas(hasura_transaction, tenant_id, election_event_id).await?;

    resolve_area_by_name(&event_areas, &compose_area_name(voter_info))
}

/// Resolves the request's area and, from the same areas fetch, the name of the
/// area the voter is leaving — Keycloak stores only the area id, so naming the
/// previous area in the electoral log needs the event's areas anyway. The
/// previous name is `None` when the voter had no area, or when its area is no
/// longer one of the event's (the entry still records the raw previous id).
#[instrument(skip_all)]
pub async fn find_user_area_and_previous_name(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_info: &VoterInformationBody,
    previous_area_id: Option<&str>,
) -> Result<(ResolvedArea, Option<String>), DatafixError> {
    let event_areas = event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let resolved_area = resolve_area_by_name(&event_areas, &compose_area_name(voter_info))?;
    let previous_area_name =
        previous_area_id.and_then(|area_id| area_name_by_id(&event_areas, area_id));

    Ok((resolved_area, previous_area_name))
}

#[instrument(skip(hasura_transaction))]
async fn event_areas(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<Area>, DatafixError> {
    get_event_areas(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|e| {
            error!("Error getting event areas: {e:?}");
            DatafixError::internal(format!("Error getting event areas: {e}"))
        })
}

/// Finds the area whose name matches the composed `Ward-SchoolSupportCode-Poll`.
#[instrument(skip(event_areas))]
fn resolve_area_by_name(
    event_areas: &[Area],
    area_concat: &str,
) -> Result<ResolvedArea, DatafixError> {
    event_areas
        .iter()
        .find(|area| {
            area.name
                .as_ref()
                .is_some_and(|name| name.as_str() == area_concat)
        })
        .map(|area| ResolvedArea {
            id: area.id.clone(),
            name: area_concat.to_string(),
        })
        .ok_or_else(|| {
            error!("Error. Area not found for {area_concat}");
            DatafixError::new(
                DatafixErrorCode::AreaNotFound,
                format!("Area not found for {area_concat}"),
            )
        })
}

/// The name of the event area with this id, `None` when the event has no such
/// area or the area has no name.
#[instrument(skip(event_areas))]
fn area_name_by_id(event_areas: &[Area], area_id: &str) -> Option<String> {
    event_areas
        .iter()
        .find(|area| area.id.eq(area_id))
        .and_then(|area| area.name.clone())
}

/// Get user id by username
#[instrument(skip(keycloak_transaction))]
pub async fn get_user_id(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    username: &str,
) -> Result<String, DatafixError> {
    let user_ids = get_users_by_username(keycloak_transaction, realm, username)
        .await
        .map_err(|e| {
            error!("Error getting users by username: {e:?}");
            DatafixError::internal(format!("Error getting users by username: {e}"))
        })?;

    match user_ids.len() {
        0 => {
            error!("Error getting users by username: Not Found");
            Err(DatafixError::new(
                DatafixErrorCode::VoterNotFound,
                "Voter not found",
            ))
        }
        1 => Ok(user_ids[0].clone()),
        _ => {
            error!("Error getting users by username: Multiple users Found");
            Err(DatafixError::internal(
                "Multiple users found for the username",
            ))
        }
    }
}

/// Get the ElectionEvent and check if its a datafix election event (has datafix:id annotations).
#[instrument(skip(hasura_transaction), err)]
pub async fn is_datafix_election_event_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<bool> {
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;

    Ok(datafix_annotations(&election_event)?.is_some())
}

/// Check if its a datafix election event (has datafix:id annotations).
#[instrument(skip(election_event))]
pub fn is_datafix_election_event(election_event: &ElectionEvent) -> bool {
    datafix_annotations(election_event).ok().flatten().is_some()
}

/// Returns `None` for an ordinary event and validates the full Datafix
/// configuration whenever the event contains the Datafix marker.
#[instrument(skip(election_event), err)]
pub fn datafix_annotations(election_event: &ElectionEvent) -> Result<Option<DatafixAnnotations>> {
    let is_configured = election_event
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get(DATAFIX_ID_KEY))
        .is_some();

    if !is_configured {
        return Ok(None);
    }

    ElectionEventDatafix(election_event.clone())
        .get_annotations()
        .map(Some)
        .map_err(|err| anyhow!("Invalid Datafix election event configuration: {err}"))
}

/// Stores the event's last applied Sequence and whether that apply had row
/// failures. Same-Sequence writes update the retry flag; moving backwards is
/// rejected. Read-modify-write of the whole
/// `annotations` blob, matching every other annotation writer in this codebase (e.g.
/// `update_election_event_sbei_users`) rather than a raw `jsonb_set`
/// compare-and-swap — reconciliation apply is an infrequent, deliberate admin
/// action, not a hot concurrent path.
#[instrument(skip(hasura_transaction), err)]
pub async fn set_datafix_reconciliation_state(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    sequence: i64,
    had_failures: bool,
) -> Result<()> {
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let annotations_value = election_event
        .annotations
        .clone()
        .ok_or_else(|| anyhow!("Missing election event annotations"))?;
    let mut annotations: Annotations = deserialize_value(annotations_value)?;

    let current: Option<i64> = annotations
        .get(DATAFIX_LAST_APPLIED_SEQUENCE_KEY)
        .and_then(|value| value.parse().ok());
    if current.is_some_and(|current| current > sequence) {
        return Err(anyhow!(
            "Cannot move Datafix reconciliation state backwards from Sequence {} to {sequence}",
            current.unwrap_or_default()
        ));
    }

    annotations.insert(
        DATAFIX_LAST_APPLIED_SEQUENCE_KEY.to_string(),
        sequence.to_string(),
    );
    annotations.insert(
        DATAFIX_LAST_APPLY_HAD_FAILURES_KEY.to_string(),
        had_failures.to_string(),
    );
    let annotations_value = serde_json::to_value(&annotations)?;
    update_election_event_annotations(
        hasura_transaction,
        tenant_id,
        election_event_id,
        annotations_value,
    )
    .await
}

#[instrument(skip_all, fields(direction = %direction), err)]
pub async fn post_operation_result_to_electoral_log(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    user_id: Option<&str>,
    username: Option<&str>,
    area_id: Option<&str>,
    direction: ExtApiRequestDirection,
    operation: String,
) -> Result<()> {
    let slug = std::env::var("ENV_SLUG").map_err(|err| anyhow!("Missing ENV_SLUG: {err}"))?;
    let board_name = get_event_board(tenant_id, election_event_id, &slug);
    let electoral_log = ElectoralLog::new(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        &board_name,
    )
    .await?;

    electoral_log
        .post_external_api_request(
            tenant_id.to_string(),
            election_event_id.to_string(),
            None,
            user_id.map(str::to_string),
            username.map(str::to_string),
            area_id.map(str::to_string),
            direction,
            ExtApiName::Datafix,
            operation,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn datafix_event(
        event_id: &str,
        annotations: Option<serde_json::Value>,
    ) -> ElectionEventDatafix {
        ElectionEventDatafix(ElectionEvent {
            id: event_id.to_string(),
            created_at: None,
            updated_at: None,
            labels: None,
            annotations,
            tenant_id: "tenant".to_string(),
            description: None,
            presentation: None,
            bulletin_board_reference: None,
            is_archived: false,
            voting_channels: None,
            status: None,
            user_boards: None,
            encryption_protocol: "protocol".to_string(),
            is_audit: None,
            audit_election_event_id: None,
            public_key: None,
            statistics: None,
            external_id: None,
            permission_label: None,
        })
    }

    fn datafix_annotations(datafix_id: &str) -> serde_json::Value {
        json!({
            DATAFIX_ID_KEY: datafix_id,
            DATAFIX_PSW_POLICY_KEY: r#"{"base":"password-only","size":6,"characters":"numeric"}"#,
            DATAFIX_VOTERVIEW_REQ_KEY: r#"{"url":"https://example.invalid","usr":"user","psw":"secret","county_mun":"county"}"#,
        })
    }

    fn datafix_annotations_with_policy(policy: &str) -> serde_json::Value {
        let mut annotations = datafix_annotations("datafix-id");
        annotations[DATAFIX_SET_VOTED_CONFLICT_POLICY_KEY] = json!(policy);
        annotations
    }

    #[test]
    fn set_voted_conflict_policy_defaults_to_hold_for_review() {
        let event = datafix_event("event", Some(datafix_annotations("datafix-id")));
        assert_eq!(
            event.get_annotations().unwrap().set_voted_conflict_policy,
            DatafixSetVotedConflictPolicy::HoldForReview
        );
    }

    #[test]
    fn set_voted_conflict_policy_reads_every_configured_value() {
        for (value, policy) in [
            (
                "validate-and-reconcile",
                DatafixSetVotedConflictPolicy::ValidateAndReconcile,
            ),
            (
                "hold-for-review",
                DatafixSetVotedConflictPolicy::HoldForReview,
            ),
            ("discard", DatafixSetVotedConflictPolicy::Discard),
        ] {
            let event = datafix_event("event", Some(datafix_annotations_with_policy(value)));
            assert_eq!(
                event.get_annotations().unwrap().set_voted_conflict_policy,
                policy,
                "{value}"
            );
        }
    }

    #[test]
    fn unknown_set_voted_conflict_policy_is_a_configuration_error() {
        let event = datafix_event("event", Some(datafix_annotations_with_policy("accept")));
        let err = event.get_annotations().unwrap_err();
        assert!(
            err.to_string()
                .contains(DATAFIX_SET_VOTED_CONFLICT_POLICY_KEY),
            "{err}"
        );
    }

    #[test]
    fn remove_datafix_annotations_keeps_only_non_datafix_keys() {
        let mut annotations = Some(json!({
            DATAFIX_ID_KEY: "event",
            DATAFIX_VOTERVIEW_REQ_KEY: "secret",
            DATAFIX_LAST_APPLIED_SEQUENCE_KEY: "3",
            "miru:election-event-id": "miru-event",
        }));

        remove_datafix_annotations(annotations.as_mut());

        assert_eq!(
            annotations,
            Some(json!({ "miru:election-event-id": "miru-event" }))
        );
    }

    #[test]
    fn remove_datafix_annotations_handles_missing_annotations() {
        let mut annotations: Option<serde_json::Value> = None;
        remove_datafix_annotations(annotations.as_mut());
        assert_eq!(annotations, None);
    }

    #[test]
    fn remove_datafix_annotations_leaves_non_object_values_untouched() {
        let mut annotations = Some(json!(["datafix:id"]));
        remove_datafix_annotations(annotations.as_mut());
        assert_eq!(annotations, Some(json!(["datafix:id"])));
    }

    #[test]
    fn finds_the_event_configured_with_the_requested_datafix_id() {
        let events = vec![
            datafix_event("event-1", Some(datafix_annotations("other-datafix-id"))),
            datafix_event("event-2", Some(datafix_annotations("requested-datafix-id"))),
            datafix_event("event-3", None),
        ];

        let matches = find_events_by_datafix_id(&events, "requested-datafix-id");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].0, "event-2");
        assert_eq!(matches[0].1.id, "requested-datafix-id");
    }

    #[test]
    fn finds_every_event_sharing_the_same_datafix_id() {
        let events = vec![
            datafix_event("event-1", Some(datafix_annotations("requested-datafix-id"))),
            datafix_event("event-2", Some(datafix_annotations("other-datafix-id"))),
            datafix_event("event-3", Some(datafix_annotations("requested-datafix-id"))),
        ];

        let event_ids: Vec<String> = find_events_by_datafix_id(&events, "requested-datafix-id")
            .into_iter()
            .map(|(event_id, _)| event_id)
            .collect();
        assert_eq!(event_ids, vec!["event-1", "event-3"]);
    }

    #[test]
    fn finds_no_event_when_none_carries_the_requested_datafix_id() {
        let events = vec![
            datafix_event("event-1", Some(datafix_annotations("other-datafix-id"))),
            datafix_event("event-2", None),
        ];

        assert!(find_events_by_datafix_id(&events, "requested-datafix-id").is_empty());
    }

    #[test]
    fn skips_events_whose_datafix_configuration_is_invalid() {
        let events = vec![
            datafix_event(
                "event-1",
                Some(json!({DATAFIX_ID_KEY: "requested-datafix-id"})),
            ),
            datafix_event("event-2", Some(datafix_annotations("requested-datafix-id"))),
        ];

        let matches = find_events_by_datafix_id(&events, "requested-datafix-id");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].0, "event-2");
    }

    #[test]
    fn ambiguous_datafix_id_error_names_every_event_holding_it() {
        let error = ambiguous_datafix_id_error(
            "requested-datafix-id",
            vec!["event-1".to_string(), "event-3".to_string()],
        );

        assert_eq!(error.code, DatafixErrorCode::InternalError);
        assert!(error.detail.contains("requested-datafix-id"), "{error}");
        assert!(error.detail.contains("event-1"), "{error}");
        assert!(error.detail.contains("event-3"), "{error}");
        assert_eq!(
            error.audit_scope,
            AuditScope::AmbiguousEvents(vec!["event-1".to_string(), "event-3".to_string()])
        );
    }

    fn area(area_id: &str, name: Option<&str>) -> Area {
        Area {
            id: area_id.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: name.map(str::to_string),
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        }
    }

    #[test]
    fn resolves_the_area_whose_name_matches_the_composed_one() {
        let areas = vec![
            area("area-1", Some("WARD-1")),
            area("area-2", None),
            area("area-3", Some("WARD-2-POLL-5")),
        ];

        let resolved = resolve_area_by_name(&areas, "WARD-2-POLL-5").expect("area not found");
        assert_eq!(resolved.id, "area-3");
        assert_eq!(resolved.name, "WARD-2-POLL-5");
    }

    #[test]
    fn rejects_a_composed_name_no_area_carries() {
        let areas = vec![area("area-1", Some("WARD-1"))];

        let error = resolve_area_by_name(&areas, "WARD-2").expect_err("unknown area accepted");
        assert_eq!(error.code, DatafixErrorCode::AreaNotFound);
    }

    #[test]
    fn names_the_previous_area_by_its_id() {
        let areas = vec![area("area-1", Some("WARD-1")), area("area-2", None)];

        assert_eq!(
            area_name_by_id(&areas, "area-1"),
            Some("WARD-1".to_string())
        );
        assert_eq!(area_name_by_id(&areas, "area-2"), None);
        assert_eq!(area_name_by_id(&areas, "area-unknown"), None);
    }

    fn voter_info(
        ward: &str,
        schoolboard: Option<&str>,
        poll: Option<&str>,
    ) -> VoterInformationBody {
        VoterInformationBody {
            voter_id: "voter-1".to_string(),
            ward: ward.to_string(),
            schoolboard: schoolboard.map(str::to_string),
            poll: poll.map(str::to_string),
            birthdate: None,
            enabled: None,
        }
    }

    #[test]
    fn poll_is_always_000_with_or_without_school_support() {
        for poll in [Some("017"), Some("000"), Some("NONE"), Some(""), None] {
            for school in [Some("Sb_2"), Some(""), None] {
                let info = voter_info("Ward-A", school, poll);
                let expected = if school == Some("Sb_2") {
                    "WARD-A-SB_2-000"
                } else {
                    "WARD-A-000"
                };
                assert_eq!(compose_area_name(&info), expected);
            }
        }
    }
}
