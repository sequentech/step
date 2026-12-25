// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform hears about an application.

use super::{note, typed};
use ik_core::{Error, Result, credential::Given, settings::OtpPolicy};
use ik_crypto::{PasswordHash, Secret};
use ik_login::Turn;
use ik_store::{CredentialRow, UserRow};
use ironkeep::{ik_core, ik_crypto, ik_login, ik_store};
use sequent_common::names::user;
use sequent_messaging::contacts::{Consent, consent_version, is_contact, persist};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// How a step has established who the voter is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IdentityMethod {
    /// A provider has checked document and face.
    Verified,
    /// The voter has typed the data of the document. People look at it.
    ManualEntry,
}

/// What happens to an application that matches nobody in the census.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NoMatchingVoterPolicy {
    #[default]
    Reject,
    PendingApproval,
}

impl NoMatchingVoterPolicy {
    /// Whatever is not known rejects.
    pub fn parse(setting: Option<&str>) -> Self {
        match setting.map(str::trim) {
            Some("PENDING_APPROVAL") => Self::PendingApproval,
            _ => Self::Reject,
        }
    }
}

/// The second factor that a voter wants to have after the enrollment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SecondFactor {
    MessageCode,
    AuthenticatorApp,
}

/// The names in a setting such as `search-attributes`.
pub(super) fn names(setting: Option<&str>) -> Vec<String> {
    setting.unwrap_or_default().split(',').filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// A credential as the admin API takes it: whoever approves an application later gives it to the voter.
/// It has secrets in it, so nothing prints it.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NewCredential {
    pub r#type: &'static str,
    pub created_date: i64,
    pub secret_data: String,
    pub credential_data: String,
}

impl NewCredential {
    pub fn password(hash: &PasswordHash, now: i64) -> Self {
        let (secret, data) = hash.to_stored();
        Self { r#type: "password", created_date: now, secret_data: secret.expose().to_owned(), credential_data: data }
    }

    /// Says that the user gets codes in messages. There is no secret in it.
    pub fn message_codes(now: i64) -> Self {
        Self {
            r#type: "message-otp",
            created_date: now,
            secret_data: json!({"nothing": "nothing"}).to_string(),
            credential_data: json!({"isSetup": true}).to_string(),
        }
    }

    /// An app that makes codes from a secret, as the policy of the realm wants them.
    pub fn app(secret: &Secret, policy: &OtpPolicy, now: i64) -> Self {
        let params = policy.params();
        let data = json!({
            "subType": if policy.counter_based { "hotp" } else { "totp" }, "digits": params.digits, "period": params.period,
            "counter": if policy.counter_based { policy.initial_counter } else { 0 }, "algorithm": params.alg.as_str(),
        });
        Self {
            r#type: "otp",
            created_date: now,
            secret_data: json!({"value": secret.expose()}).to_string(),
            credential_data: data.to_string(),
        }
    }

    /// The same for the store.
    pub fn to_row(&self, user: &str) -> Result<CredentialRow> {
        let rep = serde_json::to_value(self).and_then(serde_json::from_value).map_err(Error::internal)?;
        match Given::from_rep(rep, user, 0, self.created_date)? {
            Given::Stored(row) => Ok(row),
            Given::Password(_) => Err(Error::internal("a credential is a password")),
        }
    }
}

/// The settings of the step that others need to know, too.
#[derive(Clone, Debug)]
pub(super) struct Rules {
    pub search: String,
    pub unset: String,
    pub update: String,
    pub no_match: NoMatchingVoterPolicy,
}

impl Rules {
    pub fn of(turn: &Turn) -> Self {
        let text = |name: &str| turn.setting(name).unwrap_or_default().to_owned();
        Self {
            search: text("search-attributes"),
            unset: text("unset-attributes"),
            update: text("update-attributes"),
            no_match: NoMatchingVoterPolicy::parse(turn.setting("no-matching-voter-policy")),
        }
    }

    /// What goes along with an application.
    pub fn annotations(
        &self,
        session: &str,
        method: Option<IdentityMethod>,
        credentials: &[NewCredential],
    ) -> Result<Value> {
        let mut annotations = json!({
            "search-attributes": self.search,
            "update-attributes": self.update,
            "unset-attributes": self.unset,
            "credentials": serde_json::to_value(credentials).map_err(Error::internal)?,
            "sessionId": session,
            "no-matching-voter-policy": self.no_match,
        });
        if let (Some(method), Some(members)) = (method, annotations.as_object_mut()) {
            members.insert(note::IDENTITY_METHOD.to_owned(), json!(method));
        }
        Ok(annotations)
    }
}

/// The identity method that an earlier step has noted. Nothing counts as verified by default.
pub(super) fn identity_method(turn: &Turn) -> Option<IdentityMethod> {
    let method = turn.note(note::IDENTITY_METHOD);
    if method.is_none() && turn.note::<Value>(note::IDENTITY_METHOD).is_some() {
        tracing::warn!("an enrollment has an identity method that nobody knows");
    }
    method
}

/// What the voter has typed, by the names of the attributes in the profile of the realm.
pub(super) fn applicant(turn: &Turn) -> Map<String, Value> {
    let names = turn.realm.profile.attributes.iter().map(|attribute| attribute.name.as_str());
    let names = names.filter(|name| !user::CONTACTS.contains(name));
    let mut applicant: Map<_, _> =
        names.filter_map(|name| Some((name.to_owned(), Value::String(typed(turn, name)?)))).collect();
    applicant.extend(channel(turn));
    applicant
}

/// The channel that a code has proven, under the names that the platform writes into the voter when somebody approves the
/// application. Nothing of it comes from the form.
fn channel(turn: &Turn) -> impl Iterator<Item = (String, Value)> + use<> {
    let mut proven = UserRow::default();
    persist(&mut proven, turn, consent(turn));
    let first = |(name, values): (String, Vec<String>)| Some((name, Value::String(values.into_iter().next()?)));
    proven.attributes.0.into_iter().filter_map(first)
}

/// What the voter has agreed to, if they have.
pub(super) fn consent(turn: &Turn) -> Consent<'_> {
    let realm = &turn.realm;
    Consent { organization: realm.display_name(), version: consent_version(realm), now: turn.web.clock.millis() }
}

