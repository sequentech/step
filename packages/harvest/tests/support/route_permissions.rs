// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Pin every guarded route's permissions from both sides. With its minimum
//! permissions a request must get past authorization and stop at the first
//! backend, which the isolated child process leaves unconfigured. With any one
//! of them removed it must get the route's current denial. A route that starts
//! requiring another permission fails the first check; one that stops
//! requiring a permission fails the second.

use super::{
    bearer, client, http, is_isolated_child, run_isolated,
    run_isolated_with_env, OTHER_TENANT_ID, SUPER_ADMIN_TENANT_ID, TENANT_ID,
    USER_ID,
};
use crate::test_claims::Claims;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use openssl::{
    bn::BigNumContext,
    ec::{EcGroup, EcKey, PointConversionForm},
    nid::Nid,
};
use rocket::http::{ContentType, Status};
use rocket::local::asynchronous::Client;
use sequent_core::election_config::webauthn_proof::{Roster, ROSTER_FORMAT};
use sequent_core::types::permissions::{Permissions, VoterPermissions};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

const EVENT_ID: &str = "test-event";
const AREA_ID: &str = "test-area";
const USERNAME: &str = "test-username";
const ROSTER_RP_ID: &str = "architect.example";
const ROSTER_ORIGIN: &str = "https://architect.example";

fn public_roster_fixture() -> (String, String) {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    let mut context = BigNumContext::new().unwrap();
    let mut keys = Vec::new();
    for (i, role) in ["approver", "approver", "final-signer"]
        .into_iter()
        .enumerate()
    {
        let public = EcKey::generate(&group)
            .unwrap()
            .public_key()
            .to_bytes(&group, PointConversionForm::UNCOMPRESSED, &mut context)
            .unwrap();
        keys.push(json!({
            "key": format!("00000000-0000-4000-8000-{i:012x}"),
            "credential_id": URL_SAFE_NO_PAD.encode([i as u8; 16]),
            "subject": format!("synthetic-official-{i}"),
            "role": role, "algorithm": "es256",
            "public_key": URL_SAFE_NO_PAD.encode(public),
            "record_sha256": "c".repeat(64),
        }));
    }
    let public = json!({
        "format": ROSTER_FORMAT, "tenant": TENANT_ID,
        "rp_id": ROSTER_RP_ID, "origins": [ROSTER_ORIGIN], "keys": keys,
    })
    .to_string();
    let digest = Roster::sha256(&public);
    (public, digest)
}
const VOTING_PORTAL_CLIENT: &str = "voting-portal";
// Some routes parse these ids as UUIDs before reaching a backend.
pub(super) const UUID_TENANT_ID: &str = "00000000-0000-0000-0000-00000000000a";
const UUID_EVENT_ID: &str = "00000000-0000-0000-0000-00000000000e";
const ELECTION_ID: &str = "00000000-0000-0000-0000-000000000001";
// Routes that check ids as version 4 UUIDs before reaching a backend.
const V4_EVENT_ID: &str = "00000000-0000-4000-8000-00000000000e";
const V4_ELECTION_ID: &str = "00000000-0000-4000-8000-000000000001";
// And some as version 4 UUIDs.
const UUID_V4_TENANT_ID: &str = "00000000-0000-4000-8000-00000000000a";
const UUID_V4_EVENT_ID: &str = "00000000-0000-4000-8000-00000000000e";
// A board name the platform mints.
const BOARD: &str = "dkg_d9792af071b849528aac94bc0fead5f7";
const PEM: &str =
    "-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----\n";

/// How a route answered: its status, and whether the body was JSON or the
/// plain text of a handler's `(Status, String)` error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reply {
    Json(Status),
    Text(Status),
    UnwrapFailure(&'static str),
}

/// The first backend call panicked and the catcher answered, or the route
/// mapped the failure to its own JSON error.
const BACKEND: Reply = Reply::Json(Status::InternalServerError);
/// The route mapped the backend failure to a plain-text error.
const BACKEND_TEXT: Reply = Reply::Text(Status::InternalServerError);
const BAD_REQUEST: Reply = Reply::Text(Status::BadRequest);
const UNAUTHORIZED: Reply = Reply::Text(Status::Unauthorized);
const UNAUTHORIZED_JSON: Reply = Reply::Json(Status::Unauthorized);
const FORBIDDEN: Reply = Reply::Text(Status::Forbidden);
const FORBIDDEN_JSON: Reply = Reply::Json(Status::Forbidden);

#[derive(Clone, Copy, Debug)]
enum Identity {
    /// An admin portal user of the fixture tenant.
    Admin,
    /// An admin who has just authenticated at the gold level.
    Gold,
    /// A just-authenticated ordinary Admin Portal operator.
    RosterOperator,
    /// A just-authenticated user with tenant permissions but no current admin membership.
    UnlistedRosterOperator,
    /// An admin of the super-admin tenant the child process configures.
    SuperAdmin,
    /// An admin of a tenant whose id is a UUID.
    UuidTenant,
    /// A voter of the fixture election, signed in to the voting portal.
    Voter,
    /// A voter whose event id is a UUID, as the privacy routes require.
    PrivacyVoter,
    /// A voter whose event and election ids are version 4 UUIDs, as the
    /// receipt route requires.
    V4Voter,
}

impl Identity {
    fn claims(self) -> Claims {
        let tenant_id = match self {
            Self::SuperAdmin => SUPER_ADMIN_TENANT_ID,
            Self::UuidTenant => UUID_TENANT_ID,
            _ => TENANT_ID,
        };
        let subject = match self {
            Self::UnlistedRosterOperator => {
                "edfc7aed-0ef3-4c54-a155-db2bb9c54d70"
            }
            Self::RosterOperator => "0490df33-69ca-42cd-927d-178341a0ad92",
            _ => USER_ID,
        };
        let claims = Claims::new(tenant_id, subject).username(USERNAME);
        match self {
            Self::Gold => claims
                .acr(&Permissions::GOLD.to_string())
                .auth_time(Utc::now().timestamp()),
            Self::RosterOperator | Self::UnlistedRosterOperator => {
                claims.auth_time(Utc::now().timestamp())
            }
            Self::Voter | Self::PrivacyVoter => claims
                .azp(VOTING_PORTAL_CLIENT)
                .area(AREA_ID)
                .election_event(if matches!(self, Self::PrivacyVoter) {
                    UUID_EVENT_ID
                } else {
                    EVENT_ID
                })
                .authorized_elections(&[ELECTION_ID]),
            Self::V4Voter => claims
                .azp(VOTING_PORTAL_CLIENT)
                .area(AREA_ID)
                .election_event(V4_EVENT_ID)
                .authorized_elections(&[V4_ELECTION_ID]),
            _ => claims,
        }
    }
}

const UNWRAP_PATH: &str = "/configuration-package-intake/unwrap";
const UNWRAP_ACTION_PATH: &str = "/unwrap-configuration-package";

struct Case {
    identity: Identity,
    path: &'static str,
    body: Value,
    permissions: Vec<String>,
    /// The answer with every permission in `permissions`.
    answer: Reply,
    /// The answer with any one of them removed.
    denied: Option<Reply>,
}

impl Case {
    async fn send(
        &self,
        client: &Client,
        permissions: &[String],
    ) -> Result<Reply, String> {
        let mut request = client
            .post(concrete(self.path))
            .header(ContentType::JSON)
            .header(bearer(&self.identity.claims().roles(permissions)))
            .body(self.body.to_string());
        // The direct package intake also needs the first-party transport
        // (403 before its permissions otherwise): loopback plain HTTP, same
        // origin, so these cases measure its permission guard.
        if self.path == UNWRAP_PATH {
            request = request
                .header(rocket::http::Header::new("Host", "localhost:3002"))
                .header(rocket::http::Header::new(
                    "Origin",
                    "http://localhost:3002",
                ))
                .header(rocket::http::Header::new(
                    "Sec-Fetch-Site",
                    "same-origin",
                ));
        }
        let response =
            tokio::time::timeout(Duration::from_secs(3), request.dispatch())
                .await
                .map_err(|_| "no answer within 3 s".to_string())?;
        let shape = reply(&response)?;
        if self.path == UNWRAP_ACTION_PATH && shape == Reply::Json(Status::Ok) {
            let body: Value = response.into_json().await.ok_or_else(|| {
                "unexpected unwrap action response".to_string()
            })?;
            return match body.get("failure").and_then(Value::as_str) {
                Some("decrypt") if body["sha256"].is_null() => {
                    Ok(Reply::UnwrapFailure("decrypt"))
                }
                Some("refused") if body["sha256"].is_null() => {
                    Ok(Reply::UnwrapFailure("refused"))
                }
                _ => Err("unexpected unwrap action result".into()),
            };
        }
        Ok(shape)
    }
}

/// A route path as a request URL: a dynamic `<id>` segment takes a UUID,
/// and `<board>` a board name.
pub(super) fn concrete(path: &str) -> String {
    path.replace("<id>", ELECTION_ID).replace("<board>", BOARD)
}

fn reply(
    response: &rocket::local::asynchronous::LocalResponse<'_>,
) -> Result<Reply, String> {
    let status = response.status();
    match response.content_type() {
        Some(media) if media == ContentType::JSON => Ok(Reply::Json(status)),
        Some(media) if media == ContentType::Plain => Ok(Reply::Text(status)),
        media => Err(format!("{status} with content type {media:?}")),
    }
}

