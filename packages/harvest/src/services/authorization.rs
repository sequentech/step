// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::Context;
use deadpool_postgres::Transaction;
use rocket::http::Status;
use rocket::response::status::Unauthorized;
use sequent_core::ballot::{VotingStatus, VotingStatusChannel};
use sequent_core::services::jwt::{decode_permission_labels, JwtClaims};
use sequent_core::types::ceremonies::TrusteeKeysCustody;
use sequent_core::types::hasura::core::Document;
use sequent_core::types::permissions::{Permissions, VoterPermissions};
use std::collections::HashSet;
use std::env;
use tracing::{error, info, instrument, warn};
use windmill::postgres::document::{
    get_document_post_scope, DocumentPostScope,
};
use windmill::postgres::election::{
    get_elections_permission_labels, ElectionPermissionLabel,
};
use windmill::postgres::keys_ceremony::{
    get_custody_permission_labels, CustodyPermissionLabels,
};
use windmill::postgres::tally_session::get_tally_session_by_id_if_exist;
use windmill::postgres::trustee::{get_trustees_by_name, trustee_custody};
use windmill::services::trustee_updates::{
    is_sealed_runner, TrusteeRunnerRequired,
};

pub use sequent_core::services::authorization::*;

const ELECTION_OUTSIDE_PERMISSION_LABELS: &str =
    "Election outside the user's permission labels";

/// The answer (403) to a document whose server-written rows give it no
/// consistent scope (see [`authorize_document_elections`]).
pub const DOCUMENT_OUTSIDE_ITS_EVENT: &str =
    "The document is not of the election event that lists it";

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

/// Refuses a document of elections (Posts) that the caller's permission
/// labels do not all reach, as Hasura hides those Posts' results rows.
///
/// The rows that only the server writes and that list the document are read
/// by tenant and document id, in every event of the tenant: the document
/// row's event (editable by admin-user) never decides whether they are read
/// or which of them count. Then:
///
/// - No row lists it and no tally row references it
///   ([`DocumentPostScope::Unlisted`]): the document is left as it was
///   before this check (LEGACY, documented on that variant).
/// - A legacy tally file that no row gives a Post
///   ([`DocumentPostScope::EventWide`]): only a caller whose labels reach
///   every election of the document's event gets it.
/// - The rows are of more than one event, or of another event than the
///   document row (or the row has none), or the document is a legacy tally
///   file of no event: refused with 403, as a document the caller cannot be
///   shown to reach. It is not a server fault, since an admin's edit of the
///   document row can cause it.
/// - Otherwise each Post they name must be among the document's event's
///   elections the caller may see: an id that is no election of the event
///   fails closed.
///
/// A failed lookup is a 500 and never opens the document.
pub async fn authorize_document_elections(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    document: &Document,
) -> Result<(), (Status, String)> {
    let scope = get_document_post_scope(
        tx,
        &claims.hasura_claims.tenant_id,
        &document.id,
        document.election_event_id.as_deref(),
    )
    .await
    .map_err(|error| (Status::InternalServerError, format!("{error:?}")))?
    .map_err(|error| {
        error!(document_id = %document.id, "Document refused: {error}");
        (Status::Forbidden, DOCUMENT_OUTSIDE_ITS_EVENT.to_string())
    })?;
    let election_ids = match scope {
        DocumentPostScope::Unlisted => return Ok(()),
        DocumentPostScope::Posts(ids) if ids.is_empty() => return Ok(()),
        DocumentPostScope::Posts(ids) => Some(ids),
        // A legacy tally file: every election of the event, labelled or not.
        DocumentPostScope::EventWide => None,
    };
    // The scope is of the document row's event, so it has one.
    let Some(event_id) = document.election_event_id.as_deref() else {
        return Err((
            Status::Forbidden,
            DOCUMENT_OUTSIDE_ITS_EVENT.to_string(),
        ));
    };
    let Some(election_ids) = election_ids else {
        let event_wide =
            authorize_election_permission_labels(tx, claims, event_id, None);
        return event_wide.await;
    };
    let permitted =
        explicit_participation_elections(tx, claims, event_id).await?;
    if election_ids.iter().all(|id| permitted.contains(id)) {
        Ok(())
    } else {
        warn_label_refusal(
            claims,
            event_id,
            Some(&election_ids),
            &format!(
                "document {} {ELECTION_OUTSIDE_PERMISSION_LABELS}",
                document.id
            ),
        );
        Err((
            Status::Forbidden,
            ELECTION_OUTSIDE_PERMISSION_LABELS.to_string(),
        ))
    }
}

