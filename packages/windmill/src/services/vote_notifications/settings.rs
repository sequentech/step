// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The vote notification settings of a tenant: the JSON in its
//! `vote_notification_settings`. They apply to every election event of the
//! tenant. No role reads or writes that column through GraphQL, only
//! [`admin`](super::admin) does. The annotations of an election event are not
//! used because they are copied into the ballot styles it publishes.
//!
//! Votes are notified of only when the tenant's policy, in these settings,
//! is enabled and the election event's own, in its presentation, says what
//! its votes are notified of.

use crate::postgres::election_event::get_election_event_presentation_values;
use crate::postgres::tenant::get_vote_notification_settings;
use crate::services::vote_notifications::keys::KeyConfig;
use crate::services::vote_notifications::receivers::Receivers;
use crate::services::vote_notifications::webhook::WebhookConfig;
use anyhow::{bail, Context, Error, Result};
use deadpool_postgres::Transaction;
use sequent_core::types::vote_notification::{
    stored_policy, TenantVoteNotificationPolicy, VoteNotificationPolicy,
    VoteNotificationRevotePolicy, VOTE_NOTIFICATION_POLICY_KEY,
    VOTE_NOTIFICATION_REVOTE_POLICY_KEY,
};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use tracing::instrument;
use uuid::Uuid;

/// The key of the settings that holds the tenant's policy.
pub const POLICY_KEY: &str = "policy";

/// Retry window of settings that set none.
pub(super) const DEFAULT_RETRY_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Longest retry window the settings can ask for: one that can still be
/// added to a vote's time.
const MAX_RETRY_WINDOW_SECS: u64 = 10 * 365 * 24 * 60 * 60;

/// Shortest retry window that settings can turn notifications on with. The
/// review sends the notifications whose task was lost, and the ones sent
/// again, a minute or two after they are due: a shorter window could end
/// before their first attempt.
pub(super) const MIN_RETRY_WINDOW_SECS: u64 = 5 * 60;

fn default_retry_window_secs() -> u64 {
    DEFAULT_RETRY_WINDOW_SECS
}

/// What an error in the settings starts with: where they are wrong.
fn wrong_at(path: &str) -> String {
    format!("Error reading the tenant's vote notification settings at {path}")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Whether the tenant's votes are notified of. While it is disabled no
    /// election event of the tenant notifies, and the rest of the settings
    /// are kept.
    #[serde(default)]
    pub policy: TenantVoteNotificationPolicy,
    /// How long a notification is retried, counted from its vote, or from the
    /// later one that carries it.
    #[serde(default = "default_retry_window_secs")]
    pub retry_window_secs: u64,
    /// The signing keys. Their private keys are in the platform's secrets.
    #[serde(default)]
    pub keys: Vec<KeyConfig>,
    /// The settings of the webhook, the contract with the receiver.
    pub webhook: WebhookConfig,
}

impl Settings {
    /// Reads the settings from their value: the object itself or JSON in a
    /// string. The error says where they are wrong, and only its causes can
    /// quote them.
    pub fn parse(value: &Value) -> Result<Self> {
        let value: Value = match value {
            Value::String(text) => serde_json::from_str(text).with_context(|| wrong_at("."))?,
            other => other.clone(),
        };
        let settings: Self = serde_path_to_error::deserialize(value).map_err(|err| {
            let context = wrong_at(&err.path().to_string());
            Error::new(err.into_inner()).context(context)
        })?;
        settings
            .webhook
            .trusted_certificates()
            .with_context(|| wrong_at("webhook.trusted_certificates"))?;
        if settings.retry_window_secs > MAX_RETRY_WINDOW_SECS {
            bail!(
                "retry_window_secs is {}, more than the {MAX_RETRY_WINDOW_SECS} allowed",
                settings.retry_window_secs
            );
        }
        Ok(settings)
    }

    /// Refuses an endpoint that the deployment does not allow. It is not part
    /// of reading the settings, because only the requests need one that is
    /// allowed.
    pub(super) fn check_endpoint(&self) -> Result<()> {
        Receivers::allowed()
            .check(&self.webhook.endpoint)
            .with_context(|| wrong_at("webhook.endpoint"))
    }

    /// Refuses settings that turn notifications on and that these could not
    /// be sent with. The ones that turn them off are never refused for it.
    pub(super) fn check_enabled(&self) -> Result<()> {
        if !self.is_enabled() {
            return Ok(());
        }
        self.check_endpoint()?;
        if self.retry_window_secs < MIN_RETRY_WINDOW_SECS {
            bail!(
                "retry_window_secs is {}, less than the {MIN_RETRY_WINDOW_SECS} needed",
                self.retry_window_secs
            );
        }
        Ok(())
    }

    pub fn retry_window(&self) -> Duration {
        Duration::from_secs(self.retry_window_secs)
    }

    pub fn is_enabled(&self) -> bool {
        self.policy == TenantVoteNotificationPolicy::Enabled
    }
}