/// What events say about the voter in the census: the names, and the first value of each attribute, without contacts.
pub(crate) fn attributes_for_events(user: &UserRow) -> String {
    let own = user.attributes.0.iter().filter_map(|(name, values)| Some((name.as_str(), values.first()?)));
    let names = [("firstName", user.first_name.as_ref()), ("lastName", user.last_name.as_ref())];
    let names = names.into_iter().filter_map(|(name, value)| Some((name, value?)));
    let all = own.chain(names).chain([("username", &user.username)]);
    let all = all.filter(|(name, value)| !is_contact(name, value));
    Value::Object(all.map(|(name, value)| (name.to_owned(), Value::String(value.clone()))).collect()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_policies_reject() {
        use NoMatchingVoterPolicy::{PendingApproval, Reject};
        let table = [
            (None, Reject),
            (Some(""), Reject),
            (Some("REJECT"), Reject),
            (Some("PENDING_APPROVAL"), PendingApproval),
            (Some("pending_approval"), Reject),
            (Some("ACCEPT"), Reject),
        ];
        for (setting, policy) in table {
            assert_eq!(NoMatchingVoterPolicy::parse(setting), policy, "{setting:?}");
        }
    }

    #[test]
    fn only_known_identity_methods_count() {
        let parse = |text: &str| serde_json::from_value::<IdentityMethod>(json!(text)).ok();
        assert_eq!(parse("VERIFIED"), Some(IdentityMethod::Verified));
        assert_eq!(parse("MANUAL_ENTRY"), Some(IdentityMethod::ManualEntry));
        for text in ["", "verified", "VERIFIED;MANUAL_ENTRY", "AUTOMATIC"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn annotations_have_what_the_platform_reads() {
        let rules = Rules {
            search: "username,dateOfBirth".to_owned(),
            unset: "email".to_owned(),
            update: "email,embassy".to_owned(),
            no_match: NoMatchingVoterPolicy::PendingApproval,
        };
        let codes = [NewCredential::message_codes(5)];
        let annotations = rules.annotations("session", Some(IdentityMethod::ManualEntry), &codes).unwrap();
        let credential = json!({
            "type": "message-otp", "createdDate": 5, "secretData": "{\"nothing\":\"nothing\"}", "credentialData": "{\"isSetup\":true}",
        });
        assert_eq!(
            annotations,
            json!({
                "search-attributes": "username,dateOfBirth", "unset-attributes": "email",
                "update-attributes": "email,embassy", "sessionId": "session", "credentials": [credential],
                "identity-method": "MANUAL_ENTRY", "no-matching-voter-policy": "PENDING_APPROVAL",
            })
        );
        assert_eq!(rules.annotations("session", None, &[]).unwrap().get("identity-method"), None);
    }

    #[test]
    fn events_have_no_contacts() {
        let mut user = UserRow {
            username: "v-cruz".to_owned(),
            email: Some("maria.cruz@example.test".to_owned()),
            last_name: Some("Cruz".to_owned()),
            ..UserRow::default()
        };
        for (name, value) in [
            ("sequent.read-only.mobile-number", "+639171234567"),
            ("other.email", "maria.cruz@example.test"),
            ("remark", "maria.cruz@example.test"),
            ("number", "+639171234567"),
            ("embassy", "Synthetic Post"),
        ] {
            user.attributes.0.insert(name.to_owned(), vec![value.to_owned()]);
        }
        let all = r#"{"embassy":"Synthetic Post","lastName":"Cruz","username":"v-cruz"}"#;
        assert_eq!(attributes_for_events(&user), all);
        user.username = "maria.cruz@example.test".to_owned();
        assert!(!attributes_for_events(&user).contains("maria"));
    }

    #[test]
    fn settings_name_attributes_with_commas() {
        assert_eq!(names(None), Vec::<String>::new());
        assert_eq!(names(Some("")), Vec::<String>::new());
        assert_eq!(names(Some("email,embassy")), ["email", "embassy"]);
    }
}
