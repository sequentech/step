// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The contract with the receiver: which voter events become a notification,
//! what is sent and how the answer is read. Storing, signing keys, sending
//! and retrying are not the contract's; they are the same for any contract.

use crate::services::vote_notifications::settings::Settings;
use crate::services::vote_notifications::store::Record;
use crate::services::vote_notifications::webhook::Webhook;
use crate::services::voter_event_outbox::VoterEvent;
use anyhow::Result;
use async_trait::async_trait;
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

#[async_trait]
pub trait Contract: Send + Sync {
    /// Stored with each notification, and part of what makes it unique.
    fn name(&self) -> &str;

    /// The key of the notification `event` produces, if it produces one. An
    /// election event has at most one notification per key. An error refuses
    /// the event for good: no notification is stored for it.
    async fn notification_key(&self, event: &VoterEvent) -> Result<Option<String>>;

    /// The request of an attempt. Built, and signed, again for every attempt.
    async fn build_request(
        &self,
        notification_id: &Uuid,
        event: &VoterEvent,
        signer: &dyn Signer,
    ) -> Result<Request>;

    async fn classify_response(&self, response: &Response) -> Result<Outcome>;

    /// The document that lists the election event's notifications.
    async fn build_reconciliation(
        &self,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        records: &[Record],
        signer: &dyn Signer,
    ) -> Result<Vec<u8>>;
}

/// The contract of an election event with these settings. The only place
/// that knows which contracts exist.
pub fn contract_for(settings: &Settings) -> Arc<dyn Contract> {
    Arc::new(Webhook::new(settings.webhook.clone()))
}
