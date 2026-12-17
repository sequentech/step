// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use strum_macros::{Display, EnumString};

/// Whether the votes of a tenant are notified of, in its vote notification
/// settings. While it is disabled no election event of the tenant notifies.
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
pub enum TenantVoteNotificationPolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    Disabled,
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    Enabled,
}

/// What the votes of an election event are notified of, in its presentation,
/// when the tenant's policy is enabled too.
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
pub enum VoteNotificationPolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    Disabled,
    /// One notification per voter, when they have cast every ballot
    /// available to them in the election event.
    #[strum(serialize = "all-ballots-cast")]
    #[serde(rename = "all-ballots-cast")]
    AllBallotsCast,
    /// One notification per voter and election, when they cast a ballot in
    /// the election.
    #[strum(serialize = "each-election")]
    #[serde(rename = "each-election")]
    EachElection,
}

/// What the votes a voter casts after the one that was notified of give, in
/// the presentation of an election event.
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
pub enum VoteNotificationRevotePolicy {
    /// Nothing: a voter who votes again is not notified of again.
    #[default]
    #[strum(serialize = "first-vote")]
    #[serde(rename = "first-vote")]
    FirstVote,
    /// A notification of its own for each of them.
    #[strum(serialize = "every-vote")]
    #[serde(rename = "every-vote")]
    EveryVote,
}

fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// Reads an optional policy, taking a code this version does not know as no
/// policy, so that one unknown value cannot make a whole election event
/// presentation unreadable.
pub fn deserialize_lenient_vote_notification_policy<'de, D>(
    deserializer: D,
) -> Result<Option<VoteNotificationPolicy>, D::Error>
where
    D: Deserializer<'de>,
{
    lenient(deserializer)
}

/// As [`deserialize_lenient_vote_notification_policy`], for the revote
/// policy.
pub fn deserialize_lenient_vote_notification_revote_policy<'de, D>(
    deserializer: D,
) -> Result<Option<VoteNotificationRevotePolicy>, D::Error>
where
    D: Deserializer<'de>,
{
    lenient(deserializer)
}

/// The key of the policy in an election event's presentation.
pub const VOTE_NOTIFICATION_POLICY_KEY: &str = "vote_notification_policy";

/// The key of the revote policy in an election event's presentation.
pub const VOTE_NOTIFICATION_REVOTE_POLICY_KEY: &str =
    "vote_notification_revote_policy";

/// The policy under `key` of a stored JSON object. It reads only the policy,
/// so an object this version cannot read in full still gets an answer;
/// anything but a known code is the default.
pub fn stored_policy<T>(object: Option<&serde_json::Value>, key: &str) -> T
where
    T: DeserializeOwned + Default,
{
    object
        .and_then(|object| object.get(key))
        .and_then(|policy| serde_json::from_value(policy.clone()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::str::FromStr;

    #[test]
    fn every_policy_keeps_its_code() {
        for (policy, code) in [
            (TenantVoteNotificationPolicy::Disabled, "disabled"),
            (TenantVoteNotificationPolicy::Enabled, "enabled"),
        ] {
            assert_eq!(policy.to_string(), code);
            assert_eq!(
                TenantVoteNotificationPolicy::from_str(code),
                Ok(policy)
            );
            assert_eq!(serde_json::to_value(policy).unwrap(), json!(code));
        }
        for (policy, code) in [
            (VoteNotificationPolicy::Disabled, "disabled"),
            (VoteNotificationPolicy::AllBallotsCast, "all-ballots-cast"),
            (VoteNotificationPolicy::EachElection, "each-election"),
        ] {
            assert_eq!(policy.to_string(), code);
            assert_eq!(VoteNotificationPolicy::from_str(code), Ok(policy));
            assert_eq!(serde_json::to_value(policy).unwrap(), json!(code));
        }
        for (policy, code) in [
            (VoteNotificationRevotePolicy::FirstVote, "first-vote"),
            (VoteNotificationRevotePolicy::EveryVote, "every-vote"),
        ] {
            assert_eq!(policy.to_string(), code);
            assert_eq!(
                VoteNotificationRevotePolicy::from_str(code),
                Ok(policy)
            );
            assert_eq!(serde_json::to_value(policy).unwrap(), json!(code));
        }
    }

    #[test]
    fn votes_are_not_notified_of_unless_enabled_and_revotes_give_nothing() {
        assert_eq!(
            TenantVoteNotificationPolicy::default(),
            TenantVoteNotificationPolicy::Disabled
        );
        assert_eq!(
            VoteNotificationPolicy::default(),
            VoteNotificationPolicy::Disabled
        );
        assert_eq!(
            VoteNotificationRevotePolicy::default(),
            VoteNotificationRevotePolicy::FirstVote
        );
    }

    #[test]
    fn a_stored_policy_is_read_alone_and_defaults_when_unknown() {
        let key = VOTE_NOTIFICATION_POLICY_KEY;
        let read = |object: &serde_json::Value| {
            stored_policy::<VoteNotificationPolicy>(Some(object), key)
        };
        assert_eq!(
            read(&json!({
                "vote_notification_policy": "each-election",
                "a_newer_field": {"unknown": true},
            })),
            VoteNotificationPolicy::EachElection
        );
        assert_eq!(
            read(&json!({"vote_notification_policy": "all-ballots-cast"})),
            VoteNotificationPolicy::AllBallotsCast
        );
        for presentation in [
            json!({"vote_notification_policy": "disabled"}),
            json!({"vote_notification_policy": "a-newer-policy"}),
            json!({"vote_notification_policy": true}),
            json!({"vote_notification_policy": null}),
            json!({"logo_url": null}),
            json!(null),
            json!("each-election"),
        ] {
            assert_eq!(
                read(&presentation),
                VoteNotificationPolicy::Disabled,
                "enabled by {presentation}"
            );
        }
        assert_eq!(
            stored_policy::<VoteNotificationPolicy>(None, key),
            VoteNotificationPolicy::Disabled
        );
        assert_eq!(
            stored_policy::<VoteNotificationRevotePolicy>(
                Some(&json!({"vote_notification_revote_policy": "every-vote"})),
                VOTE_NOTIFICATION_REVOTE_POLICY_KEY
            ),
            VoteNotificationRevotePolicy::EveryVote
        );
        assert_eq!(
            stored_policy::<TenantVoteNotificationPolicy>(
                Some(&json!({"policy": "enabled"})),
                "policy"
            ),
            TenantVoteNotificationPolicy::Enabled
        );
    }
}
