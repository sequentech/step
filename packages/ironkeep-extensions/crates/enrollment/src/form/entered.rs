// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What somebody has typed into the form, kept until the account is made.
//!
//! Each field has a note of its own name, with its values between `;`, and [`FIELDS`] has the names of all of them. Other
//! steps read some of these notes, such as the number for a code. They have notes of their own too, which say what was
//! proven: so only names from a list become notes, or somebody could write a code or another voter into the form.

use ironkeep::{
    ik_core::{Realm, Result, profile::By},
    ik_crypto::Secret,
    ik_login::Turn,
    ik_web::Params,
};
use std::collections::{BTreeMap, BTreeSet};

/// The names of the fields, between `;`.
pub const FIELDS: &str = "keyUserdata";
/// The id of the voter in the census that the form is about, if there is exactly one.
pub const MATCHED: &str = "userId";

/// Between the values of a field that has several.
pub const BETWEEN: &str = ";";
const PASSWORD: &str = "password";
const PASSWORD_AGAIN: &str = "password-confirm";

/// The channel that somebody has chosen, with what belongs to it. They count only if the form asks for a channel.
pub const CHANNEL: &str = "sequent.otp-channel";
pub const WHATSAPP: &str = "sequent.whatsapp-number";
pub const VIBER: &str = "sequent.viber-number";
pub const CONSENT: &str = "sequent.message-consent";
pub const SECOND_FACTOR: &str = "sequent.second-factor";
const OF_CHANNELS: [&str; 5] = [CHANNEL, WHATSAPP, VIBER, CONSENT, SECOND_FACTOR];
/// The channels that the form has offered.
pub const OFFERED: &str = "sequent.offered-otp-channels";

/// Fields of the form that are no attributes.
const OTHERS: [&str; 2] = [PASSWORD, "termsAccepted"];
/// Attributes that the form has even if the profile does not.
const USUAL: [&str; 4] = ["username", "email", "firstName", "lastName"];

/// What only steps write. An attribute with such a name does not come out of the form.
const RESERVED: [&str; 32] = [
    FIELDS,
    MATCHED,
    OFFERED,
    // What was sent, and what came back.
    "code",
    "ttl",
    "code-attempts",
    "code-paced",
    "one-time-link.visited",
    "Email verified",
    "sequent.verified-channel",
    "sequent.verified-destination",
    "sequent.verified-messenger-id",
    "sequent.verified-messenger-page",
    "sequent.verified-consent",
    "sequent.otp-code-channel",
    "sequent.otp-code-destination",
    "sequent.otp-code-id",
    "sequent.otp-delivery-state",
    "sequent.messenger-reference",
    "sequent.messenger-link",
    "sequent.messenger-word",
    "sequent.messenger-state",
    "sequent.messenger-reconnect",
    "sequent.reset-channel",
    "sequent.contact-change-started",
    "sequent.reset-number-note",
    // What the census has said.
    "verificationCompleted",
    "verificationStatus",
    "verificationRejectionReason",
    "verificationMismatchedFields",
    "emailInUseRejection",
    "fields_match",
];
/// The same for how somebody was identified, and for an authenticator app.
const RESERVED_TOO: [&str; 3] = ["identity-method", APP_SECRET, APP_CONFIRMED];
const APP_SECRET: &str = "sequent.enrollment-totp-secret";
const APP_CONFIRMED: &str = "sequent.enrollment-totp-confirmed";

/// Notes with this beginning belong to the diagnosis of scans.
const DIAGNOSIS: &str = "scanovate-diagnostic-";
const OF_DIAGNOSIS: [&str; 8] = [
    "scanovate-diagnostic-entered",
    "scanovate-diagnostic-attempt",
    "scanovate-diagnostic-entered.entered_email_state",
    "scanovate-diagnostic-entered.entered_phone_state",
    "scanovate-diagnostic-entered.entered_document_number_state",
    "scanovate-diagnostic-entered.entered_document_type",
    "scanovate-diagnostic-entered.entered_embassy",
    "scanovate-diagnostic-entered.entered_country",
];