/// The elections the caller's permission labels do not reach: the one rule
/// every permission-label refusal and the readiness pre-flight apply.
pub fn elections_outside_permission_labels<'a>(
    permission_labels: &PermissionLabels,
    elections: &'a [ElectionPermissionLabel],
) -> Vec<&'a ElectionPermissionLabel> {
    elections
        .iter()
        .filter(|election| {
            !permission_labels.allows(election.permission_label.as_deref())
        })
        .collect()
}

/// The 403 for elections outside the caller's permission labels. The message
/// starts with [`ELECTION_OUTSIDE_PERMISSION_LABELS`] and names each
/// unreachable election with its label, so an admin can see which election
/// (or which label) to fix.
fn elections_outside_labels(
    unreachable: &[&ElectionPermissionLabel],
) -> (Status, String) {
    let elections: Vec<String> = unreachable
        .iter()
        .map(|election| {
            format!(
                "{} (label {:?})",
                election.election_id,
                election.permission_label.as_deref().unwrap_or_default()
            )
        })
        .collect();
    let message = if elections.is_empty() {
        ELECTION_OUTSIDE_PERMISSION_LABELS.to_string()
    } else {
        format!(
            "{ELECTION_OUTSIDE_PERMISSION_LABELS}: {}",
            elections.join(", ")
        )
    };
    (Status::Forbidden, message)
}

/// Logs a permission-label refusal once, at warn level, with what it was
/// about. Never the token: only the ids, the refusal and the caller's labels.
pub(crate) fn warn_label_refusal(
    claims: &JwtClaims,
    election_event_id: &str,
    requested_election_ids: Option<&[String]>,
    reason: &str,
) {
    let held_labels = decode_permission_labels(claims);
    // Computed outside warn!: tracing evaluates a field only when a subscriber
    // listens, so inside it this line ran or not depending on the tests' timing.
    let roles = claims.hasura_claims.allowed_roles.len();
    warn!(
        tenant_id = %claims.hasura_claims.tenant_id,
        user_id = %claims.hasura_claims.user_id,
        election_event_id,
        requested_election_ids = ?requested_election_ids,
        held_labels = ?held_labels,
        roles,
        "Permission labels refused the request: {reason}"
    );
}

/// The elections of the event (every one of them) that the caller's
/// permission labels do not reach. Empty exactly when
/// [`authorize_election_permission_labels`] with `None` allows the event.
pub async fn event_elections_outside_permission_labels(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
) -> Result<Vec<ElectionPermissionLabel>, (Status, String)> {
    let elections = event_elections_permission_labels(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        None,
    )
    .await?;
    Ok(elections_outside_permission_labels(
        &PermissionLabels::from_claims(claims),
        &elections,
    )
    .into_iter()
    .cloned()
    .collect())
}

pub(crate) fn ensure_elections_permitted(
    permission_labels: &PermissionLabels,
    elections: &[ElectionPermissionLabel],
) -> Result<(), (Status, String)> {
    let unreachable =
        elections_outside_permission_labels(permission_labels, elections);
    if unreachable.is_empty() {
        Ok(())
    } else {
        Err(elections_outside_labels(&unreachable))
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

pub(crate) async fn event_elections_permission_labels(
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
    .inspect_err(|(_, reason)| {
        warn_label_refusal(claims, election_event_id, election_ids, reason)
    })
}

/// Like [`authorize_election_permission_labels`] for the given elections,
/// which must also all be elections of the event: an id that is not a UUID
/// or not an election of the event is a 400, never an empty check.
#[instrument(skip(hasura_transaction, claims))]
pub async fn authorize_event_election_permission_labels(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    election_ids: &[String],
) -> Result<(), (Status, String)> {
    let elections = ensure_event_elections(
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
    .inspect_err(|(_, reason)| {
        warn_label_refusal(
            claims,
            election_event_id,
            Some(election_ids),
            reason,
        )
    })
}

/// Refuses unless the given elections are all elections of the event of the
/// given tenant: an id that is not a UUID or not an election of the event is a
/// 400. Checks no permission labels; returns the elections with their labels.
pub async fn ensure_event_elections(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &[String],
) -> Result<Vec<ElectionPermissionLabel>, (Status, String)> {
    ensure_election_uuids(election_ids)?;
    let elections = event_elections_permission_labels(
        hasura_transaction,
        tenant_id,
        election_event_id,
        Some(election_ids),
    )
    .await?;
    ensure_elections_of_event(election_ids, &elections)?;
    Ok(elections)
}

/// Refuses the first given election id that is not a UUID.
fn ensure_election_uuids(
    election_ids: &[String],
) -> Result<(), (Status, String)> {
    match election_ids.iter().find(|id| {
        sequent_core::services::uuid_validation::parse_uuid_v4(id).is_err()
    }) {
        Some(id) => {
            Err((Status::BadRequest, format!("Invalid election ID {id:?}")))
        }
        None => Ok(()),
    }
}

/// Refuses requested elections that the event's lookup did not return.
fn ensure_elections_of_event(
    requested: &[String],
    found: &[ElectionPermissionLabel],
) -> Result<(), (Status, String)> {
    let missing: Vec<&str> = requested
        .iter()
        .filter(|id| !found.iter().any(|election| &election.election_id == *id))
        .map(String::as_str)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err((
            Status::BadRequest,
            format!(
                "Not an election of the election event: {}",
                missing.join(", ")
            ),
        ))
    }
}

/// Enabled only by the standalone demo media's shared runner profile.
/// An unexpected value fails closed rather than weakening Post isolation.
fn custody_requires_post_labels() -> bool {
    match env::var("TRUSTEE_CUSTODY_REQUIRE_POST_LABELS") {
        Err(env::VarError::NotPresent) => false,
        Ok(value) if value == "false" => false,
        _ => true,
    }
}

fn missing_custody_post() -> (Status, String) {
    (Status::Forbidden, "Trustee custody requires matching election permission labels for one Post".into())
}

fn one_custody_post<'a>(
    mut labels: impl Iterator<Item = Option<&'a str>>,
) -> Result<&'a str, (Status, String)> {
    let post = labels
        .next()
        .flatten()
        .filter(|label| !label.trim().is_empty())
        .ok_or_else(missing_custody_post)?;
    if labels.all(|label| label == Some(post)) {
        Ok(post)
    } else {
        Err(missing_custody_post())
    }
}