/// One line per guarded route, or per request shape when a route's
/// permissions depend on the body: who calls it, the body, the minimum
/// permissions, the answer with them and the answer with one of them removed.
/// Routes without a permission to remove have no denial.
macro_rules! case {
    ($identity:ident, $path:literal, $body:tt, [$($permission:expr),+], $answer:expr, $denied:expr) => {
        Case {
            identity: Identity::$identity,
            path: $path,
            body: json!($body),
            permissions: vec![$($permission.to_string()),+],
            answer: $answer,
            denied: Some($denied),
        }
    };
    ($identity:ident, $path:literal, $body:tt, [], $answer:expr) => {
        Case {
            identity: Identity::$identity,
            path: $path,
            body: json!($body),
            permissions: vec![],
            answer: $answer,
            denied: None,
        }
    };
}

fn cases() -> Vec<Case> {
    use Permissions::*;
    use VoterPermissions::{ACK_SUPPORT_MATERIALS, CAST_VOTE};
    let (roster_json, roster_sha256) = public_roster_fixture();
    vec![
        case!(PrivacyVoter, "/audit-ballot", {"election_id": ELECTION_ID, "ballot_id": "FTBE-MHRX"}, [CAST_VOTE], BACKEND, UNAUTHORIZED),
        case!(PrivacyVoter, "/ballot-box-log", {"election_event_id": UUID_EVENT_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(PrivacyVoter, "/ballot-box-own", {"election_event_id": UUID_EVENT_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(PrivacyVoter, "/ballot-box-entry", {"election_event_id": UUID_EVENT_ID, "election_id": ELECTION_ID, "ballot_id": "FTBE-MHRX"}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(PrivacyVoter, "/ballot-box-keys", {"election_event_id": UUID_EVENT_ID, "election_id": ELECTION_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(Admin, "/ballot-box-entry", {"election_event_id": UUID_EVENT_ID, "election_id": ELECTION_ID, "ballot_id": "FTBE-MHRX"}, [LOGS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/ballot-box-keys", {"election_event_id": UUID_EVENT_ID, "election_id": ELECTION_ID}, [LOGS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/ballot-privacy-settings", {"election_event_id": UUID_EVENT_ID}, [ELECTION_EVENT_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/forensic-network-summary", {"election_event_id": UUID_EVENT_ID}, [FORENSIC_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/forensic-network-detail", {"election_event_id": UUID_EVENT_ID, "ip": "192.0.2.10"}, [FORENSIC_READ], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/privacy/sign-in-network", {"tenant_id": UUID_TENANT_ID, "election_event_id": UUID_EVENT_ID, "voter_id": USER_ID, "delivery_id": "test-signin", "occurred_at_ms": 1_800_000_000_000_i64}, [], UNAUTHORIZED_JSON),
        case!(PrivacyVoter, "/receipt-document", {"election_event_id": UUID_EVENT_ID, "document_id": ELECTION_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        // Granted, the admin still has to have signed in within five minutes.
        case!(UuidTenant, "/reset-tenant", {"tenant_id": UUID_TENANT_ID, "confirmation": "test"}, [TENANT_RESET], FORBIDDEN, UNAUTHORIZED),
        case!(Admin, "/resolve-voter-pseudonym", {"election_event_id": UUID_EVENT_ID, "pseudonym": "7QKM-2HXD", "reason": "investigation"}, [VOTER_PSEUDONYM_RESOLVE], BACKEND, UNAUTHORIZED),
        case!(Voter, "/acknowledge-support-materials", {"election_event_id": EVENT_ID, "document_ids": []}, [ACK_SUPPORT_MATERIALS], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/readiness-check", {"official_event_id": UUID_V4_EVENT_ID, "tested_event_id": "00000000-0000-4000-8000-00000000000f"}, [READINESS_CHECK], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/apply-schedule-recompute", {"election_event_id": UUID_EVENT_ID}, [SCHEDULED_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/export-schedule", {"election_event_id": UUID_EVENT_ID}, [SCHEDULED_EVENT_WRITE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/get-lifecycle-snapshots", {"election_event_id": UUID_EVENT_ID}, [ELECTION_EVENT_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/get-scheduled-outcomes", {"election_event_id": UUID_EVENT_ID}, [ELECTION_EVENT_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/import-schedule", {"election_event_id": UUID_EVENT_ID, "document_id": ELECTION_ID}, [SCHEDULED_EVENT_WRITE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/preview-schedule-import", {"election_event_id": UUID_EVENT_ID, "document_id": ELECTION_ID}, [SCHEDULED_EVENT_WRITE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/preview-scheduled-outcome-change", {"election_event_id": UUID_EVENT_ID, "change": {"policies": {"initialization_scope": "post", "unsigned_scheduled_close": "refuse"}}}, [ELECTION_EVENT_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/save-lifecycle-policies", {"election_event_id": UUID_EVENT_ID, "policies": {"initialization_scope": "post-and-country", "unsigned_scheduled_close": "refuse"}}, [ELECTION_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/applications/support-reference", {"election_event_id": UUID_EVENT_ID, "reference": "65SR-MSSD"}, [APPLICATION_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/apply-reconciliation-changes", {"election_event_id": EVENT_ID, "diff_document_id": "test-document"}, [ELECTION_EVENT_VOTER_LIST_SYNC], BACKEND, FORBIDDEN),
        case!(Voter, "/cast-ballot", {"ballot_id": "FTBE-MHRX", "election_id": ELECTION_ID, "cast_signature": "test-signature"}, [CAST_VOTE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/change-application-status", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "id": "test-application", "user_id": USER_ID}, [APPLICATION_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/confirm-key-custody", {"election_event_id": EVENT_ID, "keys_ceremony_id": "test-ceremony", "custody_proof_json": "not-a-key"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/configure-results-website-policy", {"election_event_id": EVENT_ID, "status": "enabled", "access": "public", "visibility_scope": "full_event"}, [PUBLISH_RESULTS_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/count-users", {"tenant_id": TENANT_ID}, [USER_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/count-users", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [VOTER_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(V4Voter, "/create-ballot-receipt", {"ballot_id": "test-ballot", "ballot_tracker_url": "https://tracker.invalid/test", "election_event_id": V4_EVENT_ID, "election_id": V4_ELECTION_ID}, [CAST_VOTE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/create-election", {"election_event_id": V4_EVENT_ID, "external_id": "test-election", "presentation": {}}, [ELECTION_EVENT_WRITE], BACKEND, UNAUTHORIZED),
        // The election event id is checked before any backend.
        case!(Admin, "/create-election", {"election_event_id": EVENT_ID, "external_id": "test-election", "presentation": {}}, [ELECTION_EVENT_WRITE], BAD_REQUEST, UNAUTHORIZED),
        case!(Admin, "/create-keys-ceremony", {"election_event_id": EVENT_ID, "threshold": 1, "trustee_names": ["test-trustee"], "is_automatic_ceremony": false}, [ADMIN_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/create-new-tally-sheet", {"election_event_id": EVENT_ID, "channel": "PAPER", "content": {"area_id": AREA_ID, "contest_id": "test-contest", "candidate_results": {}}, "contest_id": "test-contest", "area_id": AREA_ID}, [TALLY_SHEET_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/create-permission", {"tenant_id": TENANT_ID, "permission": {}}, [USER_PERMISSION_CREATE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/create-phone-blacklist-entry", {"election_event_id": EVENT_ID, "phone_e164": "+34600000000"}, [PHONE_BLACKLIST_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/create-reconciliation-import", {"election_event_id": EVENT_ID, "document_id": "test-document"}, [ELECTION_EVENT_VOTER_LIST_SYNC], BACKEND, FORBIDDEN),
        case!(Admin, "/create-role", {"tenant_id": TENANT_ID, "role": {}}, [ROLE_CREATE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/create-tally-ceremony", {"election_event_id": EVENT_ID, "election_ids": [], "tally_type": "ELECTORAL_RESULTS"}, [ADMIN_CEREMONY], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-tally-sheet-import", {"election_event_id": EVENT_ID, "document_id": "test-document", "source_format": "CANONICAL_CSV", "selected_channel": "PAPER"}, [TALLY_SHEET_IMPORT_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "user": {}}, [USER_CREATE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "user": {"attributes": {"permission_labels": ["test-label"]}}}, [USER_CREATE, PERMISSION_LABEL_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "user": {}}, [VOTER_CREATE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "user": {}, "secret_attributes": {"test-secret": ["value"]}}, [VOTER_CREATE, VOTER_SECRET_ATTRIBUTE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "user": {"attributes": {"trustee": ["test-trustee"]}}}, [USER_CREATE, TRUSTEE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "user": {}, "secret_attributes": {"trustee": ["test-trustee"]}}, [VOTER_CREATE, VOTER_SECRET_ATTRIBUTE_WRITE, TRUSTEE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "user": {}, "user_roles_ids": ["test-role"]}, [USER_CREATE, USER_WRITE, ROLE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/create-user", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "user": {}, "user_roles_ids": ["test-role"]}, [VOTER_CREATE, USER_WRITE, ROLE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/delete-certificate-authority", {"ids": [], "election_event_id": UUID_EVENT_ID}, [CA_WRITE], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(Admin, "/delete-election-event", {"election_event_id": EVENT_ID}, [ELECTION_EVENT_DELETE], BACKEND, BACKEND),
        case!(Admin, "/delete-permission", {"tenant_id": TENANT_ID, "permission_name": "test-permission"}, [USER_PERMISSION_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/delete-phone-blacklist-entry", {"id": "test-entry", "election_event_id": EVENT_ID}, [PHONE_BLACKLIST_DELETE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/delete-role", {"tenant_id": TENANT_ID, "role_id": "test-role"}, [ROLE_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/delete-role-permission", {"tenant_id": TENANT_ID, "role_id": "test-role", "permission_name": "test-permission"}, [USER_PERMISSION_WRITE, ROLE_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        case!(UuidTenant, "/delete-role-permission", {"tenant_id": UUID_TENANT_ID, "role_id": "test-role", "permission_name": "sign-close-voting"}, [ROLE_WRITE], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(SuperAdmin, "/delete-tenant", {"tenant_id": TENANT_ID}, [TENANT_DELETE], BACKEND, BACKEND),
        case!(Admin, "/delete-user", {"tenant_id": TENANT_ID, "user_id": USER_ID}, [USER_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        // A voter's ballots are checked first, by version 4 ids.
        case!(Admin, "/delete-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_V4_EVENT_ID, "user_id": USER_ID}, [VOTER_DELETE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/delete-user-role", {"tenant_id": TENANT_ID, "user_id": USER_ID, "role_id": "test-role"}, [USER_WRITE, ROLE_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/delete-users", {"tenant_id": TENANT_ID, "users_id": [USER_ID]}, [USER_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/delete-users", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "users_id": [USER_ID]}, [VOTER_DELETE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "user_id": USER_ID}, [USER_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "user_id": USER_ID, "attributes": {"permission_labels": ["test-label"]}}, [USER_WRITE, PERMISSION_LABEL_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "first_name": "Ada"}, [VOTER_WRITE], BACKEND, UNAUTHORIZED_JSON),
        // VOTER_EMAIL_TLF_EDIT substitutes for VOTER_WRITE, whichever fields change.
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "first_name": "Ada"}, [VOTER_EMAIL_TLF_EDIT], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "password": "test-password"}, [VOTER_CHANGE_PASSWORD], BACKEND, UNAUTHORIZED_JSON),
        // A temporary password is still a password-only edit.
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "password": "test-password", "temporary": true}, [VOTER_CHANGE_PASSWORD], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "password": "test-password", "first_name": "Ada"}, [VOTER_WRITE, VOTER_CHANGE_PASSWORD], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "secret_attributes": {"test-secret": ["value"]}}, [VOTER_WRITE, VOTER_SECRET_ATTRIBUTE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "secret_attributes": {"trustee": ["test-trustee"]}}, [VOTER_WRITE, VOTER_SECRET_ATTRIBUTE_WRITE, TRUSTEE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        // Whether a `trustee` needs TRUSTEE_WRITE depends on the user's current
        // one, so Keycloak is read first.
        case!(Admin, "/edit-user", {"tenant_id": TENANT_ID, "user_id": USER_ID, "attributes": {"trustee": ["test-trustee"]}}, [USER_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/election-event/dashboard-scope", {"election_event_id": EVENT_ID}, [ADMIN_DASHBOARD_VIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/election-event/stats", {"election_event_id": EVENT_ID, "start_date": "2026-01-01", "end_date": "2026-01-02", "user_timezone": "UTC"}, [ADMIN_DASHBOARD_VIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/election-event/top-votes-by-ip", {"election_event_id": EVENT_ID}, [FORENSIC_READ], Reply::Text(Status::Gone), UNAUTHORIZED),
        case!(Admin, "/election-event/voter-list-scope", {"election_event_id": EVENT_ID}, [VOTER_READ], Reply::Json(Status::Ok), UNAUTHORIZED),
        case!(Admin, "/election/stats", {"election_event_id": EVENT_ID, "election_id": "test-election", "start_date": "2026-01-01", "end_date": "2026-01-02", "user_timezone": "UTC"}, [ADMIN_DASHBOARD_VIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/electoral-log", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [LOGS_READ], BACKEND, UNAUTHORIZED),
        // Without an election event it is the tenant log, which refuses its non-readers.
        case!(Admin, "/electoral-log", {"tenant_id": TENANT_ID}, [TENANT_LOGS_READ], BACKEND_TEXT, FORBIDDEN),
        case!(SuperAdmin, "/electoral-log-console/page", {"tenant_id": UUID_V4_TENANT_ID, "election_event_id": UUID_V4_EVENT_ID, "table": "records"}, [ELECTORAL_LOG_CONSOLE_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(SuperAdmin, "/electoral-log-console/query", {"tenant_id": UUID_V4_TENANT_ID, "election_event_id": UUID_V4_EVENT_ID, "sql": "SELECT 1"}, [ELECTORAL_LOG_CONSOLE_QUERY, ELECTORAL_LOG_PERSONAL_DATA_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(SuperAdmin, "/electoral-log-console/record", {"tenant_id": UUID_V4_TENANT_ID, "election_event_id": UUID_V4_EVENT_ID, "position": 1}, [ELECTORAL_LOG_CONSOLE_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(
            SuperAdmin,
            "/electoral-log-console/tenants",
            {},
            [ELECTORAL_LOG_CONSOLE_READ],
            BACKEND,
            UNAUTHORIZED_JSON
        ),
        case!(Admin, "/electoral-log/audit", {"election_event_id": UUID_V4_EVENT_ID}, [ELECTORAL_LOG_AUDIT], BACKEND, UNAUTHORIZED),
        // ENV_SLUG names boards; the child process leaves it unset.
        case!(Admin, "/electoral-log/checkpoint", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID}, [LOGS_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/electoral-log/consistency", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "checkpoint": {"log_name": "board", "log_uid": UUID_EVENT_ID, "tree_size": 1, "root": [0]}}, [LOGS_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/electoral-log/inclusion", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "record_id": 1}, [LOGS_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/encrypt-report", {"election_event_id": EVENT_ID, "password": "test-password"}, [REPORT_WRITE], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(Admin, "/evaluate-approval-matrix", {"election_event_id": EVENT_ID, "matrix": {"compared_fields": ["firstName"], "rules": [], "otherwise": {"decision": "REJECTED", "reason": "NO_VOTER"}}, "enrollment": {"voter_found": false}}, [APPLICATION_READ], Reply::Json(Status::Ok), UNAUTHORIZED_JSON),
        case!(Admin, "/export-application", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [APPLICATION_EXPORT], BACKEND, BACKEND),
        // The task row is written before the permission check.
        case!(Admin, "/export-ballot-publication", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [PUBLISH_WRITE], BACKEND, BACKEND),
        case!(Admin, "/export-certificate-authority", {"ids": [], "election_event_id": UUID_EVENT_ID}, [CA_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-election-event", {"election_event_id": EVENT_ID, "export_configurations": {}}, [ELECTION_EVENT_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-election-event-logs", {"election_event_id": EVENT_ID, "format": "CSV"}, [LOGS_EXPORT], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-tally-results", {"election_event_id": EVENT_ID, "tally_session_id": "test-session"}, [TALLY_RESULTS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/tally-ballot-inclusion", {"election_event_id": UUID_V4_EVENT_ID, "tally_session_id": UUID_V4_EVENT_ID, "ballot_id": "FTBE-MHRX"}, [TALLY_RESULTS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/tally-public-verification-boards", {"election_event_id": UUID_V4_EVENT_ID, "tally_session_id": UUID_V4_EVENT_ID}, [TALLY_RESULTS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/tally-public-verification-transcript", {"election_event_id": UUID_V4_EVENT_ID, "tally_session_id": UUID_V4_EVENT_ID, "tally_board": "tally_d9792af071b849528aac94bc0fead5f7_0"}, [TALLY_RESULTS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-tasks-execution", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [TASKS_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-template", {"tenant_id": TENANT_ID}, [TEMPLATE_WRITE], BACKEND, UNAUTHORIZED),
        // The permission is checked before the task row is written.
        case!(Admin, "/export-template", {"tenant_id": OTHER_TENANT_ID}, [TEMPLATE_WRITE], UNAUTHORIZED, UNAUTHORIZED),
        // A super admin may name another tenant.
        case!(SuperAdmin, "/export-template", {"tenant_id": TENANT_ID}, [TEMPLATE_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-tenant-config", {"tenant_id": TENANT_ID}, [TENANT_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-tenant-logs", {"format": "CSV", "scope": "TENANT_LOG"}, [TENANT_LOGS_EXPORT, TENANT_LOGS_READ], BACKEND, FORBIDDEN),
        case!(Admin, "/export-tenant-users", {"tenant_id": TENANT_ID}, [USER_READ], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(Admin, "/export-trustees", {"password": "test-password"}, [TRUSTEES_EXPORT], BACKEND, BACKEND),
        // A tenant export has no task row: the answer's error message says the task queues are unreachable.
        case!(Admin, "/export-users", {"tenant_id": TENANT_ID}, [USER_READ], Reply::Json(Status::Ok), UNAUTHORIZED),
        // The secret-attribute check comes after the tenant-user rejection.
        case!(Admin, "/export-users", {"tenant_id": TENANT_ID, "include_secret_attributes": true}, [USER_READ], BAD_REQUEST, UNAUTHORIZED),
        case!(Admin, "/export-users", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [VOTER_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/export-users", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "include_secret_attributes": true}, [VOTER_READ, VOTER_SECRET_ATTRIBUTE_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/fetch-document", {"document_id": "test-document"}, [DOCUMENT_DOWNLOAD], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/fetch-results-artifact", {"election_event_id": EVENT_ID, "publication_id": "test-publication"}, [], BACKEND),
        case!(Gold, "/generate-ballot-publication", {"election_event_id": EVENT_ID}, [PUBLISH_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/generate-google-meeting", {"summary": "test", "description": "test", "start_date_time": "2030-01-01T10:00:00Z", "end_date_time": "2030-01-01T11:00:00Z", "time_zone": "UTC", "attendee_emails": []}, [GOOGLE_MEET_LINK], BACKEND, UNAUTHORIZED),
        case!(Admin, "/generate-preview-url", {"tenant_id": TENANT_ID, "document_id": "test-document"}, [GENERATE_PREVIEW], BACKEND, UNAUTHORIZED),
        // A preview needs report-preview and a generation report-generate,
        // both with report-read.
        case!(Admin, "/generate-report", {"report_id": "test-report", "tenant_id": TENANT_ID, "report_mode": "PREVIEW"}, [REPORT_READ, REPORT_PREVIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/generate-report", {"report_id": "test-report", "tenant_id": TENANT_ID, "report_mode": "REAL"}, [REPORT_READ, REPORT_GENERATE], BACKEND, UNAUTHORIZED),
        // The report is read in the request's tenant, so that tenant is the
        // one authorized: another tenant's report is refused before any read.
        case!(Admin, "/generate-report", {"report_id": "test-report", "tenant_id": OTHER_TENANT_ID, "report_mode": "PREVIEW"}, [REPORT_READ, REPORT_PREVIEW], UNAUTHORIZED, UNAUTHORIZED),
        // A super-admin may act on another tenant, with the same permissions.
        case!(SuperAdmin, "/generate-report", {"report_id": "test-report", "tenant_id": TENANT_ID, "report_mode": "PREVIEW"}, [REPORT_READ, REPORT_PREVIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/generate-transmission-report", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "election_id": ELECTION_ID, "tally_session_id": ELECTION_ID}, [TRANSMISSION_REPORT_GENERATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/generate-template", {"type": "BallotImages", "election_event_id": EVENT_ID, "election_id": "test-election", "tally_session_id": "test-session"}, [REPORT_READ], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/get-manual-verification-pdf", {"tenant_id": UUID_TENANT_ID, "election_event_id": UUID_EVENT_ID, "voter_id": "test-voter"}, [VOTER_MANUALLY_VERIFY], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/manual-verification-authority", {"tenant_id": UUID_TENANT_ID, "election_event_id": UUID_EVENT_ID, "voter_id":"test-voter","phase":"issue"}, [SERVICE_ACCOUNT], BACKEND, UNAUTHORIZED),
        case!(Admin, "/generate-voter-information-letter", {"election_event_id": EVENT_ID, "voter_id": "test-voter"}, [VOTER_INFORMATION_LETTER, DOCUMENT_PASSWORD_READ], BACKEND, FORBIDDEN_JSON),
        case!(Voter, "/get-ballot-files-urls", {"election_event_id": EVENT_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(UuidTenant, "/get-architect-approval-policy", {"tenant_id": UUID_TENANT_ID}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/get-architect-approval-policy", {"tenant_id": OTHER_TENANT_ID}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED, UNAUTHORIZED),
        case!(Admin, "/get-approval-matrix", {"election_event_id": EVENT_ID}, [APPLICATION_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/get-ballot-publication-changes", {"election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [PUBLISH_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/check-ballot-publication-design", {"election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [PUBLISH_READ], BACKEND, UNAUTHORIZED),
        case!(Admin, "/get-custom-url", {"redirect_to": "https://redirect.invalid"}, [ELECTION_EVENT_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-document-password", {"document_id": "test-document"}, [DOCUMENT_DOWNLOAD, DOCUMENT_PASSWORD_READ], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/get-permissions", {"tenant_id": TENANT_ID}, [USER_PERMISSION_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-custody-request", {"election_event_id": EVENT_ID, "keys_ceremony_id": "test-ceremony"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/get-realm-attributes", {"election_event_id": UUID_EVENT_ID}, [KEYCLOAK_REALM_ATTRIBUTES_READ], BACKEND_TEXT, FORBIDDEN),
        case!(UuidTenant, "/get-realm-password-policy", {"election_event_id": UUID_EVENT_ID}, [ELECTION_EVENT_READ], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/get-roles", {"tenant_id": TENANT_ID}, [ROLE_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Voter, "/get-support-materials-acknowledgment", {"election_event_id": EVENT_ID}, [ACK_SUPPORT_MATERIALS], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-upload-url", {"name": "test.csv", "media_type": "text/csv", "size": 1, "is_public": false}, [DOCUMENT_UPLOAD], BACKEND, UNAUTHORIZED),
        case!(Admin, "/get-user", {"tenant_id": TENANT_ID, "user_id": USER_ID}, [USER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID}, [VOTER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user-profile-attributes", {"tenant_id": TENANT_ID}, [USER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user-profile-attributes", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [VOTER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user-profile-configuration", {"tenant_id": TENANT_ID}, [USER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user-profile-configuration", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [VOTER_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-user-template", {"template_type": "test-template"}, [REPORT_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/get-users", {"tenant_id": TENANT_ID}, [USER_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/get-users", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID}, [VOTER_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/tenant-reset-preview", {"tenant_id": UUID_TENANT_ID}, [TENANT_RESET], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/trustee/action-result", {"id": "test-action", "request": {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "keys_ceremony_id": "test-ceremony", "trustee_name": "test-trustee", "signing_public_key": "fixture-signing-key", "share_encryption_public_key": "fixture-share-key"}, "status": "FAILED", "detail": "fixture error"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/trustee/boards/report", {"board": BOARD, "kind": "HALTED", "detail": "fixture error"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        // Board membership is read from the database before b4 is contacted.
        case!(Admin, "/b4/boards/<board>/messages/initiate", {"size": 1}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/b4/boards/<board>/messages/<id>/confirm", {"data": null, "version": "fixture-version"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/trustee/register-keys", {"signing_public_key": "fixture-signing-key", "share_encryption_public_key": "fixture-share-key", "keys_custody": "HSM_SEALED"}, [TRUSTEE_KEYS_REGISTER], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/trustee/request-server-custody", {"election_event_id": EVENT_ID, "keys_ceremony_id": "test-ceremony", "tally_session_id": "test-session", "custody_request_json": "{}"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED_JSON),
        case!(Voter, "/get-voter-cast-votes", {"election_event_id": EVENT_ID}, [CAST_VOTE], BACKEND, FORBIDDEN),
        // Looking ballots up by their ID first reads the checks period.
        case!(Voter, "/get-voter-cast-votes", {"election_event_id": EVENT_ID, "election_id": ELECTION_ID, "ballot_id": "0abc12"}, [CAST_VOTE], BACKEND, FORBIDDEN),
        case!(Admin, "/import-application", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "document_id": "test-document"}, [APPLICATION_IMPORT], BACKEND, UNAUTHORIZED),
        case!(Admin, "/import-areas", {"election_event_id": EVENT_ID, "document_id": "test-document"}, [AREA_WRITE], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(Admin, "/import-candidates", {"election_event_id": EVENT_ID, "document_id": "test-document"}, [ADMIN_USER], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/import-certificate-authority", {"election_event_id": UUID_EVENT_ID, "pem_content": PEM}, [CA_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/import-election-event", {"tenant_id": TENANT_ID, "document_id": "test-document"}, [ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/import-election-event", {"tenant_id": OTHER_TENANT_ID, "document_id": "test-document"}, [ELECTION_EVENT_CREATE], UNAUTHORIZED, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(Admin, "/import-templates", {"tenant_id": TENANT_ID, "document_id": "test-document"}, [TEMPLATE_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/import-tenant-config", {"tenant_id": TENANT_ID, "document_id": "test-document", "import_configurations": {}}, [TENANT_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/apply-configuration-package", {"tenant_id": TENANT_ID, "document_id": "test-document", "mode": "preview"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        // intake_permissions(): the package permissions plus provisioning
        // package messaging. A well-formed body with UUID tenant and document
        // passes parsing; the first backend call is the database pool.
        case!(UuidTenant, "/configuration-package-intake/unwrap", {"document_id": ELECTION_ID, "password": "synthetic-transfer-password"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE, MESSAGING_ACCOUNT_READ, MESSAGING_ACCOUNT_WRITE, MESSAGING_CONFIG_WRITE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/unwrap-configuration-package", {"document_id": "not-a-uuid", "sealed_transfer": "synthetic-jwe"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE, MESSAGING_ACCOUNT_READ, MESSAGING_ACCOUNT_WRITE, MESSAGING_CONFIG_WRITE], Reply::UnwrapFailure("decrypt"), Reply::UnwrapFailure("refused")),
        case!(RosterOperator, "/get-architect-signer-roster-status", {"tenant_id": TENANT_ID}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED_JSON),
        case!(RosterOperator, "/get-architect-signer-roster-status", {"tenant_id": OTHER_TENANT_ID}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        case!(RosterOperator, "/preview-architect-signer-roster", {"tenant_id": TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], FORBIDDEN_JSON, UNAUTHORIZED_JSON),
        case!(RosterOperator, "/activate-architect-signer-roster", {"tenant_id": TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], FORBIDDEN_JSON, UNAUTHORIZED_JSON),
        case!(UnlistedRosterOperator, "/preview-architect-signer-roster", {"tenant_id": TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], FORBIDDEN_JSON, UNAUTHORIZED_JSON),
        case!(UnlistedRosterOperator, "/activate-architect-signer-roster", {"tenant_id": TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], FORBIDDEN_JSON, UNAUTHORIZED_JSON),
        case!(Admin, "/activate-architect-signer-roster", {"tenant_id": TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], FORBIDDEN_JSON, UNAUTHORIZED_JSON),
        case!(RosterOperator, "/preview-architect-signer-roster", {"tenant_id": OTHER_TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        case!(RosterOperator, "/activate-architect-signer-roster", {"tenant_id": OTHER_TENANT_ID, "roster_json": roster_json, "expected_sha256": roster_sha256, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        // Import authorization runs before a task row can be created.
        case!(Admin, "/import-users", {"tenant_id": TENANT_ID, "document_id": "test-document"}, [USER_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/import-users", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "document_id": "test-document"}, [VOTER_CREATE], BACKEND, UNAUTHORIZED),
        case!(Voter, "/insert-cast-vote", {"ballot_id": "test-ballot", "election_id": ELECTION_ID, "content": "test-content"}, [CAST_VOTE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/insert-election-event", {"tenant_id": TENANT_ID, "name": "test-event"}, [ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        // The task row is written before the permission check.
        case!(SuperAdmin, "/insert-tenant", {"slug": "test-slug"}, [TENANT_CREATE], BACKEND, BACKEND),
        case!(Voter, "/issue-voter-credential", {"election_id": ELECTION_ID, "voter_signing_pk": "test-key"}, [CAST_VOTE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/limit-access-by-countries", {"voting_countries": [], "enroll_countries": []}, [CLOUDFLARE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Voter, "/list-cast-vote-messages", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "election_id": ELECTION_ID, "ballot_id": "test-ballot-id"}, [CAST_VOTE], BACKEND, UNAUTHORIZED_JSON),
        // Either ceremony permission is enough.
        case!(Admin, "/list-keys-ceremonies", {"election_event_id": EVENT_ID}, [ADMIN_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/list-keys-ceremonies", {"election_event_id": EVENT_ID}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/list-user-roles", {"tenant_id": TENANT_ID, "user_id": USER_ID}, [USER_READ, ROLE_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/list-user-roles", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID}, [VOTER_READ, ROLE_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Voter, "/locate-ballot", {"election_event_id": EVENT_ID, "election_id": ELECTION_ID, "ballot_id": "0abc12"}, [CAST_VOTE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/manage-election-dates", {"election_event_id": EVENT_ID, "event_processor": "START_VOTING_PERIOD"}, [SCHEDULED_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        // Only a token its tenant realm signed passes (service_auth tests);
        // an unsigned one never does, whatever roles it names.
        case!(UuidTenant, "/messages/link", {"tenant_id": UUID_TENANT_ID, "election_event_id": UUID_EVENT_ID, "auth_session": "s", "challenge": "c", "code": "123456", "language": "en", "content": {"text": "123456", "template_parameters": []}, "expires_at": "2099-01-01T00:00:00Z"}, [], UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messages/link/confirm", {"tenant_id": UUID_TENANT_ID, "reference": "r", "auth_session": "s", "challenge": "c"}, [], UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messages/link/status", {"tenant_id": UUID_TENANT_ID, "reference": "r", "auth_session": "s", "challenge": "c"}, [], UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messages/send", {"tenant_id": UUID_TENANT_ID, "election_event_id": UUID_EVENT_ID, "voter_id": USER_ID, "channel": "SMS", "purpose": "NOTICE", "destination": "+34600000000", "language": "en", "content": {"text": "hello", "template_parameters": []}, "logical_key": "k"}, [], UNAUTHORIZED_JSON),
        case!(
            UuidTenant,
            "/messaging/accounts/callback-status",
            {},
            [MESSAGING_CONFIG_READ],
            BACKEND,
            UNAUTHORIZED_JSON
        ),
        case!(UuidTenant, "/messaging/accounts/callback-url", {"id": ELECTION_ID}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/change-impact", {"account_id": ELECTION_ID}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/check", {"id": ELECTION_ID}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/credentials", {"id": ELECTION_ID, "credentials": {}}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/delete", {"id": ELECTION_ID}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/test", {"id": ELECTION_ID, "purpose": "NOTICE", "destination": "+34600000000"}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/accounts/upsert", {"name": "SMS", "sender": {"provider": "AWS_SNS", "sender_id": null, "origination_number": null, "region": null}}, [MESSAGING_ACCOUNT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/audience-preview", {"election_event_id": UUID_EVENT_ID, "audience_selection": "ALL_USERS"}, [MESSAGING_CONFIG_READ], BACKEND, UNAUTHORIZED_JSON),
        // Signed by the webhook component's relay secret, never by claims:
        // any bearer is refused before the body is read.
        case!(Admin, "/messaging/callbacks", {}, [], UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/event-config", {"election_event_id": UUID_EVENT_ID, "config": {"version": 1}}, [MESSAGING_CONFIG_WRITE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/messaging/event-stats", {"election_event_id": UUID_EVENT_ID}, [MESSAGING_CONFIG_READ], BACKEND, UNAUTHORIZED_JSON),
        // Either read permission is enough.
        case!(UuidTenant, "/messaging/monthly-volumes", {"month": "2026-10"}, [MESSAGING_ACCOUNT_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/monthly-volumes", {"month": "2026-10"}, [MESSAGING_CONFIG_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/voter-counts", {"election_event_id": UUID_EVENT_ID}, [MESSAGING_CONFIG_READ], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/messaging/recount-voters", {"election_event_id": UUID_EVENT_ID}, [MESSAGING_CONFIG_READ], BACKEND, UNAUTHORIZED_JSON),
        // The task row is written before the permission check.
        case!(Admin, "/miru/create-transmission-package", {"election_event_id": EVENT_ID, "election_id": "test-election", "area_id": AREA_ID, "tally_session_id": "test-session", "force": false}, [MIRU_CREATE], BACKEND, UNAUTHORIZED),
        // Reads only the caller's own tenant policy; another tenant id is refused.
        case!(UuidTenant, "/miru/operational-signing-mode", {"tenant_id": UUID_TENANT_ID}, [MIRU_SIGN], BACKEND, FORBIDDEN_JSON),
        // The miru routes look up the election (a UUID) for the caller's Post.
        case!(Admin, "/miru/record-download", {"election_event_id": EVENT_ID, "election_id": ELECTION_ID, "area_id": AREA_ID, "tally_session_id": "test-session", "document_id": "test-document"}, [MIRU_DOWNLOAD], BACKEND, UNAUTHORIZED),
        case!(Admin, "/miru/send-transmission-package", {"election_id": ELECTION_ID, "area_id": AREA_ID, "tally_session_id": "test-session"}, [MIRU_SEND], BACKEND, UNAUTHORIZED),
        // Checks the tenant's signing policy in the database before anything else.
        case!(Admin, "/miru/upload-signature", {"election_id": ELECTION_ID, "area_id": AREA_ID, "tally_session_id": "test-session", "document_id": "test-document", "password": "test-password"}, [MIRU_SIGN], BACKEND, UNAUTHORIZED),
        // Plugins receive the claims and make their own decisions.
        case!(UuidTenant, "/monitoring/export", {"election_event_id": UUID_EVENT_ID, "dashboard_id": "overview", "snapshot_revision": 1, "format": "CSV"}, [MONITORING_VIEW], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/get-config", {"election_event_id": UUID_EVENT_ID, "kind": "widget", "key": "turnout"}, [MONITORING_CONFIGURE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/get-dashboard", {"election_event_id": UUID_EVENT_ID, "dashboard_id": "overview"}, [MONITORING_VIEW], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/helpdesk/list-issues", {"election_event_id": UUID_EVENT_ID, "status": "PENDING"}, [MONITORING_HELPDESK_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/helpdesk/record-issues", {"election_event_id": UUID_EVENT_ID, "issues": [{"category": "Connectivity"}]}, [MONITORING_HELPDESK_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/helpdesk/set-issue-status", {"election_event_id": UUID_EVENT_ID, "issue_id": UUID_EVENT_ID, "status": "RESOLVED"}, [MONITORING_HELPDESK_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/list-config", {"election_event_id": UUID_EVENT_ID}, [MONITORING_CONFIGURE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/list-dashboards", {"election_event_id": UUID_EVENT_ID}, [MONITORING_VIEW], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/list-presets", {"election_event_id": UUID_EVENT_ID}, [MONITORING_CONFIGURE], Reply::Json(Status::Ok), UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/render-widget", {"election_event_id": UUID_EVENT_ID, "dashboard_id": "overview", "widget_id": "turnout"}, [MONITORING_VIEW], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/render-widget", {"election_event_id": UUID_EVENT_ID, "dashboard_id": "overview", "widget_id": "turnout", "draft": {"widget_yaml": "id: turnout"}}, [MONITORING_VIEW, MONITORING_CONFIGURE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/reset-to-preset", {"election_event_id": UUID_EVENT_ID, "preset_id": "comelec"}, [MONITORING_CONFIGURE, ELECTION_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/save-config", {"election_event_id": UUID_EVENT_ID, "kind": "widget", "key": "turnout", "yaml": "id: turnout", "change": "UPSERT"}, [MONITORING_CONFIGURE, ELECTION_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/set-mode", {"election_event_id": UUID_EVENT_ID, "mode": "CONFIGURED"}, [MONITORING_CONFIGURE, ELECTION_EVENT_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/monitoring/validate-config", {"election_event_id": UUID_EVENT_ID, "kind": "widget", "key": "turnout", "yaml": "id: turnout"}, [MONITORING_CONFIGURE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/plugin", {"path": "/test-plugin/test-route", "data": {}}, [], BACKEND_TEXT),
        // A tenant admin token; the operation's own permission is checked
        // before the database is contacted.
        case!(UuidTenant, "/plugins/execute", {"plugin_id": "projects", "operation": "list-projects", "data": {}}, [ADMIN_USER, PROJECTS_READ], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/plugins/execute", {"plugin_id": "projects", "operation": "create-project", "data": {}}, [ADMIN_USER, PROJECTS_MANAGE], BACKEND, FORBIDDEN_JSON),
        // Host-only operations: the request names an uploaded package, and
        // the permission is checked before the package or database is read.
        case!(UuidTenant, "/plugins/projects/schedule-import", {"document_id": "test-document", "name": "Plan"}, [ADMIN_USER, PROJECTS_MANAGE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/plugins/projects/schedule-import/preview", {"document_id": "test-document", "name": "Plan"}, [ADMIN_USER, PROJECTS_MANAGE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/plugins/state", {"plugin_id": "projects", "state": "enabled", "expected_version": 0}, [ADMIN_USER, TENANT_WRITE], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/prepare-ballot-publication-preview", {"election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [DOCUMENT_UPLOAD], BACKEND, UNAUTHORIZED),
        case!(Admin, "/preview-tally-sheet-import", {"election_event_id": EVENT_ID, "document_id": "test-document", "source_format": "CANONICAL_CSV", "selected_channel": "PAPER"}, [TALLY_SHEET_IMPORT_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/publish-ballot", {"election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [PUBLISH_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/design-publish-ballot", {"election_event_id": EVENT_ID, "ballot_publication_id": "test-publication"}, [PUBLISH_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/publish-results-website", {"election_event_id": EVENT_ID, "tally_session_id": "test-session", "tally_session_execution_id": "test-execution", "results_event_id": "test-results-event", "route_scope": "event", "election_ids": ["test-election"], "contest_ids": ["test-contest"], "access": "public", "visibility_scope": "full_event"}, [PUBLISH_RESULTS_WRITE], BACKEND, UNAUTHORIZED),
        case!(Voter, "/receive-ballot", {"ballot_id": "test-ballot", "election_id": ELECTION_ID, "content": "test-content"}, [CAST_VOTE], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/recount-tally-session", {"election_event_id": EVENT_ID, "tally_session_id": "test-session"}, [TALLY_RECOUNT_EXECUTE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/refresh-results-publication-index", {"election_event_id": EVENT_ID}, [PUBLISH_RESULTS_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/render-document-pdf", {"document_id": "test-document"}, [REPORT_READ], BACKEND, UNAUTHORIZED),
        // Readers are authorized by the service after it loads the publication.
        case!(Admin, "/resolve-results-publication", {"ee_id": EVENT_ID}, [], BACKEND),
        case!(Admin, "/custody-proof-signature-status", {"election_event_id": EVENT_ID, "tally_session_id": "test-session"}, [TRUSTEE_CEREMONY], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/authorize-tally-custody", {"election_event_id": EVENT_ID, "custody_proof_json": "not-a-key", "tally_session_id": "test-session"}, [TRUSTEE_CEREMONY], BACKEND, UNAUTHORIZED),
        case!(Admin, "/reveal-voter-secret-attribute", {"tenant_id": TENANT_ID, "election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "attribute_name": "test-secret"}, [VOTER_READ, VOTER_SECRET_ATTRIBUTE_READ], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/review-tally-sheet", {"election_event_id": EVENT_ID, "tally_sheet_id": "test-sheet", "new_status": "DISAPPROVED"}, [TALLY_SHEET_REVIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/review-tally-sheet-import", {"election_event_id": EVENT_ID, "import_id": "test-import", "decision": "DISAPPROVE"}, [TALLY_SHEET_IMPORT_REVIEW], BACKEND, UNAUTHORIZED),
        case!(Admin, "/revoke-results-publication", {"election_event_id": EVENT_ID, "publication_id": "test-publication"}, [PUBLISH_RESULTS_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/save-approval-matrix", {"election_event_id": EVENT_ID, "matrix": {"compared_fields": ["firstName"], "rules": [], "otherwise": {"decision": "REJECTED", "reason": "NO_VOTER"}}}, [APPROVAL_MATRIX_WRITE], BACKEND, UNAUTHORIZED_JSON),
        // A valid send: it reaches the backend, which records what is sent.
        case!(UuidTenant, "/scheduled-event", {"tenant_id": UUID_TENANT_ID, "event_processor": "SEND_TEMPLATE", "event_payload": {"audience_selection": "ALL_USERS"}}, [NOTIFICATION_SEND], BACKEND, UNAUTHORIZED),
        case!(Admin, "/scheduled-event", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "event_processor": "CREATE_REPORT", "event_payload": {}}, [REPORT_GENERATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/scheduled-event", {"tenant_id": OTHER_TENANT_ID, "election_event_id": EVENT_ID, "event_processor": "CREATE_REPORT", "event_payload": {}}, [REPORT_GENERATE], UNAUTHORIZED, UNAUTHORIZED),
        // The other processors are not authorized, and only return an id.
        case!(Admin, "/scheduled-event", {"tenant_id": OTHER_TENANT_ID, "event_processor": "START_VOTING_PERIOD", "event_payload": {}}, [], BACKEND),
        case!(UuidTenant, "/set-architect-approval-policy", {"tenant_id": UUID_TENANT_ID, "required_approvals": 2, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        case!(UuidTenant, "/set-architect-approval-policy", {"tenant_id": OTHER_TENANT_ID, "required_approvals": 2, "generation": "0"}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED, UNAUTHORIZED),
        case!(Admin, "/set-configuration-signing", {"tenant_id": TENANT_ID, "configuration_signing": {"policy": "optional"}}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/set-configuration-signing", {"tenant_id": OTHER_TENANT_ID, "configuration_signing": {"policy": "optional"}}, [TENANT_WRITE, USER_WRITE, ROLE_WRITE, TRUSTEE_CREATE, TRUSTEE_WRITE, ELECTION_EVENT_CREATE], UNAUTHORIZED, UNAUTHORIZED),
        case!(Admin, "/set-custom-url", {"origin": "https://origin.invalid", "redirect_to": "https://redirect.invalid", "dns_prefix": "test", "election_id": EVENT_ID, "key": "login"}, [ELECTION_EVENT_WRITE], BACKEND, FORBIDDEN),
        case!(Admin, "/set-google-service-account-key", {"service_account_key": {}}, [TENANT_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/set-role-permission", {"tenant_id": TENANT_ID, "role_id": "test-role", "permission_name": "test-permission"}, [USER_PERMISSION_WRITE, ROLE_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        // A sign permission also passes with role-write alone; the change opens the database first.
        case!(UuidTenant, "/set-role-permission", {"tenant_id": UUID_TENANT_ID, "role_id": "test-role", "permission_name": "sign-close-voting"}, [ROLE_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/set-user-role", {"tenant_id": TENANT_ID, "user_id": USER_ID, "role_id": "test-role"}, [USER_WRITE, ROLE_WRITE], BACKEND_TEXT, UNAUTHORIZED),
        case!(Admin, "/set-voter-authentication", {"election_event_id": EVENT_ID, "enrollment": "enabled", "otp": "enabled"}, [ELECTION_EVENT_WRITE], BACKEND, FORBIDDEN),
        // Without any sign permission the request isn't found (it may not
        // exist); the request's own sign permission is checked once loaded.
        case!(UuidTenant, "/signing-requests/<id>/check-certificate", {"chain_pem": [PEM]}, [SIGN_CLOSE_VOTING], BACKEND, Reply::Json(Status::NotFound)),
        // A certificate that doesn't parse is refused before any backend.
        case!(UuidTenant, "/signing-issuers", {"election_event_id": UUID_EVENT_ID, "pem": PEM}, [SIGNING_ISSUERS_WRITE], Reply::Json(Status::BadRequest), FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-member-keys/disable", {"user_id": USER_ID, "reason": "token lost"}, [SIGNING_CERTIFICATES_REVOKE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/staff-certificates", {"election_event_id": UUID_EVENT_ID, "user_id": USER_ID, "pem": PEM}, [SIGNING_CERTIFICATES_REGISTER], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/staff-certificates/<id>/revoke", {"election_event_id": UUID_EVENT_ID, "reason": "token lost"}, [SIGNING_CERTIFICATES_REVOKE], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/submit-tally-resolution", {"election_event_id": EVENT_ID, "tally_session_id": "test-session", "resolutions": [{"contest_id": "test-contest", "selected_candidate_id": "test-candidate"}]}, [TALLY_RESOLUTION_SUBMIT], BACKEND, UNAUTHORIZED_JSON),
        // Harvest enqueues the operation; the child process has no task-queue database.
        case!(SuperAdmin, "/task-queues/dead-letters", {"operation": "replay", "message_ids": ["1"]}, [TASK_QUEUES_READ, TASK_QUEUES_WRITE], BACKEND, UNAUTHORIZED_JSON),
        // Inspection reads as the task-queue reader, which the child process leaves unconfigured.
        case!(SuperAdmin, "/task-queues/messages", {"queue": "short_queue", "state": "queued"}, [TASK_QUEUES_READ], Reply::Json(Status::ServiceUnavailable), UNAUTHORIZED_JSON),
        case!(
            SuperAdmin,
            "/task-queues/overview",
            {},
            [TASK_QUEUES_READ],
            Reply::Json(Status::ServiceUnavailable),
            UNAUTHORIZED_JSON
        ),
        case!(SuperAdmin, "/task-queues/query", {"sql": "SELECT 1"}, [TASK_QUEUES_READ, TASK_QUEUES_QUERY], Reply::Json(Status::ServiceUnavailable), UNAUTHORIZED_JSON),
        case!(SuperAdmin, "/task-queues/throughput", {"queue": "short_queue"}, [TASK_QUEUES_READ], Reply::Json(Status::ServiceUnavailable), UNAUTHORIZED_JSON),
        case!(Gold, "/update-election-voting-status", {"election_event_id": EVENT_ID, "election_id": "test-election", "voting_status": "OPEN"}, [ELECTION_STATE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(Gold, "/update-event-voting-status", {"election_event_id": EVENT_ID, "voting_status": "OPEN"}, [ELECTION_STATE_WRITE], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/update-realm-attributes", {"election_event_id": UUID_EVENT_ID, "attributes": {}}, [KEYCLOAK_REALM_ATTRIBUTES_WRITE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/update-realm-password-policy", {"election_event_id": UUID_EVENT_ID, "minimum_length": 8, "maximum_length": 64, "include_uppercase": true, "include_lowercase": true, "include_digits": true, "include_special_characters": false}, [ELECTION_EVENT_WRITE], BACKEND, FORBIDDEN_JSON),
        case!(Admin, "/update-tally-ceremony", {"election_event_id": EVENT_ID, "tally_session_id": "test-session", "status": "IN_PROGRESS"}, [ADMIN_CEREMONY], BACKEND, UNAUTHORIZED_JSON),
        case!(UuidTenant, "/upsert-area", {"name": "test-area", "election_event_id": UUID_EVENT_ID, "tenant_id": UUID_TENANT_ID, "area_contest_ids": []}, [AREA_CREATE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/upsert-areas", {"election_event_id": EVENT_ID, "document_id": "test-document"}, [AREA_WRITE], BACKEND, UNAUTHORIZED),
        case!(Admin, "/verify-application", {"applicant_id": "test-applicant", "applicant_data": {}, "tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "annotations": {}}, [SERVICE_ACCOUNT], BACKEND, UNAUTHORIZED_JSON),
        case!(Admin, "/reject-application-email-in-use", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "application_id": "test-application", "session_id": "test-session", "user_id": USER_ID}, [SERVICE_ACCOUNT], BACKEND, UNAUTHORIZED_JSON),
        // Only the tenant's own service account rejects an application late:
        // not for another tenant, not from the super admin tenant, and never
        // an election officer or a voter.
        case!(Admin, "/reject-application-email-in-use", {"tenant_id": OTHER_TENANT_ID, "election_event_id": EVENT_ID, "application_id": "test-application", "session_id": "test-session", "user_id": USER_ID}, [SERVICE_ACCOUNT], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        case!(SuperAdmin, "/reject-application-email-in-use", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "application_id": "test-application", "session_id": "test-session", "user_id": USER_ID}, [SERVICE_ACCOUNT], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        case!(Admin, "/reject-application-email-in-use", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "application_id": "test-application", "session_id": "test-session", "user_id": USER_ID}, [APPLICATION_WRITE], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        case!(Voter, "/reject-application-email-in-use", {"tenant_id": TENANT_ID, "election_event_id": EVENT_ID, "application_id": "test-application", "session_id": "test-session", "user_id": USER_ID}, [CAST_VOTE], UNAUTHORIZED_JSON, UNAUTHORIZED_JSON),
        // Who may act on a request depends on the request: the requester, its
        // action's sign permission or a reader, checked after reading it.
        case!(UuidTenant, "/signing-requests/get", {"request_id": ELECTION_ID}, [], BACKEND),
        case!(UuidTenant, "/signing-requests/approve", {"request_id": ELECTION_ID, "chain_pem": [PEM], "algorithm": "rsa-pkcs1-sha256", "payload_signature_b64": "AA=="}, [], BACKEND),
        case!(UuidTenant, "/signing-requests/open-failures", {"request_id": ELECTION_ID, "file_name": "test.p12", "reason": "wrong-password"}, [], BACKEND),
        case!(UuidTenant, "/signing-requests/handover", {"request_id": ELECTION_ID}, [], BACKEND),
        case!(UuidTenant, "/signing-requests/cancel", {"request_id": ELECTION_ID}, [], BACKEND),
        case!(UuidTenant, "/signing-requests/archive", {"election_event_id": UUID_EVENT_ID, "request_id": ELECTION_ID, "change": "archive"}, [SIGNING_REQUESTS_CANCEL], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-requests/export", {"election_event_id": UUID_EVENT_ID}, [SIGNING_REQUESTS_EXPORT], BACKEND, FORBIDDEN_JSON),
        // The caller's waiting list: no permission up front, it keeps only the
        // requests whose action they may sign, so it reads the backend first.
        case!(UuidTenant, "/signing-requests/waiting", {"election_event_id": UUID_EVENT_ID}, [], BACKEND),
        case!(UuidTenant, "/signing-rules/put", {"election_event_id": UUID_EVENT_ID, "action": "close-voting", "requirement": "required", "signatures": 2, "requester_signing": "not-allowed", "expires_minutes": 60, "expected_revision": 0}, [SIGNING_RULES_WRITE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-rules/put", {"election_event_id": UUID_EVENT_ID, "action": "close-voting", "requirement": "required", "signatures": 2, "requester_signing": "not-allowed", "expires_minutes": 60, "roles": {"add": ["test-group"]}, "expected_revision": 0}, [SIGNING_RULES_WRITE, ROLE_READ, ROLE_WRITE], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-rules/capacity", {"election_event_id": UUID_EVENT_ID, "action": "close-voting"}, [SIGNING_RULES_READ], BACKEND, FORBIDDEN_JSON),
        // Any signing read or sign permission reads it; each alone is enough.
        case!(UuidTenant, "/signing-event-info", {"election_event_id": UUID_EVENT_ID}, [SIGNING_REQUESTS_READ], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-event-info", {"election_event_id": UUID_EVENT_ID}, [SIGN_CLOSE_VOTING], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-reports/requests", {"election_event_id": UUID_EVENT_ID}, [SIGNING_REQUESTS_READ], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-reports/requests", {"election_event_id": UUID_EVENT_ID}, [SIGN_GENERATE_ELECTION_RETURNS], BACKEND, FORBIDDEN_JSON),
        case!(UuidTenant, "/signing-requests/pdf-prepare", {"request_id": ELECTION_ID, "chain_pem": [PEM]}, [], BACKEND),
        // Any signed-in member of the tenant asks whether server-held keys
        // sign here; this server has no member key service.
        case!(
            UuidTenant,
            "/signing-requests/server-held-signing",
            {},
            [],
            Reply::Json(Status::Ok)
        ),
        // Without a member key service a server-held approval is refused
        // before any backend; with one, the request's own sign permission
        // and the member's recent step-up are checked once it is read.
        case!(UuidTenant, "/signing-requests/approve-server-held", {"request_id": ELECTION_ID}, [], FORBIDDEN_JSON),
    ]
}

fn guarded_routes() -> BTreeSet<&'static str> {
    include_str!("../fixtures/guarded-post-routes.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

#[rocket::async_test]
async fn minimum_permissions_reach_the_backend_and_one_fewer_is_denied() {
    let cases = cases();
    assert_eq!(
        cases.iter().map(|case| case.path).collect::<BTreeSet<_>>(),
        guarded_routes(),
        "every guarded route needs its permission cases"
    );
    if !is_isolated_child() {
        // Nothing is scripted, so every Keycloak call gets HTTP 500.
        let peer = http::HttpServer::start(vec![]);
        // Only this isolated child sees the synthetic managed receiver. A
        // writes fail closed if the directory cannot confirm membership.
        // Missing package permissions stop even before a directory lookup.
        run_isolated_with_env(
            "request_boundaries::route_permissions::minimum_permissions_reach_the_backend_and_one_fewer_is_denied",
            &peer.url,
            &[
                ("WINDMILL_WEBAUTHN_PACKAGES", "portal-managed"),
                ("WINDMILL_WEBAUTHN_PACKAGES_TENANT_ID", TENANT_ID),
                ("WINDMILL_WEBAUTHN_PACKAGES_EXPECTED_RP_ID", ROSTER_RP_ID),
                ("WINDMILL_WEBAUTHN_PACKAGES_EXPECTED_ORIGIN", ROSTER_ORIGIN),
            ],
        );
        peer.finish();
        return;
    }
    let client = client().await;
    // Report every mismatch at once: each row is independent.
    let mut failures = vec![];
    for case in &cases {
        let answer = case.send(&client, &case.permissions).await;
        if answer != Ok(case.answer) {
            failures.push(format!(
                "{} {} with {:?}: {answer:?}, expected {:?}",
                case.path, case.body, case.permissions, case.answer
            ));
        }
        let Some(denied) = case.denied else {
            continue;
        };
        for removed in &case.permissions {
            let remaining: Vec<String> = case
                .permissions
                .iter()
                .filter(|permission| *permission != removed)
                .cloned()
                .collect();
            let answer = case.send(&client, &remaining).await;
            if answer != Ok(denied) {
                failures.push(format!(
                    "{} {} without {removed}: {answer:?}, expected {denied:?}",
                    case.path, case.body
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[rocket::async_test]
async fn pinned_roster_is_read_only_even_for_a_fresh_tenant_operator() {
    if !is_isolated_child() {
        use std::io::Write;
        let (public, digest) = public_roster_fixture();
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(public.as_bytes()).unwrap();
        let peer = http::HttpServer::start(vec![]);
        run_isolated_with_env(
            "request_boundaries::route_permissions::pinned_roster_is_read_only_even_for_a_fresh_tenant_operator",
            &peer.url,
            &[
                ("WINDMILL_WEBAUTHN_PACKAGES", "site-pinned"),
                ("WINDMILL_WEBAUTHN_PACKAGES_TENANT_ID", TENANT_ID),
                ("WINDMILL_WEBAUTHN_PACKAGES_ROSTER_FILE", file.path().to_str().unwrap()),
                ("WINDMILL_WEBAUTHN_PACKAGES_ROSTER_SHA256", &digest),
                ("WINDMILL_WEBAUTHN_PACKAGES_REQUIRED_APPROVALS", "2"),
            ],
        );
        peer.finish();
        return;
    }
    let client = client().await;
    let mut tested = 0;
    for case in cases().iter().filter(|case| {
        matches!(case.identity, Identity::RosterOperator)
            && case.body["tenant_id"] == TENANT_ID
            && matches!(
                case.path,
                "/preview-architect-signer-roster"
                    | "/activate-architect-signer-roster"
            )
    }) {
        assert_eq!(
            case.send(&client, &case.permissions).await,
            Ok(FORBIDDEN_JSON)
        );
        tested += 1;
    }
    assert_eq!(tested, 2);
}

/// The routes that name a realm after the request's tenant or election event.
const REALM_SCOPE_ROUTES: &[&str] = &[
    "/create-permission",
    "/create-role",
    "/delete-permission",
    "/delete-role",
    "/delete-role-permission",
    "/delete-user",
    "/delete-user-role",
    "/delete-users",
    "/edit-user",
    "/get-permissions",
    "/get-roles",
    "/get-user",
    "/list-user-roles",
    "/reveal-voter-secret-attribute",
    "/set-role-permission",
    "/set-user-role",
];

#[rocket::async_test]
async fn realm_routes_refuse_scopes_that_are_not_uuids_before_any_check() {
    let client = client().await;
    let cases = cases();
    let covered: BTreeSet<_> = cases
        .iter()
        .map(|case| case.path)
        .filter(|path| REALM_SCOPE_ROUTES.contains(path))
        .collect();
    assert_eq!(
        covered.len(),
        REALM_SCOPE_ROUTES.len(),
        "every realm route needs permission cases to derive its bodies from"
    );
    for case in cases
        .iter()
        .filter(|case| REALM_SCOPE_ROUTES.contains(&case.path))
    {
        for field in ["tenant_id", "election_event_id"] {
            if case.body.get(field).is_none() {
                continue;
            }
            for invalid in ["../../master", "tenant-name"] {
                let mut body = case.body.clone();
                body[field] = json!(invalid);
                // The permissions are complete: only the scope is refused.
                let response = client
                    .post(case.path)
                    .header(ContentType::JSON)
                    .header(bearer(
                        &case.identity.claims().roles(&case.permissions),
                    ))
                    .body(body.to_string())
                    .dispatch()
                    .await;
                assert_eq!(
                    response.status(),
                    Status::BadRequest,
                    "{} with {field} {invalid:?}",
                    case.path
                );
            }
        }
    }
}

#[rocket::async_test]
async fn gold_routes_refuse_complete_permissions_without_a_fresh_gold_login() {
    use Permissions::{ELECTION_STATE_WRITE, GOLD, PUBLISH_WRITE};
    let client = client().await;
    let now = Utc::now().timestamp();
    let refusal = "Insufficient privileges";
    for (path, body, permission, expected) in [
        (
            "/generate-ballot-publication",
            json!({"election_event_id": EVENT_ID}),
            PUBLISH_WRITE,
            json!({"message": refusal, "extensions": {"code": "Unauthorized"}}),
        ),
        (
            "/update-event-voting-status",
            json!({"election_event_id": EVENT_ID, "voting_status": "OPEN"}),
            ELECTION_STATE_WRITE,
            json!({"message": refusal, "extensions": {"code": "Unauthorized"}}),
        ),
        (
            "/update-election-voting-status",
            json!({"election_event_id": EVENT_ID, "election_id": "test-election", "voting_status": "OPEN"}),
            ELECTION_STATE_WRITE,
            json!({"message": refusal, "extensions": {"code": "Unauthorized"}}),
        ),
    ] {
        for claims in [
            Claims::new(TENANT_ID, USER_ID).auth_time(now),
            Claims::new(TENANT_ID, USER_ID)
                .acr(&GOLD.to_string())
                .auth_time(now - 3600),
        ] {
            let response = client
                .post(path)
                .header(ContentType::JSON)
                .header(bearer(&claims.roles([&permission])))
                .body(body.to_string())
                .dispatch()
                .await;
            assert_eq!(response.status(), Status::Forbidden, "{path}");
            let answer = match &expected {
                Value::String(_) => json!(response.into_string().await),
                _ => response.into_json::<Value>().await.unwrap(),
            };
            assert_eq!(answer, expected, "{path}");
        }
    }
}

#[rocket::async_test]
async fn secret_attributes_outside_an_election_event_are_refused_before_the_permission_check(
) {
    let client = client().await;
    let secrets = json!({"test-secret": ["value"]});
    for (path, body) in [
        ("/create-user", json!({"tenant_id": TENANT_ID, "user": {}})),
        (
            "/edit-user",
            json!({"tenant_id": TENANT_ID, "user_id": USER_ID}),
        ),
    ] {
        // The caller holds no permission at all: the 400 comes first.
        let mut with_secrets = body.clone();
        with_secrets["secret_attributes"] = secrets.clone();
        let response = client
            .post(path)
            .header(ContentType::JSON)
            .header(bearer(&Claims::new(TENANT_ID, USER_ID)))
            .body(with_secrets.to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::BadRequest, "{path}");
        assert_eq!(
            response.into_json::<Value>().await.unwrap(),
            json!({
                "message": "Encrypted attributes are only supported for election-event voters",
                "extensions": {"code": "UnknownError"}
            }),
            "{path}"
        );

        // An empty map changes no secret, so the permission check runs.
        let mut without_secrets = body;
        without_secrets["secret_attributes"] = json!({});
        let response = client
            .post(path)
            .header(ContentType::JSON)
            .header(bearer(&Claims::new(TENANT_ID, USER_ID)))
            .body(without_secrets.to_string())
            .dispatch()
            .await;
        assert_eq!(reply(&response), Ok(UNAUTHORIZED_JSON), "{path}");
    }
}

/// The signing settings routes that aren't POST: a caller without a token is
/// unauthorized (401) and one without the permission forbidden (403, the
/// signing error body), before any backend.
#[rocket::async_test]
async fn signing_settings_routes_refuse_without_their_permission() {
    use rocket::http::Method;
    let client = client().await;
    for (method, path, body) in [
        (
            Method::Put,
            "/signing-checks".to_owned(),
            json!({"election_event_id": UUID_EVENT_ID, "revocation_check": "check",
                   "crl_unavailable": "refuse", "registration": "on-first-use",
                   "post_binding": "one-post", "expected_revision": 0}),
        ),
        (
            Method::Delete,
            concrete("/signing-issuers/<id>"),
            json!({"election_event_id": UUID_EVENT_ID}),
        ),
    ] {
        let send = |claims: Claims| {
            client
                .req(method, path.clone())
                .header(ContentType::JSON)
                .header(bearer(&claims))
                .body(body.to_string())
                .dispatch()
        };
        // Every permission but the route's own.
        let others = [
            Permissions::SIGNING_CERTIFICATES_READ,
            Permissions::CA_WRITE,
        ];
        let response =
            send(Claims::new(UUID_TENANT_ID, USER_ID).roles(others)).await;
        assert_eq!(response.status(), Status::Forbidden, "{method} {path}");
        let answer: Value = response.into_json().await.unwrap();
        assert_eq!(
            answer["extensions"]["code"], "forbidden",
            "{method} {path}"
        );
        // The tenant is the caller's own; without a token there is none.
        let response = client
            .req(method, path.clone())
            .header(ContentType::JSON)
            .body(body.to_string())
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Unauthorized, "{method} {path}");
    }
}
