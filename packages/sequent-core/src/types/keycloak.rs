// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use strum_macros::{Display, EnumString};

/// A voter can be disabled:
///
/// Via Datafix delete-voter end point.
///
/// A call to Datafix mark-voted.
///
/// Reconciliation, which writes the same two reasons for a file row that is
/// deleted or voted through another channel.
///
/// An administrator in the admin portal, who can write any comment.
pub const DISABLE_COMMENT: &str = "disable-comment";
pub const DISABLE_REASON_DELETE_CALL: &str =
    "Disable reason: datafix call to delete-voter endpoint";
pub const DISABLE_REASON_MARKVOTED_CALL: &str =
    "Disable reason: Voter marked as voted via other channel";

/// If there is a call to Datafix mark-voted, we disable the voter and set this
/// value to signal the channel e.g "PHONE", "POST"... whatsoever
///
/// If there is a call to Datafix unmark-voted, we reset this attribute to NONE
/// and re-enable the voter only when mark-voted was what disabled it.
///
/// An online vote that VoterView accepts sets it to
/// `VOTED_CHANNEL_INTERNET_VALUE`, and disabling the voter from the admin
/// portal resets it.
///
/// In addition the voter list, when setting the has_voted flag will check if
/// this attribute is set, then set has_voted true.
pub const VOTED_CHANNEL: &str = "voted-channel";
pub const VOTED_CHANNEL_INTERNET_VALUE: &str = "Internet";
pub const ATTR_RESET_VALUE: &str = "NONE";

pub const AREA_ID_ATTR_NAME: &str = "area-id";

/// List of Support Material document ids the voter has acknowledged (opened
/// and confirmed reading), recorded when `SupportMaterialsPolicy` is
/// `MandatoryForVoting`. Mirrors `VOTED_CHANNEL`: a plain Keycloak user
/// attribute, scoped per voter per Election Event since each Election Event
/// has its own realm.
///
/// The realm's declarative User Profile (`GET/PUT
/// /admin/realms/{realm}/users/profile`) must list this attribute, or the
/// Keycloak Admin REST API silently drops it on write. It is declared in
/// `packages/step-cli/data/{mock,test-election-template}.json`'s
/// `keycloak_event_realm.components["org.keycloak.userprofile.UserProfileProvider"]`;
/// any other event-realm provisioning path needs the same declaration.
pub const SUPPORT_MATERIALS_ACKNOWLEDGED_ATTR_NAME: &str =
    "support-materials-acknowledged";

/// Per-voter vote weight, used when the election event weighted voting policy
/// is `voters-weighted-voting`. A voter without this attribute votes with
/// `DEFAULT_VOTE_WEIGHT`.
pub const VOTE_WEIGHT_ATTR_NAME: &str = "vote-weight";
pub const DEFAULT_VOTE_WEIGHT: u64 = 1;
pub const MIN_VOTE_WEIGHT: u64 = 1;
/// Upper bound for a single voter weight. Bounds the batches a voter's
/// ciphertext appears in, via `VOTE_WEIGHT_BATCHES`; a voter adds at most one
/// ciphertext to any one batch.
pub const MAX_VOTE_WEIGHT: u64 = 100_000;
/// Upper bound for the summed weight of one contest area. `MAX_VOTE_WEIGHT`
/// alone bounds a single voter, not the total. This no longer bounds the mix
/// batch, which is now at most one ciphertext per voter: it bounds the
/// plaintexts the tally materialises after mixing, by repeating each batch's
/// decrypted votes by that batch's multiplier. That expansion is one
/// allocation, and an oversized request aborts the process rather than
/// returning an error.
pub const MAX_TOTAL_VOTE_WEIGHT: u64 = 1_000_000;

/// Board batches reserved per contest area under `VOTERS_WEIGHTED_VOTING`: one
/// per bit of `MAX_VOTE_WEIGHT`, since a voter's weight is applied by placing
/// their ciphertext in the batch for each bit that weight sets. Derived from
/// `MAX_VOTE_WEIGHT` so the two cannot drift apart.
pub const VOTE_WEIGHT_BATCHES: u32 =
    u64::BITS - MAX_VOTE_WEIGHT.leading_zeros();