/// In the shared demo, an operator must choose an explicitly labelled
/// Post before creating any ceremony. In ordinary sites this adds no check.
pub async fn authorize_shared_custody_ceremony_creation(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event: &str,
    election: Option<&str>,
) -> Result<(), (Status, String)> {
    if !custody_requires_post_labels() {
        return Ok(());
    }
    let election = election.ok_or_else(missing_custody_post)?.to_owned();
    let elections = event_elections_permission_labels(
        tx,
        &claims.hasura_claims.tenant_id,
        event,
        Some(&[election]),
    )
    .await?;
    one_custody_post(
        elections
            .iter()
            .map(|election| election.permission_label.as_deref()),
    )?;
    ensure_elections_permitted(
        &PermissionLabels::from_claims(claims),
        &elections,
    )
    .inspect_err(|(_, reason)| warn_label_refusal(claims, event, None, reason))
}

fn member_belongs_to_custody_post(
    claims: &JwtClaims,
    post: &str,
) -> Result<(), (Status, String)> {
    let labels = decode_permission_labels(claims);
    if !labels.is_empty() && labels.iter().all(|label| label == post) {
        Ok(())
    } else {
        Err((
            Status::Forbidden,
            ELECTION_OUTSIDE_PERMISSION_LABELS.to_string(),
        ))
    }
}

async fn keys_custody_scope(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event: &str,
    ceremony: &str,
) -> Result<Option<CustodyPermissionLabels>, (Status, String)> {
    get_custody_permission_labels(
        tx,
        &claims.hasura_claims.tenant_id,
        event,
        ceremony,
    )
    .await
    .map_err(|error| {
        tracing::error!(%error, "Failed to read keys ceremony permissions");
        (
            Status::InternalServerError,
            "Could not check the keys ceremony's permission labels".to_string(),
        )
    })
}