/// Attributes that say how to reach somebody. They are written only after a code has proven them, never from a form.
const CONTACTS: [&str; 8] = [
    "sequent.read-only.message-channel",
    "sequent.read-only.message-number",
    "sequent.read-only.whatsapp-number",
    "sequent.read-only.viber-number",
    "sequent.read-only.messenger-id",
    "sequent.read-only.messenger-page",
    "sequent.read-only.verified-channels",
    "sequent.read-only.message-consent",
];

/// What counts no more when somebody sends the form again, since the address may be another one: codes and what they have
/// proven, and how somebody was identified. How many codes were wrong and when the last one went out stays, or whoever
/// sends the form again could try as often as they like.
const OUTDATED: [&str; 18] = [
    SECOND_FACTOR,
    APP_SECRET,
    APP_CONFIRMED,
    "identity-method",
    "code",
    "one-time-link.visited",
    "Email verified",
    "sequent.otp-delivery-state",
    "sequent.otp-code-channel",
    "sequent.otp-code-destination",
    "sequent.verified-channel",
    "sequent.verified-destination",
    "sequent.verified-messenger-id",
    "sequent.verified-messenger-page",
    "sequent.messenger-reference",
    "sequent.messenger-link",
    "sequent.messenger-word",
    "sequent.messenger-state",
];

/// Whether a field of the form may become a note. Of the attributes these are the ones that the form shows: somebody can
/// send others too, such as those that only administrators may change.
fn is_kept(realm: &Realm, name: &str, asks_for_channel: bool) -> bool {
    let is_reserved = RESERVED.contains(&name)
        || RESERVED_TOO.contains(&name)
        || CONTACTS.contains(&name)
        || name == PASSWORD_AGAIN
        || name.starts_with(DIAGNOSIS)
        || name.contains(BETWEEN);
    if is_reserved {
        return false;
    }
    if OF_CHANNELS.contains(&name) {
        return asks_for_channel;
    }
    let may_edit = realm.profile.attribute(name).map(|one| one.may_edit(&realm.settings, By::User, true));
    OTHERS.contains(&name) || may_edit.unwrap_or_else(|| USUAL.contains(&name))
}

/// Keeps what somebody has typed, and forgets what was proven about something that they had typed before. `voter` is the
/// id of the one in the census whom the form is about.
pub fn keep(turn: &mut Turn, typed: &Params, voter: Option<&str>, asks_for_channel: bool, without: &[&str]) {
    let mut outdated: Vec<&str> = OUTDATED.iter().chain(&OF_DIAGNOSIS).copied().collect();
    outdated.push("sequent.messenger-reconnect");
    if !asks_for_channel {
        outdated.extend(OF_CHANNELS);
        outdated.push(OFFERED);
    }
    outdated.into_iter().for_each(|name| turn.remove_note(name));
    // What the form does not ask for this time is not from this form.
    for name in names(turn) {
        turn.remove_note(&name);
    }
    let sent: BTreeSet<&str> = typed.iter().map(|(name, _)| name).collect();
    let (kept, ignored): (Vec<_>, Vec<_>) =
        sent.into_iter().partition(|name| !without.contains(name) && is_kept(&turn.realm, name, asks_for_channel));
    let ignored = ignored.into_iter().filter(|name| *name != PASSWORD_AGAIN).count();
    if ignored > 0 {
        tracing::warn!(ignored, "the form has come with fields that it does not have");
    }
    for name in &kept {
        let values: Vec<_> = typed.all(name).collect();
        let values = values.join(BETWEEN);
        let note = if *name == PASSWORD { turn.web.vault.seal(&context(turn), values.as_bytes()) } else { values };
        turn.set_note(name, note);
    }
    turn.set_note(FIELDS, kept.join(BETWEEN));
    match voter {
        Some(voter) => turn.set_note(MATCHED, voter),
        None => turn.remove_note(MATCHED),
    }
}

