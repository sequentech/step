// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The contract with the receiver: which voter events become a notification,
//! what is sent and how the answer is read. Storing, signing keys, sending
//! and retrying are not the contract's; they are the same for any contract.

use crate::services::vote_notifications::event::VoterEvent;
use crate::services::vote_notifications::marker::Status;
use crate::services::vote_notifications::plugin::PluginContract;
use crate::services::vote_notifications::settings::Settings;
use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Signs with the election event's active key.
pub trait Signer: Send + Sync {
    /// A compact JWS of `payload`, a JSON object.
    fn jws_sign(&self, payload: &str, typ: Option<&str>) -> Result<String>;
}

/// The request of one delivery attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout: Duration,
}

/// The endpoint's answer to an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// How a contract reads a response. A code is what the endpoint called its
/// answer, kept with the notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered(Option<String>),
    /// Send again after this long, or after the backoff.
    Retry(Option<Duration>),
    Failed(Option<String>),
}

/// A notification as a reconciliation lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub notification_id: Uuid,
    pub key: String,
    pub event: VoterEvent,
    /// How the notification went, by the marker of its vote. A vote cast
    /// before the election event had vote notifications has none.
    pub status: Option<Status>,
    pub delivered_at: Option<DateTime<Utc>>,
}

/// A contract's own refusal, as opposed to a failure to reach the contract.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

#[async_trait]
pub trait Contract: Send + Sync {
    /// Part of what a notification's ID is made of.
    fn name(&self) -> &str;

    /// The key of the notification `event` produces, if it produces one. A
    /// key names one notification of the election event: its ID is made of
    /// the key, and a vote that changes nothing about the key sends nothing.
    /// A [`Refused`] refuses the event for good. Any other error means the
    /// contract could not be asked, and the event is offered again.
    async fn notification_key(&self, event: &VoterEvent) -> Result<Option<String>>;

    /// The request of an attempt. Built, and signed, again for every attempt.
    async fn build_request(
        &self,
        notification_id: &Uuid,
        event: &VoterEvent,
        signer: &Arc<dyn Signer>,
    ) -> Result<Request>;

    async fn classify_response(&self, response: &Response) -> Result<Outcome>;

    /// The document that lists the election event's notifications, as the
    /// votes on record give them.
    async fn build_reconciliation(
        &self,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        records: &[Record],
        signer: &Arc<dyn Signer>,
    ) -> Result<Vec<u8>>;
}

/// The contract of an election event with these settings: the plugin they
/// name. The only place that knows where contracts come from. Fails when the
/// plugin is not loaded.
pub async fn contract_for(settings: &Settings) -> Result<Arc<dyn Contract>> {
    Ok(Arc::new(
        PluginContract::load(&settings.plugin, settings.config.clone()).await?,
    ))
}