/// Whether stored settings enable the tenant's vote notifications. It reads
/// only the policy: the votes cast while the other settings are being
/// corrected are still to be notified of.
fn tenant_enables(value: &Value) -> bool {
    let policy: TenantVoteNotificationPolicy = match value {
        Value::String(text) => stored_policy(serde_json::from_str(text).ok().as_ref(), POLICY_KEY),
        other => stored_policy(Some(other), POLICY_KEY),
    };
    policy == TenantVoteNotificationPolicy::Enabled
}

/// The keys that stored settings name. It reads only the keys, so that
/// settings that cannot be read in full can still be corrected.
pub(super) fn stored_keys(value: &Value) -> Vec<KeyConfig> {
    #[derive(Deserialize)]
    struct Keys {
        keys: Vec<KeyConfig>,
    }
    let read: Result<Keys, _> = match value {
        Value::String(text) => serde_json::from_str(text),
        other => serde_json::from_value(other.clone()),
    };
    read.map(|read| read.keys).unwrap_or_default()
}

/// The vote notification policies of an election event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EventPolicies {
    /// What the votes of the election event are notified of.
    pub notify: VoteNotificationPolicy,
    /// What a voter's later votes give.
    pub revote: VoteNotificationRevotePolicy,
}

impl EventPolicies {
    /// The policies in the presentation of an election event. A policy it
    /// does not have, or this version does not know, is the default.
    pub fn of(presentation: Option<&Value>) -> Self {
        Self {
            notify: stored_policy(presentation, VOTE_NOTIFICATION_POLICY_KEY),
            revote: stored_policy(presentation, VOTE_NOTIFICATION_REVOTE_POLICY_KEY),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.notify != VoteNotificationPolicy::Disabled
    }
}

/// Whether the tenant enables vote notifications: the votes of its election
/// events that enable them too send the notification task.
#[instrument(skip(hasura_transaction), err)]
pub async fn tenant_is_enabled(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
) -> Result<bool> {
    Ok(
        get_vote_notification_settings(hasura_transaction, tenant_id)
            .await?
            .as_ref()
            .is_some_and(tenant_enables),
    )
}

/// The vote notification policies of an election event, read from its
/// stored presentation. An election event that does not exist has the
/// default ones.
#[instrument(skip(hasura_transaction), err)]
pub async fn event_policies(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<EventPolicies> {
    let policies = get_election_event_presentation_values(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &[
            VOTE_NOTIFICATION_POLICY_KEY,
            VOTE_NOTIFICATION_REVOTE_POLICY_KEY,
        ],
    )
    .await?;
    Ok(EventPolicies::of(policies.as_ref()))
}

/// The settings of a tenant, or nothing when it has none or does not exist.
/// Settings that cannot be read are an error.
// No `err`: the error of settings that cannot be read can quote them.
#[instrument(skip(hasura_transaction))]
pub async fn load(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
) -> Result<Option<Settings>> {
    get_vote_notification_settings(hasura_transaction, tenant_id)
        .await?
        .as_ref()
        .map(Settings::parse)
        .transpose()
}

/// The settings that the notifications of a tenant are sent with, or nothing
/// when the tenant does not notify of its votes. Settings that cannot be
/// read, and an endpoint that is not allowed, are an error.
// No `err`: see `load`.
#[instrument(skip(hasura_transaction))]
pub(super) async fn load_enabled(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
) -> Result<Option<Settings>> {
    let settings = load(hasura_transaction, tenant_id)
        .await?
        .filter(Settings::is_enabled);
    if let Some(settings) = &settings {
        settings.check_endpoint()?;
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WEBHOOK: &str =
        r#""webhook": {"endpoint": "https://receiver.invalid/v1", "issuer": "i", "audience": "a"}"#;

    #[test]
    fn settings_are_read_from_a_string_or_an_object_with_a_default_window() {
        let text = format!(
            r#"{{{WEBHOOK}, "keys": [{{"kid": "k", "alg": "RS256", "active_from": "2026-01-01T00:00:00Z"}}]}}"#
        );
        let from_string = Settings::parse(&json!(text)).unwrap();
        assert_eq!(from_string.retry_window_secs, DEFAULT_RETRY_WINDOW_SECS);
        assert_eq!(from_string.keys[0].kid, "k");
        assert!(!from_string.is_enabled());
        let object: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(Settings::parse(&object).unwrap().webhook.issuer, "i");
    }

    #[test]
    fn refuses_unknown_fields_and_a_window_the_store_could_not_keep() {
        let window = |secs: u64| json!(format!(r#"{{{WEBHOOK}, "retry_window_secs": {secs}}}"#));
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS)).is_ok());
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS + 1)).is_err());
        assert!(Settings::parse(&json!(format!(r#"{{{WEBHOOK}, "extra": 1}}"#))).is_err());
        assert!(Settings::parse(&json!("{}")).is_err());
    }

    #[test]
    fn settings_that_turn_notifications_on_need_an_endpoint_and_a_window_to_send_them() {
        let check = |policy: &str, endpoint: &str, secs: u64| {
            let settings = json!({
                "policy": policy,
                "retry_window_secs": secs,
                "webhook": {"endpoint": endpoint, "issuer": "i", "audience": "a"},
            });
            Settings::parse(&settings).unwrap().check_enabled()
        };
        let allowed = "https://receiver.invalid/v1";
        assert!(check("enabled", allowed, MIN_RETRY_WINDOW_SECS).is_ok());
        for (endpoint, secs) in [
            ("ftp://receiver.invalid/", MIN_RETRY_WINDOW_SECS),
            (allowed, MIN_RETRY_WINDOW_SECS - 1),
            (allowed, 0),
        ] {
            assert!(
                check("enabled", endpoint, secs).is_err(),
                "{endpoint} {secs}"
            );
            assert!(
                check("disabled", endpoint, secs).is_ok(),
                "{endpoint} {secs}"
            );
        }
    }

    /// The error is logged without its causes.
    #[test]
    fn an_error_says_where_the_settings_are_wrong_without_quoting_them() {
        let wrong_key = r#"{"kid": "k", "alg": "quoted", "active_from": "2026-01-01T00:00:00Z"}"#;
        let text = format!(r#"{{{WEBHOOK}, "keys": [{wrong_key}]}}"#);
        let object: Value = serde_json::from_str(&text).unwrap();
        for settings in [json!(text), object] {
            let err = Settings::parse(&settings).unwrap_err();
            assert_eq!(
                err.to_string(),
                "Error reading the tenant's vote notification settings at keys[0].alg"
            );
            assert!(format!("{err:#}").contains("quoted"));
        }
    }

    /// Whoever could write it would leave out what a save checks.
    #[test]
    fn no_role_has_the_settings_through_graphql() {
        let permissions = include_str!("../../../../../hasura/metadata/databases/backend-db/tables/sequent_backend_tenant.yaml");
        assert!(permissions.contains("- settings\n"));
        assert!(!permissions.contains("vote_notification_settings"));
        assert!(!permissions.contains('*'));
    }

    #[test]
    fn the_stored_keys_are_read_also_when_the_rest_cannot_be() {
        let key = r#"{"kid": "k", "alg": "RS256", "active_from": "2026-01-01T00:00:00Z"}"#;
        let text = format!(r#"{{"keys": [{key}], "extra": 1}}"#);
        let object: Value = serde_json::from_str(&text).unwrap();
        for settings in [json!(text), object] {
            assert!(Settings::parse(&settings).is_err());
            assert_eq!(stored_keys(&settings)[0].kid, "k");
        }
        for settings in [json!({}), json!({"keys": 1}), json!("not json")] {
            assert!(stored_keys(&settings).is_empty(), "{settings}");
        }
    }

    #[test]
    fn only_an_enabled_policy_enables_the_tenant() {
        let with_policy = |policy: &str| format!(r#"{{{WEBHOOK}, "policy": "{policy}"}}"#);
        let enabled = with_policy("enabled");
        assert!(Settings::parse(&json!(enabled)).unwrap().is_enabled());
        assert!(tenant_enables(&json!(enabled)));
        assert!(tenant_enables(&serde_json::from_str(&enabled).unwrap()));
        // Settings that cannot be read in full.
        assert!(tenant_enables(&json!({"policy": "enabled", "extra": 1})));
        let disabled = with_policy("disabled");
        assert!(!Settings::parse(&json!(disabled)).unwrap().is_enabled());
        for settings in [
            json!(disabled),
            json!(format!("{{{WEBHOOK}}}")),
            json!({"policy": "a-newer-policy"}),
            json!("not json"),
            json!(null),
        ] {
            assert!(!tenant_enables(&settings), "enabled by {settings}");
        }
    }

    #[test]
    fn the_policies_of_an_event_are_read_from_its_presentation() {
        let of = |presentation: Value| EventPolicies::of(Some(&presentation));
        let each = of(json!({
            "vote_notification_policy": "each-election",
            "vote_notification_revote_policy": "every-vote",
        }));
        assert_eq!(each.notify, VoteNotificationPolicy::EachElection);
        assert_eq!(each.revote, VoteNotificationRevotePolicy::EveryVote);
        assert!(each.is_enabled());
        let all = of(json!({"vote_notification_policy": "all-ballots-cast"}));
        assert_eq!(all.notify, VoteNotificationPolicy::AllBallotsCast);
        assert_eq!(all.revote, VoteNotificationRevotePolicy::FirstVote);
        assert!(all.is_enabled());
        for presentation in [
            json!({"vote_notification_policy": "disabled"}),
            json!({"vote_notification_policy": null, "vote_notification_revote_policy": null}),
            json!({}),
        ] {
            assert!(!of(presentation).is_enabled());
        }
        assert_eq!(EventPolicies::of(None), EventPolicies::default());
    }
}
