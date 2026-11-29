// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Context;
use deadpool_postgres::Transaction;
use rocket::http::Status;
use rocket::response::status::Unauthorized;
use sequent_core::ballot::{VotingStatus, VotingStatusChannel};
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::ceremonies::TrusteeKeysCustody;
use sequent_core::types::permissions::{Permissions, VoterPermissions};
use std::collections::HashSet;
use std::env;
use tracing::{error, info, instrument};
use windmill::postgres::election::{
    get_elections_permission_labels, ElectionPermissionLabel,
};
use windmill::postgres::keys_ceremony::get_custody_permission_labels;
use windmill::postgres::tally_session::get_tally_session_by_id_if_exist;
use windmill::postgres::trustee::{get_trustees_by_name, trustee_custody};
use windmill::services::trustee_updates::{
    is_sealed_runner, TrusteeRunnerRequired,
};

pub use sequent_core::services::authorization::*;

const ELECTION_OUTSIDE_PERMISSION_LABELS: &str =
    "Election outside the user's permission labels";

/// A bounded snapshot for queued work. Unlike list filters this never uses
/// None to mean all elections, since elections may be added before execution.
pub async fn explicit_participation_elections(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event_id: &str,
) -> Result<Vec<String>, (Status, String)> {
    let elections = event_elections_permission_labels(
        tx,
        &claims.hasura_claims.tenant_id,
        event_id,
        None,
    )
    .await?;
    let labels = PermissionLabels::from_claims(claims);
    Ok(elections
        .into_iter()
        .filter(|election| labels.allows(election.permission_label.as_deref()))
        .map(|election| election.election_id)
        .collect())
}

fn ensure_elections_permitted(
    permission_labels: &PermissionLabels,
    elections: &[ElectionPermissionLabel],
) -> Result<(), (Status, String)> {
    if elections.iter().all(|election| {
        permission_labels.allows(election.permission_label.as_deref())
    }) {
        Ok(())
    } else {
        Err((
            Status::Forbidden,
            ELECTION_OUTSIDE_PERMISSION_LABELS.to_string(),
        ))
    }
}

fn permitted_election_ids(
    permission_labels: &PermissionLabels,
    elections: &[ElectionPermissionLabel],
) -> Option<Vec<String>> {
    let permitted: Vec<String> = elections
        .iter()
        .filter(|election| {
            permission_labels.allows(election.permission_label.as_deref())
        })
        .map(|election| election.election_id.clone())
        .collect();
    (permitted.len() < elections.len()).then_some(permitted)
}

async fn event_elections_permission_labels(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: Option<&[String]>,
) -> Result<Vec<ElectionPermissionLabel>, (Status, String)> {
    get_elections_permission_labels(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_ids,
    )
    .await
    .map_err(|error| (Status::InternalServerError, format!("{error:?}")))
}

/// Refuses unless the caller's permission labels allow every given election
/// of the event, or every election of the event when `election_ids` is `None`.
#[instrument(skip(hasura_transaction, claims))]
pub async fn authorize_election_permission_labels(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    election_ids: Option<&[String]>,
) -> Result<(), (Status, String)> {
    let elections = event_elections_permission_labels(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        election_ids,
    )
    .await?;
    ensure_elections_permitted(
        &PermissionLabels::from_claims(claims),
        &elections,
    )
}

/// The trustee name identifies the runner, not the Post of the member using
/// it. Check the ceremony's election labels before showing its custody file,
/// queuing its check, or recording a member's approval.
#[instrument(skip(tx, claims))]
pub async fn authorize_keys_ceremony_permission_labels(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    keys_ceremony_id: &str,
) -> Result<(), (Status, String)> {
    let required = get_custody_permission_labels(
        tx,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        keys_ceremony_id,
    )
    .await
    .map_err(|error| {
        tracing::error!(%error, "Failed to read keys ceremony permissions");
        (
            Status::InternalServerError,
            "Could not check the keys ceremony's permission labels".to_string(),
        )
    })?;
    let allowed = PermissionLabels::from_claims(claims);
    if required
        .iter()
        .flatten()
        .all(|label| allowed.allows(Some(label)))
    {
        Ok(())
    } else {
        Err((
            Status::Forbidden,
            ELECTION_OUTSIDE_PERMISSION_LABELS.to_string(),
        ))
    }
}

/// Sealed trustees' human members use the custody routes; only their
/// server runners may see assigned protocol work, post to boards or report
/// a board result. Preserve existing browser and self-held trustee behavior.
pub async fn authorize_sealed_trustee_runner(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
) -> Result<(), (Status, String)> {
    let Some(name) = claims.trustee.as_deref() else {
        return Ok(());
    };
    if is_sealed_runner(claims, name) {
        return Ok(());
    }
    let unavailable = |error: anyhow::Error| {
        tracing::error!(%error, "Failed to read trustee custody mode");
        (
            Status::InternalServerError,
            "Could not check trustee custody mode".to_owned(),
        )
    };
    let trustees = get_trustees_by_name(
        tx,
        &claims.hasura_claims.tenant_id,
        &vec![name.to_owned()],
    )
    .await
    .map_err(unavailable)?;
    if let Some(trustee) = trustees.first() {
        if trustee_custody(trustee).map_err(unavailable)?
            == TrusteeKeysCustody::HSM_SEALED
        {
            return Err((Status::Forbidden, TrusteeRunnerRequired.to_string()));
        }
    }
    Ok(())
}

