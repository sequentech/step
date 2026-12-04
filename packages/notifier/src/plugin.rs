// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a notifier plugin does, whether it is a WASM component or, in tests,
//! native code.

use anyhow::Result;
use std::fmt;
use std::sync::Arc;

/// The error of a plugin that answered and refused its input. Asking again
/// gives the same answer. Any other error of a plugin call (it was
/// interrupted, or it stopped unexpectedly) says nothing about the input.
#[derive(Debug)]
pub struct Refused {
    pub plugin: String,
    pub reason: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Plugin {}: {}", self.plugin, self.reason)
    }
}

impl std::error::Error for Refused {}

/// Signs for a plugin with the key the notifier holds for it.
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
    pub timeout_ms: u32,
}

/// The endpoint's answer to an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// How a plugin reads a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered(Option<String>),
    /// Retry after this many seconds, or after the notifier's backoff.
    Retry(Option<u32>),
    Failed(Option<String>),
}

pub trait NotifierPlugin: Send + Sync {
    fn name(&self) -> &str;

    /// The key of the notification `event` produces, if it produces one.
    fn notification_key(&self, event: &str, config: &str) -> Result<Option<String>>;

    fn build_request(
        &self,
        notification_id: &str,
        event: &str,
        config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Request>;

    fn classify_response(&self, response: Response) -> Result<Outcome>;

    fn build_reconciliation(
        &self,
        notifications: &str,
        config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Vec<u8>>;
}
