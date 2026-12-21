// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use rocket::http::Status;
use rocket::response::status::Custom;
use rocket::serde::{json::Json, Serialize};
use sequent_core::services::keycloak::UserProfileValidationError;
use serde_json::Value;
use std::convert::AsRef;
use strum_macros::{AsRefStr, Display};
use tracing::instrument;

pub type JsonError = Custom<Json<ErrorResponse>>;

#[derive(Serialize, AsRefStr, Display, Debug)]
pub enum ErrorCode {
    InternalServerError,
    Unauthorized,
    CheckStatusFailed,
    AreaNotFound,
    ElectionEventNotFound,
    ElectoralLogNotFound,
    CheckPreviousVotesFailed,
    CheckRevotesFailed,
    CheckVotesInOtherAreasFailed,
    InsertFailedExceedsAllowedRevotes,
    GetClientCredentialsFailed,
    GetAreaIdFailed,
    GetTransactionFailed,
    DeserializeBallotFailed,
    DeserializeAreaPresentationFailed,
    DeserializeContestsFailed,
    PokValidationFailed,
    UuidParseFailed,
    UnknownError,
    InvalidEventProcessor,
    InvalidSchedule,
    InvalidPasswordPolicy,
    PasswordPolicyNotConfigured,
    PasswordPolicyMinimumLengthMissing,
    PasswordPolicyCharacterClassMissing,
    PasswordPolicyViolation,
    UserProfileValidation,
    DocumentPasswordUnavailable,
    VoterInformationLetterUnavailable,
    CustodyRequestDownloadUnavailable,
    ConfirmPolicyShowCastVoteLogsFailed,
    BallotChecksEnded,
    BallotIdMismatch,
    /// The ballot was made with a demo publication's key: never stored.
    DemoPublication,
    BallotPublicationValidation,
    TallyValidation,
    VotingStatusValidation,
    RealmAttributesValidation,
    InvalidVotingChannels,
    InvalidApprovalMatrix,
    /// The election event is locked down (as the signing rules answer).
    #[strum(serialize = "locked-down")]
    LockedDown,
    /// A sort key that isn't a column (the log list's range filter keys).
    InvalidOrderBy,
    /// A ballot-id filter that isn't an even number of hex characters, at most a Ballot ID long.
    InvalidBallotId,
    /// The document's row, or its stored file, is gone (fetchDocument).
    DocumentNotFound,
    InvalidCastVoteOrder,
    InvalidElectoralLogConsoleRequest,
    ElectoralLogRecordNotFound,
    InvalidTaskQueuesRequest,
    InvalidReadinessCheck,
    /// Refused before any lock or write: the caller's permission labels
    /// don't reach every election of both events.
    #[strum(serialize = "readiness-outside-permission-labels")]
    ReadinessOutsidePermissionLabels,
    InvalidTrusteeAction,
    #[strum(serialize = "trustee-keys-step-up-required")]
    TrusteeKeysStepUpRequired,
    #[strum(serialize = "trustee-keys-wrong-file")]
    TrusteeKeysWrongFile,
    #[strum(serialize = "trustee-keys-custody-mismatch")]
    TrusteeKeysCustodyMismatch,
    #[strum(serialize = "sealed-keys-pending")]
    SealedKeysPending,
    TaskQueuesUnavailable,
    /// An enrollment's application that can't be rejected as its email
    /// being in use: the server's own checks didn't confirm it.
    ApplicationNotRejectable,
    #[strum(serialize = "manual-verification-delivery-failed")]
    ManualVerificationDeliveryFailed,
    #[strum(serialize = "manual-verification-unavailable")]
    ManualVerificationUnavailable,
    #[strum(serialize = "architect-roster-fresh-auth-required")]
    ArchitectRosterFreshAuthRequired,
    #[strum(serialize = "architect-roster-management-forbidden")]
    ArchitectRosterManagementForbidden,
    #[strum(serialize = "architect-roster-stale-generation")]
    ArchitectRosterStaleGeneration,
    #[strum(serialize = "architect-roster-package-busy")]
    ArchitectRosterPackageBusy,
    #[strum(serialize = "architect-roster-invalid")]
    ArchitectRosterInvalid,
    #[strum(serialize = "architect-roster-unavailable")]
    ArchitectRosterUnavailable,
    // Add any other needed error codes
}

#[derive(Serialize, Default)]
pub struct ErrorExtensions {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_policy_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_policy_required_count: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_profile_errors: Option<Vec<UserProfileErrorExtension>>,
    /// How many attributes Keycloak refused in total, which can exceed the
    /// number reported above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_profile_errors_total: Option<usize>,
}

/// One refused attribute, as the admin portal reads it.
#[derive(Serialize)]
pub struct UserProfileErrorExtension {
    pub field: Option<String>,
    pub error: Option<String>,
    pub params: Vec<Value>,
}

impl From<&UserProfileValidationError> for UserProfileErrorExtension {
    fn from(validation: &UserProfileValidationError) -> Self {
        Self {
            field: validation.field.clone(),
            error: validation.error_message.clone(),
            params: validation.params.clone().unwrap_or_default(),
        }
    }
}

#[derive(Serialize)]
pub struct ErrorResponse {
    pub message: String,
    pub extensions: ErrorExtensions,
}

impl ErrorResponse {
    #[instrument(skip_all)]
    pub fn new(status: Status, message: &str, code: ErrorCode) -> JsonError {
        return Custom(
            status,
            Json(ErrorResponse {
                message: message.into(),
                extensions: ErrorExtensions {
                    code: code.as_ref().into(),
                    ..Default::default()
                },
            }),
        );
    }

    pub fn password_policy_violation(
        status: Status,
        message: &str,
        rule: &str,
        required_count: i32,
    ) -> JsonError {
        Custom(
            status,
            Json(ErrorResponse {
                message: message.into(),
                extensions: ErrorExtensions {
                    code: ErrorCode::PasswordPolicyViolation.as_ref().into(),
                    password_policy_rule: Some(rule.into()),
                    password_policy_required_count: Some(required_count),
                    ..Default::default()
                },
            }),
        )
    }

    /// The user profile constraints Keycloak refused a write against. Each
    /// offending field and the constraint's arguments travel in the extensions
    /// so the admin portal can name the fields and state their limits in its
    /// own language, while the message stays readable on its own for any other
    /// consumer. `total` counts everything Keycloak refused, which can exceed
    /// what is reported.
    pub fn user_profile_validation(
        status: Status,
        message: &str,
        validations: &[UserProfileValidationError],
        total: usize,
    ) -> JsonError {
        Custom(
            status,
            Json(ErrorResponse {
                message: message.into(),
                extensions: ErrorExtensions {
                    code: ErrorCode::UserProfileValidation.as_ref().into(),
                    user_profile_errors: Some(
                        validations
                            .iter()
                            .map(UserProfileErrorExtension::from)
                            .collect(),
                    ),
                    user_profile_errors_total: Some(total),
                    ..Default::default()
                },
            }),
        )
    }
}