/// Refuses unless the caller's permission labels allow every election of the
/// tally session. A session that does not exist has no elections to protect:
/// the step that uses it reports it as missing.
#[instrument(skip(hasura_transaction, claims))]
pub async fn authorize_tally_session_permission_labels(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<(), (Status, String)> {
    let Some(tally_session) = get_tally_session_by_id_if_exist(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await
    .map_err(|error| (Status::InternalServerError, format!("{error:?}")))?
    else {
        return Ok(());
    };
    authorize_election_permission_labels(
        hasura_transaction,
        claims,
        election_event_id,
        tally_session.election_ids.as_deref(),
    )
    .await
}

/// Elections of the event the caller's permission labels allow, or `None`
/// when they allow all of them.
#[instrument(skip(hasura_transaction, claims))]
pub async fn permitted_event_election_ids(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<Vec<String>>, (Status, String)> {
    let elections = event_elections_permission_labels(
        hasura_transaction,
        tenant_id,
        election_event_id,
        None,
    )
    .await?;
    Ok(permitted_election_ids(
        &PermissionLabels::from_claims(claims),
        &elections,
    ))
}

/// The elections a read of the event's cast votes covers, scoped as Hasura
/// scoped the cast vote rows: `election_id` alone, refused unless the
/// caller's permission labels allow it, or else the elections the labels
/// allow (`None` when they allow all of them).
#[instrument(skip(hasura_transaction, claims))]
pub async fn cast_vote_read_elections(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    election_id: Option<&str>,
) -> Result<Option<Vec<String>>, (Status, String)> {
    match election_id {
        Some(election_id) => {
            let elections = vec![election_id.to_string()];
            authorize_election_permission_labels(
                hasura_transaction,
                claims,
                election_event_id,
                Some(&elections),
            )
            .await?;
            Ok(Some(elections))
        }
        None => {
            permitted_event_election_ids(
                hasura_transaction,
                claims,
                &claims.hasura_claims.tenant_id,
                election_event_id,
            )
            .await
        }
    }
}

#[cfg(test)]
mod permission_label_tests {
    use super::*;

    fn labels(permission_labels: &str) -> PermissionLabels {
        PermissionLabels::from_claims(
            &serde_json::from_value(serde_json::json!({
                "exp": 1, "iat": 0, "jti": "test", "iss": "test",
                "sub": "admin", "typ": "Bearer", "azp": "admin-portal",
                "acr": "1", "allowed-origins": [], "scope": "openid",
                "email_verified": false,
                "https://hasura.io/jwt/claims": {
                    "x-hasura-default-role": "admin-user",
                    "x-hasura-tenant-id": "tenant",
                    "x-hasura-user-id": "admin",
                    "x-hasura-allowed-roles": ["admin-user"],
                    "x-hasura-permission-labels": permission_labels
                }
            }))
            .unwrap(),
        )
    }

    fn election(id: &str, label: Option<&str>) -> ElectionPermissionLabel {
        ElectionPermissionLabel {
            election_id: id.to_string(),
            permission_label: label.map(str::to_string),
        }
    }

    fn event() -> Vec<ElectionPermissionLabel> {
        vec![
            election("open", None),
            election("north-1", Some("north")),
            election("south-1", Some("south")),
        ]
    }

    #[test]
    fn refuses_any_election_outside_the_permission_labels() {
        let north = labels(r#"{"north"}"#);
        assert_eq!(ensure_elections_permitted(&north, &event()[..2]), Ok(()));
        for elections in [&event()[..], &event()[2..]] {
            assert_eq!(
                ensure_elections_permitted(&north, elections),
                Err((
                    Status::Forbidden,
                    ELECTION_OUTSIDE_PERMISSION_LABELS.to_string()
                ))
            );
        }
        assert!(
            ensure_elections_permitted(&labels("{}"), &event()[1..2]).is_err()
        );
    }

    #[test]
    fn allows_events_whose_elections_are_all_permitted() {
        assert_eq!(
            ensure_elections_permitted(
                &labels(r#"{"north", "south"}"#),
                &event()
            ),
            Ok(())
        );
        assert_eq!(
            ensure_elections_permitted(&labels("{}"), &event()[..1]),
            Ok(())
        );
        assert_eq!(ensure_elections_permitted(&labels("{}"), &[]), Ok(()));
    }

    #[test]
    fn lists_permitted_elections_only_when_some_are_outside_the_labels() {
        assert_eq!(
            permitted_election_ids(&labels(r#"{"north"}"#), &event()),
            Some(vec!["open".to_string(), "north-1".to_string()])
        );
        assert_eq!(
            permitted_election_ids(&labels("{}"), &event()),
            Some(vec!["open".to_string()])
        );
        assert_eq!(
            permitted_election_ids(&labels(r#"{"north", "south"}"#), &event()),
            None
        );
        assert_eq!(permitted_election_ids(&labels("{}"), &event()[..1]), None);
    }
}

#[cfg(test)]
pub(crate) mod test_claims {
    use sequent_core::services::jwt::JwtClaims;
    use sequent_core::types::ceremonies::TrusteeKeysCustody;

    pub(crate) const CALLER_TENANT_ID: &str =
        "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
    pub(crate) const OTHER_TENANT_ID: &str =
        "b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43";

    pub(crate) fn admin_claims(tenant_id: &str, roles: &[&str]) -> JwtClaims {
        serde_json::from_value(serde_json::json!({
            "exp": 1, "iat": 0, "jti": "test", "iss": "test",
            "sub": "admin", "typ": "Bearer", "azp": "admin-portal",
            "acr": "1", "allowed-origins": [], "scope": "openid",
            "email_verified": false,
            "https://hasura.io/jwt/claims": {
                "x-hasura-default-role": "admin-user",
                "x-hasura-tenant-id": tenant_id,
                "x-hasura-user-id": "admin",
                "x-hasura-allowed-roles": roles
            }
        }))
        .expect("test claims must deserialize")
    }
}