fn keys_custody_post(
    scope: &CustodyPermissionLabels,
) -> Result<&str, (Status, String)> {
    let post =
        one_custody_post(scope.assigned.iter().map(|label| label.as_deref()))?;
    if matches!(scope.recorded.as_slice(), [recorded] if recorded == post) {
        Ok(post)
    } else {
        Err(missing_custody_post())
    }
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
    let Some(scope) =
        keys_custody_scope(tx, claims, election_event_id, keys_ceremony_id)
            .await?
    else {
        // A missing ceremony is reported by the route's normal not-found path.
        return Ok(());
    };
    if custody_requires_post_labels() {
        return member_belongs_to_custody_post(
            claims,
            keys_custody_post(&scope)?,
        );
    }
    let allowed = PermissionLabels::from_claims(claims);
    if scope
        .recorded
        .iter()
        .chain(scope.assigned.iter().flatten())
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

/// Shared demo trustees can contribute only to an explicit, single-Post
/// election selection and a keys ceremony that belongs to that same Post.
/// Keep existing general tally behavior outside this opt-in custody mode.
pub async fn authorize_tally_custody_permission_labels(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event: &str,
    tally: &str,
) -> Result<(), (Status, String)> {
    if !custody_requires_post_labels() {
        return authorize_tally_session_permission_labels(
            tx, claims, event, tally,
        )
        .await;
    }
    let tenant = &claims.hasura_claims.tenant_id;
    let Some(tally_session) =
        get_tally_session_by_id_if_exist(tx, tenant, event, tally)
            .await
            .map_err(|error| {
                (Status::InternalServerError, format!("{error:?}"))
            })?
    else {
        return Ok(());
    };
    let ids = tally_session
        .election_ids
        .as_deref()
        .ok_or_else(missing_custody_post)?;
    let elections =
        event_elections_permission_labels(tx, tenant, event, Some(ids)).await?;
    if elections.len() != ids.len() {
        return Err(missing_custody_post());
    }
    let post = one_custody_post(
        elections
            .iter()
            .map(|election| election.permission_label.as_deref()),
    )?;
    let keys =
        keys_custody_scope(tx, claims, event, &tally_session.keys_ceremony_id)
            .await?
            .ok_or_else(missing_custody_post)?;
    if keys_custody_post(&keys)? != post {
        return Err(missing_custody_post());
    }
    member_belongs_to_custody_post(claims, post)
}

#[cfg(test)]
mod shared_trustee_custody_tests {
    use super::*;

    #[test]
    fn a_member_must_have_only_the_post_label_for_their_custody() {
        let base =
            crate::test_claims::Claims::new("fixture-tenant", "fixture-user");
        for labels in [&[][..], &["post-b"][..], &["post-a", "post-b"][..]] {
            assert!(member_belongs_to_custody_post(
                &crate::test_claims::Claims::new(
                    "fixture-tenant",
                    "fixture-user"
                )
                .permission_labels(labels)
                .build(),
                "post-a"
            )
            .is_err());
        }
        assert_eq!(
            member_belongs_to_custody_post(
                &base.permission_labels(&["post-a"]).build(),
                "post-a"
            ),
            Ok(())
        );
    }

    #[test]
    fn shared_custody_requires_one_assigned_post() {
        assert_eq!(
            one_custody_post([Some("post-a"), Some("post-a")].into_iter()),
            Ok("post-a")
        );
        for labels in [
            vec![],
            vec![None],
            vec![Some(" ")],
            vec![Some("post-a"), None],
            vec![Some("post-a"), Some("post-b")],
        ] {
            assert_eq!(
                one_custody_post(labels.into_iter()),
                Err(missing_custody_post())
            );
        }
        for labels in [
            vec![],
            vec!["post-b".into()],
            vec!["post-a".into(), "post-b".into()],
        ] {
            let scope = CustodyPermissionLabels {
                recorded: labels,
                assigned: vec![Some("post-a".into())],
            };
            assert_eq!(keys_custody_post(&scope), Err(missing_custody_post()));
        }
        let scope = CustodyPermissionLabels {
            recorded: vec!["post-a".into()],
            assigned: vec![Some("post-a".into())],
        };
        assert_eq!(keys_custody_post(&scope), Ok("post-a"));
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
    fn the_preflight_lists_exactly_what_the_refusal_refuses() {
        let elections = event();
        for held in [r#"{}"#, r#"{"north"}"#, r#"{"north","south"}"#] {
            let held = labels(held);
            let outside =
                elections_outside_permission_labels(&held, &elections);
            assert_eq!(
                outside.is_empty(),
                ensure_elections_permitted(&held, &elections).is_ok()
            );
            // An unlabelled election is open to every admin.
            assert!(outside.iter().all(|e| e.permission_label.is_some()));
        }
        let outside = elections_outside_permission_labels(
            &labels(r#"{"north"}"#),
            &elections,
        );
        assert_eq!(
            outside
                .iter()
                .map(|e| e.election_id.as_str())
                .collect::<Vec<_>>(),
            ["south-1"]
        );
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
                    format!(
                        "{ELECTION_OUTSIDE_PERMISSION_LABELS}: south-1 (label \"south\")"
                    )
                ))
            );
        }
        assert!(
            ensure_elections_permitted(&labels("{}"), &event()[1..2]).is_err()
        );
    }

    /// meta#15614: an election-scoped check by a caller holding only that
    /// election's label passes, though other elections of the event have
    /// labels the caller lacks.
    #[test]
    fn one_election_needs_only_its_own_label() {
        let elections = event();
        let chosen = &elections[1..2];
        assert_eq!(
            ensure_elections_of_event(&["north-1".to_string()], chosen),
            Ok(())
        );
        assert_eq!(
            ensure_elections_permitted(&labels(r#"{"north"}"#), chosen),
            Ok(())
        );
        assert!(ensure_elections_permitted(
            &labels(r#"{"north"}"#),
            &elections
        )
        .is_err());
    }

    /// meta#15614: the 403 names every unreachable election and its label.
    #[test]
    fn the_refusal_names_each_unreachable_election_and_label() {
        let mut elections = event();
        elections.push(election("south-2", Some("south-TEST")));
        let (status, message) =
            ensure_elections_permitted(&labels(r#"{"north"}"#), &elections)
                .unwrap_err();
        assert_eq!(status, Status::Forbidden);
        assert!(message.starts_with(ELECTION_OUTSIDE_PERMISSION_LABELS));
        assert!(message.contains(r#"south-1 (label "south")"#), "{message}");
        assert!(
            message.contains(r#"south-2 (label "south-TEST")"#),
            "{message}"
        );
        assert!(!message.contains("north-1"), "{message}");
        assert!(!message.contains("open"), "{message}");
    }

    #[test]
    fn an_election_of_another_event_is_refused() {
        let (status, message) = ensure_elections_of_event(
            &["north-1".to_string(), "elsewhere".to_string()],
            &event()[1..2],
        )
        .unwrap_err();
        assert_eq!(status, Status::BadRequest);
        assert!(message.contains("elsewhere"), "{message}");
        assert!(!message.contains("north-1"), "{message}");
    }

    /// meta#15631: `ensure_event_elections`, which checks no labels (as for a
    /// super-admin reading another tenant's event), still refuses an election
    /// id that is not a UUID, or that the target tenant's event lookup did not
    /// return, with a 400.
    #[test]
    fn event_elections_are_checked_without_labels_too() {
        let id = "8b4f8f1e-3c3a-4b6e-9a43-0d7f5f5f2a10".to_string();
        assert_eq!(ensure_election_uuids(&[id.clone()]), Ok(()));
        for invalid in ["north", "", " "] {
            let (status, message) =
                ensure_election_uuids(&[id.clone(), invalid.to_string()])
                    .unwrap_err();
            assert_eq!(status, Status::BadRequest, "{invalid:?}");
            assert!(message.contains(&format!("{invalid:?}")), "{message}");
        }
        // The target tenant's event has no such election.
        let (status, message) =
            ensure_elections_of_event(&[id.clone()], &[]).unwrap_err();
        assert_eq!(status, Status::BadRequest);
        assert!(message.contains(&id), "{message}");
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

    /// One ovcs event (meta#15602): an official and a TEST election per
    /// Post, the TEST one labelled `test_label(post)`.
    fn posts_event(
        event: &str,
        test_label: impl Fn(&str) -> String,
    ) -> Vec<ElectionPermissionLabel> {
        ["BANGKOK", "CANBERRA", "HONGKONG", "MELBOURNE"]
            .into_iter()
            .flat_map(|post| {
                [
                    election(&format!("{event}-{post}"), Some(post)),
                    election(
                        &format!("{event}-{post}-test"),
                        Some(&test_label(post)),
                    ),
                ]
            })
            .collect()
    }

    /// Readiness (`routes::readiness::authorize_events`) checks the official
    /// and the tested event with this, each against the caller's labels. An
    /// admin holding only the Posts' labels is authorized on both once the
    /// TEST elections carry their Post's label (meta#15602); the legacy
    /// `<LABEL>-TEST` labels were the 403 seen on ovcs-server.
    #[test]
    fn readiness_authorizes_a_posts_admin_on_both_events_with_same_label_tests()
    {
        let admin = labels(r#"{"BANGKOK","CANBERRA","HONGKONG","MELBOURNE"}"#);
        for event in ["official", "final-test"] {
            let same = posts_event(event, |post| post.to_string());
            assert_eq!(ensure_elections_permitted(&admin, &same), Ok(()));
            let legacy = posts_event(event, |post| format!("{post}-TEST"));
            let refused = ensure_elections_permitted(&admin, &legacy);
            assert_eq!(
                refused.map_err(|(status, _)| status),
                Err(Status::Forbidden)
            );
        }
        // A user holding one Post's label (trustee3: BANGKOK) still may not
        // run an event-wide check.
        let one_post = labels(r#"{"BANGKOK"}"#);
        let same = posts_event("official", |post| post.to_string());
        assert!(ensure_elections_permitted(&one_post, &same).is_err());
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
    use sequent_core::services::jwt::{decode_permission_labels, JwtClaims};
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