/// Below this many voters, a batch is small enough that mixing it protects
/// little: its plaintexts are published, so a batch holding one ballot
/// publishes that voter's choice. Under voter-weighted voting, which batches
/// are small depends on the spread of weights, not on the bit -- 999 voters at
/// weight 2 and one at weight 3 leave the *lowest* batch holding a single
/// ballot. `BatchAnonymityPolicy` decides whether a smaller batch is warned
/// about or refused.
pub const MIN_WEIGHT_BATCH_ANONYMITY: usize = 5;

/// Bit `bit` of `weight` decides whether that voter's ciphertext goes into the
/// batch whose multiplier is `2^bit`. Summing `2^bit` over the set bits
/// reconstructs the weight exactly, which is what makes the tally correct.
pub fn weight_has_bit(weight: u64, bit: u32) -> bool {
    bit < VOTE_WEIGHT_BATCHES && (weight >> bit) & 1 == 1
}

/// The multiplier windmill applies to the batch for `bit` after mixing, by
/// repeating that batch's plaintexts. Velvet never sees it: the expansion has
/// already happened by the time the decoded ballots reach it.
///
/// `None` outside the batches a contest area owns, rather than a shifted-out
/// `1`, which would silently count a batch at the wrong weight.
pub fn weight_bit_multiplier(bit: u32) -> Option<u64> {
    if bit >= VOTE_WEIGHT_BATCHES {
        return None;
    }
    Some(1u64 << bit)
}

/// The form in which Keycloak stores a username and in which it looks one up:
/// lowercased, with nothing trimmed. Any lookup or insert keyed on a username
/// that did not come from Keycloak itself must go through this function.
pub fn normalize_username(username: &str) -> String {
    username.to_lowercase()
}

#[cfg(test)]
mod normalize_username_tests {
    use super::normalize_username;

    #[test]
    fn normalize_username_lowercases_ascii_letters() {
        assert_eq!(normalize_username("AB12"), "ab12");
        assert_eq!(normalize_username("aB-12_c"), "ab-12_c");
    }

    #[test]
    fn normalize_username_keeps_lowercase_and_numeric_usernames() {
        assert_eq!(normalize_username("ab12"), "ab12");
        assert_eq!(normalize_username("17695"), "17695");
    }

    #[test]
    fn normalize_username_lowercases_non_ascii_letters() {
        assert_eq!(normalize_username("ÑANDÚ-É1"), "ñandú-é1");
    }

    #[test]
    fn normalize_username_does_not_trim() {
        assert_eq!(normalize_username(" AB12 "), " ab12 ");
    }
}

pub const DATE_OF_BIRTH: &str = "dateOfBirth";
pub const AUTHORIZED_ELECTION_IDS_NAME: &str = "authorized-election-ids";
pub const TENANT_ID_ATTR_NAME: &str = "tenant-id";
pub const PERMISSION_TO_EDIT: &str = "admin";
pub const MOBILE_PHONE_ATTR_NAME: &str = "sequent.read-only.mobile-number";
/// The voter's one channel (a `MessageChannel`); see `voter_channel`.
pub const MESSAGE_CHANNEL_ATTR_NAME: &str = "sequent.read-only.message-channel";
/// E.164 number of the voter's WhatsApp, Viber or SMS channel.
pub const MESSAGE_NUMBER_ATTR_NAME: &str = "sequent.read-only.message-number";
pub const WHATSAPP_NUMBER_ATTR_NAME: &str = "sequent.read-only.whatsapp-number";
pub const VIBER_NUMBER_ATTR_NAME: &str = "sequent.read-only.viber-number";
/// Page-scoped ID, valid only for `MESSENGER_PAGE_ATTR_NAME`.
pub const MESSENGER_ID_ATTR_NAME: &str = "sequent.read-only.messenger-id";
pub const MESSENGER_PAGE_ATTR_NAME: &str = "sequent.read-only.messenger-page";
/// Channels whose address the voter proved with a code.
pub const VERIFIED_CHANNELS_ATTR_NAME: &str =
    "sequent.read-only.verified-channels";
