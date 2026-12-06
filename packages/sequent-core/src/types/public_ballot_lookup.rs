// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use strum_macros::{Display, EnumString};

/// Whether anyone who holds a Ballot ID can check, without logging in, that
/// the ballot is recorded in the ballot box of an election of this event.
#[derive(
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    EnumString,
    Display,
)]
pub enum PublicBallotLookupPolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    Disabled,
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    Enabled,
}

/// Reads an optional policy, taking a code this version does not know as no
/// policy, so that one unknown value cannot make a whole election event
/// presentation unreadable.
pub fn deserialize_lenient_public_ballot_lookup_policy<'de, D>(
    deserializer: D,
) -> Result<Option<PublicBallotLookupPolicy>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// The key of the policy in an election event's presentation.
pub const PUBLIC_BALLOT_LOOKUP_POLICY_KEY: &str = "public_ballot_lookup_policy";

/// Whether a stored election event presentation enables the public lookup.
/// It reads only the policy, so a presentation this version cannot read in
/// full still gets an answer; anything but `enabled` is off.
pub fn is_public_ballot_lookup_enabled(
    presentation: Option<&serde_json::Value>,
) -> bool {
    presentation
        .and_then(|presentation| {
            presentation.get(PUBLIC_BALLOT_LOOKUP_POLICY_KEY)
        })
        .and_then(|policy| {
            serde_json::from_value::<PublicBallotLookupPolicy>(policy.clone())
                .ok()
        })
        == Some(PublicBallotLookupPolicy::Enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::str::FromStr;

    #[test]
    fn every_policy_keeps_its_code() {
        for (policy, code) in [
            (PublicBallotLookupPolicy::Disabled, "disabled"),
            (PublicBallotLookupPolicy::Enabled, "enabled"),
        ] {
            assert_eq!(policy.to_string(), code);
            assert_eq!(PublicBallotLookupPolicy::from_str(code), Ok(policy));
            assert_eq!(serde_json::to_value(policy).unwrap(), json!(code));
        }
    }

    #[test]
    fn the_public_lookup_is_off_unless_enabled() {
        assert_eq!(
            PublicBallotLookupPolicy::default(),
            PublicBallotLookupPolicy::Disabled
        );
    }

    #[test]
    fn only_an_enabled_policy_turns_the_lookup_on() {
        assert!(is_public_ballot_lookup_enabled(Some(&json!({
            "public_ballot_lookup_policy": "enabled",
            "a_newer_field": {"unknown": true},
        }))));
        for presentation in [
            json!({"public_ballot_lookup_policy": "disabled"}),
            json!({"public_ballot_lookup_policy": "a-newer-policy"}),
            json!({"public_ballot_lookup_policy": true}),
            json!({"public_ballot_lookup_policy": null}),
            json!({"logo_url": null}),
            json!(null),
            json!("enabled"),
        ] {
            assert!(
                !is_public_ballot_lookup_enabled(Some(&presentation)),
                "enabled by {presentation}"
            );
        }
        assert!(!is_public_ballot_lookup_enabled(None));
    }
}