/// The names of the fields that are kept.
fn names(turn: &Turn) -> Vec<String> {
    let names = turn.note::<String>(FIELDS).unwrap_or_default();
    names.split(BETWEEN).filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// What somebody has typed before, by the names of the fields, without the password. Nothing if there was no form.
pub fn fields(turn: &Turn) -> BTreeMap<String, String> {
    let names = names(turn).into_iter().filter(|name| name != PASSWORD);
    names.filter_map(|name| Some((turn.note(&name)?, name))).map(|(value, name)| (name, value)).collect()
}

/// The password that somebody has chosen. The realm was content with it. It is sealed until here: what a login remembers
/// is in the database.
pub fn password(turn: &Turn) -> Result<Option<Secret>> {
    if !names(turn).iter().any(|name| name == PASSWORD) {
        return Ok(None);
    }
    let Some(sealed) = turn.note::<String>(PASSWORD) else { return Ok(None) };
    let opened = turn.web.vault.open(&context(turn), &sealed);
    let opened = opened.map_err(|error| ironkeep::ik_core::Error::internal(error.to_string()))?;
    Ok(Some(opened).filter(|password| !password.is_empty()))
}

/// Sealed for one realm: nothing that was sealed elsewhere counts as a password here.
fn context(turn: &Turn) -> String {
    format!("enrollment password {}", turn.realm.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ik_testkit::TestApp;
    use serde_json::json;
    use std::sync::Arc;

    /// A realm in which people may edit the attributes with these names. The others are for administrators.
    async fn realm(app: &TestApp, own: &[&str], others: &[&str]) -> Arc<Realm> {
        let attribute = |name: &str, by: &[&str]| json!({"name": name, "permissions": {"view": by, "edit": by}});
        let own = own.iter().map(|name| attribute(name, &["admin", "user"]));
        let attributes: Vec<_> = own.chain(others.iter().map(|name| attribute(name, &["admin"]))).collect();
        let profile = json!({"attributes": attributes}).to_string();
        app.create(
            json!({"realm": "r", "enabled": true, "components": {"org.keycloak.userprofile.UserProfileProvider": [
                {"providerId": "declarative-user-profile", "config": {"kc.user.profile.config": [profile]}},
            ]}}),
        )
        .await;
        app.load("r").await
    }

    #[tokio::test]
    async fn keeps_what_steps_write_out_of_the_form() {
        let app = TestApp::new().await;
        let steps = RESERVED.iter().chain(&RESERVED_TOO).chain(&CONTACTS).chain(&OF_DIAGNOSIS).copied();
        let steps: Vec<_> = steps.chain(["scanovate-diagnostic-other", PASSWORD_AGAIN]).collect();
        // Such as `Email verified`, which no attribute can be called.
        let names = steps.iter().copied().filter(|name| !name.contains(' '));
        let own: Vec<_> = ["username", "email", "embassy"].into_iter().chain(names).collect();
        let realm = realm(&app, &own, &["lastName", "area-id"]).await;
        for name in steps.into_iter().chain(["lastName;code", "country"]) {
            assert!(!is_kept(&realm, name, true), "{name}");
        }
        for name in OTHERS.iter().chain(&["username", "email", "firstName", "embassy"]) {
            assert!(is_kept(&realm, name, false), "{name}");
        }
        for name in ["lastName", "area-id"] {
            assert!(!is_kept(&realm, name, true), "only administrators may change {name}");
        }
        for name in OF_CHANNELS {
            assert!(is_kept(&realm, name, true) && !is_kept(&realm, name, false), "{name}");
        }
    }

    #[test]
    fn forgets_only_what_steps_have_written() {
        let is_known = |name: &&str| RESERVED.contains(name) || RESERVED_TOO.contains(name) || **name == *SECOND_FACTOR;
        assert!(OUTDATED.iter().all(is_known));
        for name in ["ttl", "code-attempts", "code-paced"] {
            assert!(!OUTDATED.contains(&name), "{name} keeps people from trying again and again");
        }
    }
}