pub const MESSAGE_CONSENT_ATTR_NAME: &str = "sequent.read-only.message-consent";
/// Keycloak's attribute for the user's language.
pub const LOCALE_ATTR_NAME: &str = "locale";
pub const FIRST_NAME: &str = "firstName";
pub const LAST_NAME: &str = "lastName";
pub const FIRST_NAME_ATTRIBUTE: &str = "first_name";
pub const LAST_NAME_ATTRIBUTE: &str = "last_name";
pub const PERMISSION_LABELS: &str = "permission_labels";
pub const TRUSTEE_ATTR_NAME: &str = "trustee";
pub const REALM_ATTR_VOTER_CERTIFICATE_POLICY: &str =
    "voter-certificate-policy";
/// Mirror the event's presentation policies of the same names, for the login
/// pages, which cannot read the presentation.
pub const REALM_ATTR_VOTER_ACCESSIBILITY_SETTINGS_POLICY: &str =
    "voter-accessibility-settings-policy";
pub const REALM_ATTR_AUDIO_INSTRUCTIONS_POLICY: &str =
    "audio-instructions-policy";
pub const REALM_ATTR_CREDENTIAL_INPUT_POLICY: &str = "credential-input-policy";
pub const REALM_ATTR_CREDENTIAL_INPUT_PATTERN: &str =
    "credential-input-pattern";
pub const REALM_ATTR_CREDENTIAL_INPUT_PLACEHOLDER: &str =
    "credential-input-placeholder";
pub const REALM_ATTR_CREDENTIAL_FIELD_POSITION: &str =
    "credential-field-position";
pub const REALM_ATTR_LOGIN_VALIDATION_POLICY: &str = "login-validation-policy";
pub const MAX_CREDENTIAL_PATTERN_GROUPS: usize = 8;
pub const MAX_CREDENTIAL_PATTERN_GROUP_SIZE: usize = 12;
pub const MAX_CREDENTIAL_PATTERN_TOTAL_SIZE: usize = 64;
pub const CERTIFICATES_IDP_ALIAS: &str = "digital-certificates";

#[allow(non_camel_case_types)]
#[derive(
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum CredentialInputPolicy {
    #[default]
    #[strum(serialize = "standard")]
    #[serde(rename = "standard")]
    STANDARD,
    #[strum(
        serialize = "structured",
        serialize = "pattern",
        to_string = "structured"
    )]
    #[serde(rename = "structured", alias = "pattern")]
    STRUCTURED,
}

#[cfg(test)]
mod credential_input_policy_tests {
    use super::CredentialInputPolicy;

    #[test]
    fn pattern_is_an_input_alias_with_unchanged_canonical_serialization() {
        for value in ["structured", "pattern"] {
            let policy: CredentialInputPolicy = value.parse().unwrap();
            assert_eq!(policy, CredentialInputPolicy::STRUCTURED);
            assert_eq!(policy.to_string(), "structured");
            assert_eq!(
                serde_json::to_string(&policy).unwrap(),
                "\"structured\""
            );
            assert_eq!(
                serde_json::from_value::<CredentialInputPolicy>(
                    serde_json::json!(value)
                )
                .unwrap(),
                policy
            );
        }
    }
}

/// Where the password or PIN field is rendered relative to the identity fields
/// on the attribute-based login page and the registration form.
#[allow(non_camel_case_types)]
#[derive(
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum CredentialFieldPosition {
    #[default]
    #[strum(serialize = "LAST")]
    #[serde(rename = "LAST")]
    LAST,
    #[strum(serialize = "FIRST")]
    #[serde(rename = "FIRST")]
    FIRST,
}

/// Who judges field formats on the attribute-based login page: the browser's
/// own constraint validation, or the authenticator alone.
#[allow(non_camel_case_types)]
#[derive(
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum LoginValidationPolicy {
    #[default]
    #[strum(serialize = "BROWSER")]
    #[serde(rename = "BROWSER")]
    BROWSER,
    #[strum(serialize = "SERVER_ONLY")]
    #[serde(rename = "SERVER_ONLY")]
    SERVER_ONLY,
}

