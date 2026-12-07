// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use serde::{Deserialize, Serialize};
use std::fmt;
use strum_macros::{Display, EnumIter, EnumString};

#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum Permissions {
    #[strum(serialize = "voter-pseudonym-resolve")]
    VOTER_PSEUDONYM_RESOLVE,
    #[strum(serialize = "forensic-read")]
    FORENSIC_READ,
    #[strum(serialize = "projects-read")]
    PROJECTS_READ,
    #[strum(serialize = "projects-write")]
    PROJECTS_WRITE,
    #[strum(serialize = "projects-manage")]
    PROJECTS_MANAGE,
    #[strum(serialize = "admin-user")]
    ADMIN_USER,
    #[strum(serialize = "tenant-create")]
    TENANT_CREATE,
    #[strum(serialize = "tenant-read")]
    TENANT_READ,
    #[strum(serialize = "tenant-write")]
    TENANT_WRITE,
    #[strum(serialize = "tenant-delete")]
    TENANT_DELETE,
    /// Return the tenant to what it was before its first configuration
    /// package.
    #[strum(serialize = "tenant-reset")]
    TENANT_RESET,
    #[strum(serialize = "election-event-create")]
    ELECTION_EVENT_CREATE,
    #[strum(serialize = "election-event-read")]
    ELECTION_EVENT_READ,
    #[strum(serialize = "election-event-write")]
    ELECTION_EVENT_WRITE,
    #[strum(serialize = "keycloak-realm-attributes-read")]
    KEYCLOAK_REALM_ATTRIBUTES_READ,
    #[strum(serialize = "keycloak-realm-attributes-write")]
    KEYCLOAK_REALM_ATTRIBUTES_WRITE,
    #[strum(serialize = "election-event-delete")]
    ELECTION_EVENT_DELETE,
    #[strum(serialize = "election-event-archive")]
    ELECTION_EVENT_ARCHIVE,
    #[strum(serialize = "voter-create")]
    VOTER_CREATE,
    #[strum(serialize = "voter-read")]
    VOTER_READ,
    #[strum(serialize = "voter-write")]
    VOTER_WRITE,
    #[strum(serialize = "voter-secret-attribute-read")]
    VOTER_SECRET_ATTRIBUTE_READ,
    #[strum(serialize = "voter-secret-attribute-write")]
    VOTER_SECRET_ATTRIBUTE_WRITE,
    /// Export the Scanovate `liveness-secret` and download archives that
    /// carry it.
    #[strum(serialize = "integration-secret-read")]
    INTEGRATION_SECRET_READ,
    #[strum(serialize = "user-create")]
    USER_CREATE,
    #[strum(serialize = "user-read")]
    USER_READ,
    #[strum(serialize = "user-write")]
    USER_WRITE,
    #[strum(serialize = "user-permission-create")]
    USER_PERMISSION_CREATE,
    #[strum(serialize = "user-permission-read")]
    USER_PERMISSION_READ,
    #[strum(serialize = "user-permission-write")]
    USER_PERMISSION_WRITE,
    #[strum(serialize = "role-create")]
    ROLE_CREATE,
    #[strum(serialize = "role-read")]
    ROLE_READ,
    #[strum(serialize = "role-write")]
    ROLE_WRITE,
    #[strum(serialize = "role-assign")]
    ROLE_ASSIGN,
    #[strum(serialize = "communication-template-create")]
    TEMPLATE_CREATE,
    #[strum(serialize = "communication-template-read")]
    TEMPLATE_READ,
    #[strum(serialize = "communication-template-write")]
    TEMPLATE_WRITE,
    #[strum(serialize = "notification-read")]
    NOTIFICATION_READ,
    #[strum(serialize = "notification-write")]
    NOTIFICATION_WRITE,
    #[strum(serialize = "notification-send")]
    NOTIFICATION_SEND,
    #[strum(serialize = "area-read")]
    AREA_READ,
    #[strum(serialize = "area-write")]
    AREA_WRITE,
    #[strum(serialize = "election-state-write")]
    ELECTION_STATE_WRITE,
    #[strum(serialize = "election-type-create")]
    ELECTION_TYPE_CREATE,
    #[strum(serialize = "election-type-read")]
    ELECTION_TYPE_READ,
    #[strum(serialize = "election-type-write")]
    ELECTION_TYPE_WRITE,
    #[strum(serialize = "voting-channel-read")]
    VOTING_CHANNEL_READ,
    #[strum(serialize = "voting-channel-write")]
    VOTING_CHANNEL_WRITE,
    #[strum(serialize = "trustee-create")]
    TRUSTEE_CREATE,
    #[strum(serialize = "trustee-read")]
    TRUSTEE_READ,
    #[strum(serialize = "trustee-write")]
    TRUSTEE_WRITE,
    #[strum(serialize = "tally-read")]
    TALLY_READ,
    #[strum(serialize = "trustee-ceremony")]
    TRUSTEE_CEREMONY,
    // register a trustee runner for keys sealed to the HSM
    #[strum(serialize = "trustee-keys-register")]
    TRUSTEE_KEYS_REGISTER,
    #[strum(serialize = "tally-start")]
    TALLY_START,
    #[strum(serialize = "tally-write")]
    TALLY_WRITE,
    #[strum(serialize = "tally-results-read")]
    TALLY_RESULTS_READ,
    #[strum(serialize = "publish-read")]
    PUBLISH_READ,
    #[strum(serialize = "publish-write")]
    PUBLISH_WRITE,
    /// Generate and publish one election's own publication, not the whole
    /// election event's. `publish-write` covers both.
    #[strum(serialize = "publish-election-write")]
    PUBLISH_ELECTION_WRITE,
    #[strum(serialize = "publish-results-read")]
    PUBLISH_RESULTS_READ,
    #[strum(serialize = "publish-results-write")]
    PUBLISH_RESULTS_WRITE,
    #[strum(serialize = "logs-read")]
    LOGS_READ,
    #[strum(serialize = "tenant-logs-read")]
    TENANT_LOGS_READ,
    #[strum(serialize = "electoral-log-audit")]
    ELECTORAL_LOG_AUDIT,
    #[strum(serialize = "electoral-log-console-read")]
    ELECTORAL_LOG_CONSOLE_READ,
    #[strum(serialize = "electoral-log-console-query")]
    ELECTORAL_LOG_CONSOLE_QUERY,
    #[strum(serialize = "electoral-log-personal-data-read")]
    ELECTORAL_LOG_PERSONAL_DATA_READ,
    #[strum(serialize = "task-queues-read")]
    TASK_QUEUES_READ,
    #[strum(serialize = "task-queues-write")]
    TASK_QUEUES_WRITE,
    #[strum(serialize = "task-queues-query")]
    TASK_QUEUES_QUERY,
    #[strum(serialize = "tasks-read")]
    TASKS_READ,
    #[strum(serialize = "keys-read")]
    KEYS_READ,
    #[strum(serialize = "document-upload")]
    DOCUMENT_UPLOAD,
    #[strum(serialize = "document-download")]
    DOCUMENT_DOWNLOAD,
    #[strum(serialize = "document-password-read")]
    DOCUMENT_PASSWORD_READ,
    #[strum(serialize = "admin-ceremony")]
    ADMIN_CEREMONY,
    #[strum(serialize = "admin-dashboard-view")]
    ADMIN_DASHBOARD_VIEW,
    // see the configurable monitoring dashboards
    #[strum(serialize = "monitoring-view")]
    MONITORING_VIEW,
    // edit their widgets, dashboards and themes, or reset them to a preset
    #[strum(serialize = "monitoring-configure")]
    MONITORING_CONFIGURE,
    // record helpdesk issues in Step's issue log and change their status
    #[strum(serialize = "monitoring-helpdesk-write")]
    MONITORING_HELPDESK_WRITE,
    #[strum(serialize = "tally-sheet-view")]
    TALLY_SHEET_VIEW,
    #[strum(serialize = "tally-sheet-create")]
    TALLY_SHEET_CREATE,
    #[strum(serialize = "tally-sheet-review")]
    TALLY_SHEET_REVIEW,
    #[strum(serialize = "tally-sheet-import-view")]
    TALLY_SHEET_IMPORT_VIEW,
    #[strum(serialize = "tally-sheet-import-create")]
    TALLY_SHEET_IMPORT_CREATE,
    #[strum(serialize = "tally-sheet-import-review")]
    TALLY_SHEET_IMPORT_REVIEW,
    #[strum(serialize = "tally-recount-execute")]
    TALLY_RECOUNT_EXECUTE,
    #[strum(serialize = "document-read")]
    DOCUMENT_READ,
    #[strum(serialize = "document-write")]
    DOCUMENT_WRITE,
    #[strum(serialize = "support-material-read")]
    SUPPORT_MATERIAL_READ,
    #[strum(serialize = "support-material-write")]
    SUPPORT_MATERIAL_WRITE,
    #[strum(serialize = "miru-create")]
    MIRU_CREATE,
    #[strum(serialize = "miru-download")]
    MIRU_DOWNLOAD,
    #[strum(serialize = "miru-send")]
    MIRU_SEND,
    #[strum(serialize = "miru-sign")]
    MIRU_SIGN,
    #[strum(serialize = "service-account")]
    SERVICE_ACCOUNT,
    #[strum(serialize = "datafix-account")]
    DATAFIX_ACCOUNT,
    #[strum(serialize = "contest-write")]
    CONTEST_WRITE,
    #[strum(serialize = "contest-read")]
    CONTEST_READ,
    #[strum(serialize = "contest-create")]
    CONTEST_CREATE,
    #[strum(serialize = "contest-delete")]
    CONTEST_DELETE,
    #[strum(serialize = "candidate-write")]
    CANDIDATE_WRITE,
    #[strum(serialize = "candidate-read")]
    CANDIDATE_READ,
    #[strum(serialize = "candidate-create")]
    CANDIDATE_CREATE,
    #[strum(serialize = "candidate-delete")]
    CANDIDATE_DELETE,
    #[strum(serialize = "permission-label-write")]
    PERMISSION_LABEL_WRITE,
    #[strum(serialize = "scheduled-event-write")]
    SCHEDULED_EVENT_WRITE,
    #[strum(serialize = "report-write")]
    REPORT_WRITE,
    #[strum(serialize = "report-read")]
    REPORT_READ,
    #[strum(serialize = "cloudflare-write")]
    CLOUDFLARE_WRITE,
    #[strum(serialize = "gold")]
    GOLD,
    // gold with an OTP: the step-up sign-in that opens sealed trustee keys
    #[strum(serialize = "gold-mfa")]
    GOLD_MFA,
    #[strum(serialize = "silver")]
    SILVER,
    #[strum(serialize = "election-create")]
    ELECTION_CREATE,
    #[strum(serialize = "election-read")]
    ELECTION_READ,
    #[strum(serialize = "election-write")]
    ELECTION_WRITE,
    #[strum(serialize = "election-delete")]
    ELECTION_DELETE,
    #[strum(serialize = "election-event-data-tab")]
    ELECTION_EVENT_DATA_TAB,
    #[strum(serialize = "election-event-voters-tab")]
    ELECTION_EVENT_VOTERS_TAB,
    #[strum(serialize = "election-event-areas-tab")]
    ELECTION_EVENT_AREAS_TAB,
    #[strum(serialize = "election-event-keys-tab")]
    ELECTION_EVENT_KEYS_TAB,
    #[strum(serialize = "election-event-tally-tab")]
    ELECTION_EVENT_TALLY_TAB,
    #[strum(serialize = "election-event-publish-tab")]
    ELECTION_EVENT_PUBLISH_TAB,
    #[strum(serialize = "election-event-tasks-tab")]
    ELECTION_EVENT_TASKS_TAB,
    #[strum(serialize = "election-event-logs-tab")]
    ELECTION_EVENT_LOGS_TAB,
    #[strum(serialize = "election-event-scheduled-tab")]
    ELECTION_EVENT_SCHEDULED_TAB,
    #[strum(serialize = "election-event-reports-tab")]
    ELECTION_EVENT_REPORTS_TAB,
    #[strum(serialize = "election-event-ivr-tab")]
    ELECTION_EVENT_IVR_TAB,
    #[strum(serialize = "election-event-cas-tab")]
    ELECTION_EVENT_CAS_TAB,
    #[strum(serialize = "ca-read")]
    CA_READ,
    #[strum(serialize = "ca-write")]
    CA_WRITE,
    #[strum(serialize = "election-data-tab")]
    ELECTION_DATA_TAB,
    #[strum(serialize = "election-voters-tab")]
    ELECTION_VOTERS_TAB,
    #[strum(serialize = "election-publish-tab")]
    ELECTION_PUBLISH_TAB,
    #[strum(serialize = "users-menu")]
    USERS_MENU,
    #[strum(serialize = "settings-menu")]
    SETTINGS_MENU,
    #[strum(serialize = "templates-menu")]
    TEMPLATES_MENU,
    #[strum(serialize = "settings-election-types-tab")]
    SETTINGS_ELECTION_TYPES_TAB,
    #[strum(serialize = "settings-voting-channels-tab")]
    SETTINGS_VOTING_CHANNELS_TAB,
    #[strum(serialize = "settings-templates-tab")]
    SETTINGS_TEMPLATES_TAB,
    #[strum(serialize = "settings-languages-tab")]
    SETTINGS_LANGUAGES_TAB,
    #[strum(serialize = "settings-localization-tab")]
    SETTINGS_LOCALIZATION_TAB,
    #[strum(serialize = "settings-look-feel-tab")]
    SETTINGS_LOOK_FEEL_TAB,
    #[strum(serialize = "settings-trustees-tab")]
    SETTINGS_TRUSTEES_TAB,
    #[strum(serialize = "settings-countries-tab")]
    SETTINGS_COUNTRIES_TAB,
    #[strum(serialize = "application-read")]
    APPLICATION_READ,
    #[strum(serialize = "application-write")]
    APPLICATION_WRITE,
    // save a new version of the enrollment approval matrix
    #[strum(serialize = "readiness-check")]
    READINESS_CHECK,
    #[strum(serialize = "approval-matrix-write")]
    APPROVAL_MATRIX_WRITE,
    #[strum(serialize = "ee-voters-columns")]
    EE_VOTERS_COLUMNS,
    #[strum(serialize = "ee-voters-filters")]
    EE_VOTERS_FILTERS,
    #[strum(serialize = "ee-voters-logs")]
    EE_VOTERS_LOGS,
    #[strum(serialize = "voter-import")]
    VOTER_IMPORT,
    #[strum(serialize = "voter-export")]
    VOTER_EXPORT,
    #[strum(serialize = "voter-delete")]
    VOTER_DELETE,
    #[strum(serialize = "voter-manually-verify")]
    VOTER_MANUALLY_VERIFY,
    #[strum(serialize = "voter-change-password")]
    VOTER_CHANGE_PASSWORD,
    #[strum(serialize = "voter-information-letter")]
    VOTER_INFORMATION_LETTER,
    #[strum(serialize = "election-event-localization-selector")]
    EE_LOCALIZATION_SELECTOR,
    #[strum(serialize = "localization-create")]
    LOCALIZATION_CREATE,
    #[strum(serialize = "localization-read")]
    LOCALIZATION_READ,
    #[strum(serialize = "localization-write")]
    LOCALIZATION_WRITE,
    #[strum(serialize = "localization-delete")]
    LOCALIZATION_DELETE,
    #[strum(serialize = "area-create")]
    AREA_CREATE,
    #[strum(serialize = "area-delete")]
    AREA_DELETE,
    #[strum(serialize = "area-export")]
    AREA_EXPORT,
    #[strum(serialize = "area-import")]
    AREA_IMPORT,
    #[strum(serialize = "area-upsert")]
    AREA_UPSERT,
    #[strum(serialize = "election-event-areas-columns")]
    EE_AREAS_COLUMNS,
    #[strum(serialize = "election-event-areas-filters")]
    EE_AREAS_FILTERS,
    #[strum(serialize = "election-event-tasks-back-button")]
    EE_TASKS_BACK_BUTTON,
    #[strum(serialize = "election-event-tasks-columns")]
    EE_TASKS_COLUMNS,
    #[strum(serialize = "election-event-tasks-filters")]
    EE_TASKS_FILTERS,
    #[strum(serialize = "task-export")]
    TASKS_EXPORT,
    #[strum(serialize = "tenant-logs-export")]
    TENANT_LOGS_EXPORT,
    #[strum(serialize = "logs-export")]
    LOGS_EXPORT,
    #[strum(serialize = "election-event-logs-columns")]
    EE_LOGS_COLUMNS,
    #[strum(serialize = "election-events-logs-filters")]
    EE_LOGS_FILTERS,
    #[strum(serialize = "election-event-scheduled-event-columns")]
    EE_SCHEDULED_EVENT_COLUMNS,
    #[strum(serialize = "scheduled-event-create")]
    SCHEDULED_EVENT_CREATE,
    #[strum(serialize = "scheduled-event-delete")]
    SCHEDULED_EVENT_DELETE,
    #[strum(serialize = "election-event-reports-columns")]
    EE_REPORTS_COLUMNS,
    #[strum(serialize = "report-create")]
    REPORT_CREATE,
    #[strum(serialize = "report-delete")]
    REPORT_DELETE,
    #[strum(serialize = "report-generate")]
    REPORT_GENERATE,
    #[strum(serialize = "report-preview")]
    REPORT_PREVIEW,
    #[strum(serialize = "transmission-report-generate")]
    TRANSMISSION_REPORT_GENERATE,
    #[strum(serialize = "application-export")]
    APPLICATION_EXPORT,
    #[strum(serialize = "application-import")]
    APPLICATION_IMPORT,
    #[strum(serialize = "election-event-publish-preview")]
    EE_PUBLISH_PREVIEW,
    #[strum(serialize = "election-event-publish-back-button")]
    EE_PUBLISH_BACK_BUTTON,
    #[strum(serialize = "election-event-publish-columns")]
    EE_PUBLISH_COLUMNS,
    #[strum(serialize = "election-event-publish-filters")]
    EE_PUBLISH_FILTERS,
    #[strum(serialize = "publish-create")]
    PUBLISH_CREATE,
    #[strum(serialize = "publish-regenerate")]
    PUBLISH_REGENERATE,
    #[strum(serialize = "publish-export")]
    PUBLISH_EXPORT,
    #[strum(serialize = "publish-start-voting")]
    PUBLISH_START_VOTING,
    #[strum(serialize = "publish-pause-voting")]
    PUBLISH_PAUSE_VOTING,
    #[strum(serialize = "publish-stop-voting")]
    PUBLISH_STOP_VOTING,
    #[strum(serialize = "publish-changes")]
    PUBLISH_CHANGES,
    #[strum(serialize = "election-event-publish-view")]
    EE_PUBLISH_VIEW,
    #[strum(serialize = "election-event-keys-columns")]
    EE_KEYS_COLUMNS,
    #[strum(serialize = "create-ceremony")]
    CREATE_CEREMONY,
    #[strum(serialize = "export-ceremony")]
    EXPORT_CEREMONY,
    #[strum(serialize = "trustees-export")]
    TRUSTEES_EXPORT,
    #[strum(serialize = "election-event-tally-columns")]
    EE_TALLY_COLUMNS,
    #[strum(serialize = "election-event-tally-back-button")]
    EE_TALLY_BACK_BUTTON,
    #[strum(serialize = "transmition-ceremony")]
    TRANSMITION_CEREMONY,
    #[strum(serialize = "admin-ip-address-view")]
    ADMIN_IP_ADDRESS_VIEW,
    #[strum(serialize = "election-ip-address-view")]
    ELECTION_IP_ADDRESS_VIEW,
    #[strum(serialize = "election-dashboard-tab")]
    ELECTION_DASHBOARD_TAB,
    #[strum(serialize = "user-import")]
    USER_IMPORT,
    // permission to edit a voter that has already cast a vote
    #[strum(serialize = "voter-voted-edit")]
    VOTER_VOTED_EDIT,
    // permission to edit voter fields: email and mobile number
    #[strum(serialize = "voter-email-tlf-edit")]
    VOTER_EMAIL_TLF_EDIT,
    #[strum(serialize = "google-meet-link")]
    GOOGLE_MEET_LINK,
    #[strum(serialize = "generate-preview")]
    GENERATE_PREVIEW,
    #[strum(serialize = "preview-read")]
    PREVIEW_READ,
    #[strum(serialize = "tally-resolution-submit")]
    TALLY_RESOLUTION_SUBMIT,
    #[strum(serialize = "phone-blacklist-read")]
    PHONE_BLACKLIST_READ,
    #[strum(serialize = "phone-blacklist-create")]
    PHONE_BLACKLIST_CREATE,
    #[strum(serialize = "phone-blacklist-update")]
    PHONE_BLACKLIST_UPDATE,
    #[strum(serialize = "phone-blacklist-delete")]
    PHONE_BLACKLIST_DELETE,
    #[strum(serialize = "messaging-account-read")]
    MESSAGING_ACCOUNT_READ,
    #[strum(serialize = "messaging-account-write")]
    MESSAGING_ACCOUNT_WRITE,
    #[strum(serialize = "messaging-config-write")]
    MESSAGING_CONFIG_WRITE,
    /// Reads the event's messaging configuration, the safe account fields
    /// and the delivery ledger: the event tab, Logs and the voter drawer.
    #[strum(serialize = "messaging-config-read")]
    MESSAGING_CONFIG_READ,
    #[strum(serialize = "election-event-voter-list-reconciliation")]
    ELECTION_EVENT_VOTER_LIST_SYNC,
    // show the Election Event > Signatures tab
    #[strum(serialize = "election-event-signatures-tab")]
    ELECTION_EVENT_SIGNATURES_TAB,
    // read the protected actions and their signing rules
    #[strum(serialize = "signing-rules-read")]
    SIGNING_RULES_READ,
    // edit signing rules
    #[strum(serialize = "signing-rules-write")]
    SIGNING_RULES_WRITE,
    // read staff issuers, certificate checks and registered certificates
    #[strum(serialize = "signing-certificates-read")]
    SIGNING_CERTIFICATES_READ,
    // import and remove trusted staff issuers
    #[strum(serialize = "signing-issuers-write")]
    SIGNING_ISSUERS_WRITE,
    // change the certificate checks
    #[strum(serialize = "signing-checks-write")]
    SIGNING_CHECKS_WRITE,
    // register a staff certificate to a person
    #[strum(serialize = "signing-certificates-register")]
    SIGNING_CERTIFICATES_REGISTER,
    // revoke a registered staff certificate
    #[strum(serialize = "signing-certificates-revoke")]
    SIGNING_CERTIFICATES_REVOKE,
    // read signing requests (limited by permission labels)
    #[strum(serialize = "signing-requests-read")]
    SIGNING_REQUESTS_READ,
    // cancel someone else's waiting signing request
    #[strum(serialize = "signing-requests-cancel")]
    SIGNING_REQUESTS_CANCEL,
    // export signing requests as CSV
    #[strum(serialize = "signing-requests-export")]
    SIGNING_REQUESTS_EXPORT,
    // sign a protected action: `sign-<action id>` (see `signing::SigningAction`)
    #[strum(serialize = "sign-initialize-voting")]
    SIGN_INITIALIZE_VOTING,
    #[strum(serialize = "sign-open-voting")]
    SIGN_OPEN_VOTING,
    #[strum(serialize = "sign-close-voting")]
    SIGN_CLOSE_VOTING,
    #[strum(serialize = "sign-generate-election-returns")]
    SIGN_GENERATE_ELECTION_RETURNS,
    #[strum(serialize = "sign-generate-reports")]
    SIGN_GENERATE_REPORTS,
    #[strum(serialize = "sign-generate-vvpat")]
    SIGN_GENERATE_VVPAT,
    #[strum(serialize = "sign-transmit-results")]
    SIGN_TRANSMIT_RESULTS,
    #[strum(serialize = "sign-approve-voter")]
    SIGN_APPROVE_VOTER,
    #[strum(serialize = "sign-authorize-manual-verification")]
    SIGN_AUTHORIZE_MANUAL_VERIFICATION,
    #[strum(serialize = "sign-approve-configuration")]
    SIGN_APPROVE_CONFIGURATION,
    #[strum(serialize = "sign-change-signing-rules")]
    SIGN_CHANGE_SIGNING_RULES,
    #[strum(serialize = "sign-key-ceremony")]
    SIGN_KEY_CEREMONY,
    #[strum(serialize = "sign-tally-key")]
    SIGN_TALLY_KEY,
}

