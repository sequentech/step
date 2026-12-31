// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The match with the census: what somebody has typed becomes an application, the platform decides about it, and the
//! voter of the census gets what the application says.

mod app;
mod application;
mod notice;
mod platform;
mod reference;
mod result;
mod step;
mod voter;

use ik_login::Turn;
use ironkeep::ik_login;
use serde_json::Value;

pub(crate) use application::attributes_for_events;
pub use application::{IdentityMethod, NoMatchingVoterPolicy, SecondFactor};
pub use platform::install_platform;
pub use reference::support_reference;
pub use step::Lookup;
pub(crate) use step::session;

/// What steps of an enrollment remember. The names are those that realms know from their flows.
pub mod note {
    /// How the voter has proven who they are: see [`super::IdentityMethod`].
    pub const IDENTITY_METHOD: &str = "identity-method";
    pub const TERMS_ACCEPTED: &str = "termsAccepted";
    pub const USER_ID: &str = "userId";
    /// The number of hours in which the voter gets an answer became a moment when the application was sent.
    pub const REPLY_BY: &str = "enrollmentReplyBy";
    pub const SUPPORT_REFERENCE: &str = "sequent.support-reference";
    /// The type of the document that the voter has shown.
    pub const DOCUMENT_TYPE: &str = "sequent.read-only.id-card-type";
    /// Which second factor the voter wants: see [`super::SecondFactor`].
    pub const SECOND_FACTOR: &str = "sequent.second-factor";
    pub const APP_SECRET: &str = "sequent.enrollment-totp-secret";
    pub const APP_CONFIRMED: &str = "sequent.enrollment-totp-confirmed";

    pub(super) const COMPLETED: &str = "verificationCompleted";
    pub(super) const STATUS: &str = "verificationStatus";
    pub(super) const REASON: &str = "verificationRejectionReason";
    pub(super) const MISMATCHES: &str = "verificationMismatchedFields";
    pub(super) const FIELDS_MATCH: &str = "fields_match";
    pub(super) const LATE_REJECTION: &str = "emailInUseRejection";
}

/// Separates the values of one attribute in a note.
const SEPARATOR: char = ';';

/// What somebody has typed for an attribute, as one text. Several values are separated with [`SEPARATOR`].
pub fn typed(turn: &Turn, name: &str) -> Option<String> {
    match turn.note::<Value>(name)? {
        Value::String(text) => Some(text),
        Value::Array(values) => {
            let values: Vec<_> = values.iter().filter_map(Value::as_str).collect();
            Some(values.join(&SEPARATOR.to_string()))
        }
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
    .filter(|text| !text.trim().is_empty())
}

/// The values of an attribute that somebody has typed, if the first one is more than space.
fn typed_values(turn: &Turn, name: &str) -> Option<Vec<String>> {
    let text = typed(turn, name)?;
    let values: Vec<_> = text.split(SEPARATOR).map(str::to_owned).collect();
    values.first().is_some_and(|first| !first.trim().is_empty()).then_some(values)
}
