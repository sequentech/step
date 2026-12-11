// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The contract as a plugin of the plugins manager. The election event's
//! settings name the plugin, and each part of the contract is one of its
//! hooks. A hook takes a JSON object in a string and answers with JSON in a
//! string, as the manager's other hooks do; an error it answers with is the
//! plugin's own refusal. A plugin signs through the host's `jws.sign`, which
//! is answered with the election event's keys.

use crate::services::plugins_manager::plugin::{HookValue, Plugin};
use crate::services::plugins_manager::plugin_manager::{
    get_plugin_manager, loaded_plugin_manager, PluginManager,
};
use crate::services::vote_notifications::contract::{
    Contract, Outcome, Refused, Request, Response, Signer,
};
use crate::services::vote_notifications::store::Record;
use crate::services::voter_event_outbox::VoterEvent;
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// `{event, config}` to `{"key": …}`: the key of the notification the voter
/// event produces, or null when it produces none.
pub const KEY_HOOK: &str = "vote-notification-key";
/// `{notification_id, event, config}` to the request of an attempt:
/// `{method, url, headers: [[name, value]], body, timeout_ms}`.
pub const REQUEST_HOOK: &str = "vote-notification-request";
/// `{status, headers: [[name, value]], body, config}` to
/// `{"outcome": "delivered" | "retry" | "failed"}`, with an optional `code`
/// for the first and the last and an optional `retry_after_secs` for a retry.
pub const RESPONSE_HOOK: &str = "vote-notification-response";
/// `{tenant_id, election_event_id, notifications, config}` to the document
/// that lists the election event's notifications.
pub const RECONCILIATION_HOOK: &str = "vote-notification-reconciliation";
pub const HOOKS: [&str; 4] = [KEY_HOOK, REQUEST_HOOK, RESPONSE_HOOK, RECONCILIATION_HOOK];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyAnswer {
    key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestAnswer {
    method: String,
    url: String,
    #[serde(default)]
    headers: Vec<(String, String)>,
    body: String,
    timeout_ms: u64,
}

#[derive(Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case", deny_unknown_fields)]
enum OutcomeAnswer {
    Delivered {
        #[serde(default)]
        code: Option<String>,
    },
    Retry {
        #[serde(default)]
        retry_after_secs: Option<u64>,
    },
    Failed {
        #[serde(default)]
        code: Option<String>,
    },
}

pub struct PluginContract {
    plugin: Arc<Plugin>,
    /// The plugin's own settings, passed to every hook as they are.
    config: Value,
}

impl PluginContract {
    /// The contract of the loaded plugin called `name`. Plugins are loaded
    /// when the process starts.
    pub async fn load(name: &str, config: Value) -> Result<Self> {
        Self::of(get_plugin_manager().await?, name, config)
    }

    /// The same, without loading plugins: fails when they are not loaded.
    pub fn loaded(name: &str, config: Value) -> Result<Self> {
        let manager =
            loaded_plugin_manager().ok_or_else(|| anyhow!("The plugins are not loaded"))?;
        Self::of(manager, name, config)
    }

    fn of(manager: &PluginManager, name: &str, config: Value) -> Result<Self> {
        let plugin = manager
            .plugin(name)
            .ok_or_else(|| anyhow!("The plugin {name} is not loaded"))?;
        for hook in HOOKS {
            if !plugin
                .manifest
                .hooks
                .iter()
                .any(|declared| declared == hook)
            {
                bail!("The plugin {name} does not declare the hook {hook}");
            }
        }
        Ok(Self { plugin, config })
    }

    /// Calls a hook of this plugin only. An error the plugin answers with is
    /// a [`Refused`]; any other error is the host's.
    async fn call<T: DeserializeOwned>(
        &self,
        hook: &str,
        input: Value,
        signer: Option<Arc<dyn Signer>>,
    ) -> Result<T> {
        let answer = self.call_text(hook, input, signer).await?;
        serde_json::from_str(&answer)
            .with_context(|| format!("Error reading the answer of the hook {hook}"))
    }

    async fn call_text(
        &self,
        hook: &str,
        input: Value,
        signer: Option<Arc<dyn Signer>>,
    ) -> Result<String> {
        let results = self
            .plugin
            .call_hook_signing(
                hook,
                vec![HookValue::String(input.to_string())],
                vec![HookValue::Result(Ok(None))],
                signer,
            )
            .await?;
        match results.into_iter().next() {
            Some(HookValue::Result(Ok(Some(answer)))) => match *answer {
                HookValue::String(answer) => Ok(answer),
                _ => bail!("The hook {hook} did not answer with a string"),
            },
            Some(HookValue::Result(Err(Some(reason)))) => match *reason {
                HookValue::String(reason) => Err(Refused(reason).into()),
                _ => bail!("The hook {hook} did not refuse with a string"),
            },
            _ => bail!("The hook {hook} did not answer"),
        }
    }
}

#[async_trait]
impl Contract for PluginContract {
    fn name(&self) -> &str {
        &self.plugin.name
    }

    async fn notification_key(&self, event: &VoterEvent) -> Result<Option<String>> {
        let answer: KeyAnswer = self
            .call(
                KEY_HOOK,
                json!({"event": event, "config": self.config}),
                None,
            )
            .await?;
        Ok(answer.key)
    }

    async fn build_request(
        &self,
        notification_id: &Uuid,
        event: &VoterEvent,
        signer: &Arc<dyn Signer>,
    ) -> Result<Request> {
        let answer: RequestAnswer = self
            .call(
                REQUEST_HOOK,
                json!({
                    "notification_id": notification_id,
                    "event": event,
                    "config": self.config,
                }),
                Some(signer.clone()),
            )
            .await?;
        Ok(Request {
            method: answer.method,
            url: answer.url,
            headers: answer.headers,
            body: answer.body.into_bytes(),
            timeout: Duration::from_millis(answer.timeout_ms),
        })
    }

    async fn classify_response(&self, response: &Response) -> Result<Outcome> {
        let answer: OutcomeAnswer = self
            .call(
                RESPONSE_HOOK,
                json!({
                    "status": response.status,
                    "headers": response.headers,
                    "body": String::from_utf8_lossy(&response.body),
                    "config": self.config,
                }),
                None,
            )
            .await?;
        Ok(match answer {
            OutcomeAnswer::Delivered { code } => Outcome::Delivered(code),
            OutcomeAnswer::Retry { retry_after_secs } => {
                Outcome::Retry(retry_after_secs.map(Duration::from_secs))
            }
            OutcomeAnswer::Failed { code } => Outcome::Failed(code),
        })
    }

    async fn build_reconciliation(
        &self,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        records: &[Record],
        signer: &Arc<dyn Signer>,
    ) -> Result<Vec<u8>> {
        let document = self
            .call_text(
                RECONCILIATION_HOOK,
                json!({
                    "tenant_id": tenant_id,
                    "election_event_id": election_event_id,
                    "notifications": records,
                    "config": self.config,
                }),
                Some(signer.clone()),
            )
            .await?;
        Ok(document.into_bytes())
    }
}