#[allow(non_camel_case_types)]
#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum VoterPermissions {
    #[strum(serialize = "user")]
    CAST_VOTE,
    #[strum(serialize = "ack-support-materials")]
    ACK_SUPPORT_MATERIALS,
}

/// Hasura roles the platform manages itself: Hasura's built-in `admin` and
/// the roles held only by platform service accounts and super admins. Realm
/// roles are never created, assigned or imported under these names.
#[derive(Display, Debug, PartialEq, Eq, Clone, Copy, EnumString, EnumIter)]
#[strum(ascii_case_insensitive)]
pub enum ReservedHasuraRole {
    #[strum(serialize = "admin")]
    Admin,
    #[strum(serialize = "service-account")]
    ServiceAccount,
    #[strum(serialize = "datafix-account")]
    DatafixAccount,
    #[strum(serialize = "super-admin-user")]
    SuperAdminUser,
    #[strum(serialize = "cli-account-admin")]
    CliAccountAdmin,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum RealmRolePolicy {
    Ordinary,
    Reserved(ReservedHasuraRole),
}

impl RealmRolePolicy {
    /// Ignores ASCII case and surrounding whitespace in `role_name`.
    pub fn classify(role_name: &str) -> Self {
        match role_name.trim().parse::<ReservedHasuraRole>() {
            Ok(role) => Self::Reserved(role),
            Err(_) => Self::Ordinary,
        }
    }

    pub fn require_ordinary(
        role_name: &str,
    ) -> Result<(), ReservedRealmRoleError> {
        match Self::classify(role_name) {
            Self::Ordinary => Ok(()),
            Self::Reserved(role) => Err(ReservedRealmRoleError(role)),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct ReservedRealmRoleError(pub ReservedHasuraRole);

impl fmt::Display for ReservedRealmRoleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Permission `{}` is reserved and cannot be created or assigned",
            self.0
        )
    }
}

impl std::error::Error for ReservedRealmRoleError {}

#[cfg(test)]
#[path = "permissions_tests.rs"]
mod permissions_tests;