/// Default client ID used by the IVR for system-level interactions.
pub const DEFAULT_IVR_SERVICE_CLIENT_ID: &str = "ivr-service";
/// Client ID used by the IVR for voting.
///  Can't be changed as `authorize_voter_election` depends on its fixed value.
pub const IVR_VOTING_CLIENT_ID: &str = "ivr-voting";

/// Smart Link (external HMAC SSO) realm attributes.
///
/// These configure the Keycloak `election` realm resource that validates
/// externally generated HMAC auth-tokens. The attribute names MUST stay in sync
/// with the constants in the Keycloak extension `HmacSmartLink.java`.
///
/// Smart Link is disabled unless `smart-link-enabled` is `true`. When enabled,
/// the shared secret is the symmetric key the external application uses to sign
/// auth-tokens; it must match the value configured on the external side.
pub const REALM_ATTR_SMARTLINK_ENABLED: &str = "smart-link-enabled";
pub const REALM_ATTR_SMARTLINK_SHARED_SECRET: &str = "smart-link-shared-secret";
/// Seconds an auth-token stays valid after its embedded timestamp (default 90).
pub const REALM_ATTR_SMARTLINK_TIMEOUT_SECS: &str = "smart-link-timeout-secs";
/// Tolerance, in seconds, for the token being slightly ahead of Keycloak's
/// clock (default 5). Future-dated tokens beyond this are rejected.
pub const REALM_ATTR_SMARTLINK_CLOCK_SKEW_SECS: &str =
    "smart-link-clock-skew-secs";
/// OIDC client the voter is logged into (default `voting-portal`).
pub const REALM_ATTR_SMARTLINK_CLIENT_ID: &str = "smart-link-client-id";
/// Comma-separated request/user attributes that must match after HMAC validation.
pub const REALM_ATTR_SMARTLINK_REQUIRED_ATTRIBUTES: &str =
    "smart-link-required-attributes";

/// Maximum accepted length of the Smart Link shared secret.
pub const SMARTLINK_SHARED_SECRET_MAX_LEN: usize = 1000;
/// Maximum accepted length of the comma-separated Smart Link required attributes.
pub const SMARTLINK_REQUIRED_ATTRIBUTES_MAX_LEN: usize = 1000;

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UserArea {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct VotesInfo {
    pub election_id: String,
    pub num_votes: usize,
    #[serde(default, skip_serializing)]
    pub last_voted_at: String,
}

#[derive(
    Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone, Default,
)]
pub struct User {
    pub id: Option<String>,
    pub attributes: Option<HashMap<String, Vec<String>>>,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub enabled: Option<bool>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub username: Option<String>,
    pub area: Option<UserArea>,
    pub votes_info: Option<Vec<VotesInfo>>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct Permission {
    pub id: Option<String>,
    pub attributes: Option<HashMap<String, Vec<String>>>,
    pub container_id: Option<String>,
    pub description: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct Role {
    pub id: Option<String>,
    pub name: Option<String>,
    pub permissions: Option<Vec<String>>,
    pub access: Option<HashMap<String, bool>>,
    pub attributes: Option<HashMap<String, Vec<String>>>,
    pub client_roles: Option<HashMap<String, Vec<String>>>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UPAttributePermissions {
    pub edit: Option<Vec<String>>,
    pub view: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UPAttributeSelector {
    pub scopes: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UPAttributeRequired {
    pub roles: Option<Vec<String>>,
    pub scopes: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UserProfileAttribute {
    pub annotations: Option<HashMap<String, Value>>,
    pub display_name: Option<String>,
    pub group: Option<String>,
    pub multivalued: Option<bool>,
    pub name: Option<String>,
    pub required: Option<UPAttributeRequired>,
    pub validations: Option<HashMap<String, HashMap<String, Value>>>,
    pub permissions: Option<UPAttributePermissions>,
    pub selector: Option<UPAttributeSelector>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UserProfileAttributeGroup {
    pub annotations: Option<HashMap<String, Value>>,
    pub display_description: Option<String>,
    pub display_header: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct UserProfileConfiguration {
    pub attributes: Vec<UserProfileAttribute>,
    pub groups: Vec<UserProfileAttributeGroup>,
}
