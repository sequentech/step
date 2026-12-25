// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The interface of harvest, the part of the platform that keeps the channels of messaging apps.

use crate::{
    channel::{Channel, State},
    sender::{Link, LinkRef, LinkStatus, LinkWish, Message, NoLink, Receipt},
};
use ironkeep::ik_core::App;
use sequent_common::{
    remote::{Answer, Failure, exchange},
    service::ServiceTokens,
};
use serde::{Serialize, de::DeserializeOwned};
use std::time::Duration;

/// Bytes of an answer.
const LARGEST: usize = 256 << 10;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const LONGEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct Harvest {
    base: String,
    channels: Vec<Channel>,
    tokens: ServiceTokens,
    timeout: Duration,
}

/// Why a request had no good answer.
enum Failed {
    NoToken,
    NoAnswer(Failure),
}

impl Harvest {
    pub fn new(base: &str, channels: Vec<Channel>, tokens: ServiceTokens, timeout: Option<Duration>) -> Option<Self> {
        let timeout = timeout.unwrap_or(DEFAULT_TIMEOUT).clamp(Duration::from_secs(1), LONGEST_TIMEOUT);
        Some(Self { base: base_url(base)?, channels, tokens, timeout })
    }

    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    pub(crate) async fn send(&self, app: &App, message: &Message<'_>) -> Receipt {
        let receipt = self.dispatch(app, message).await;
        let (channel, purpose) = (message.channel, message.purpose);
        let (state, reason) = (receipt.state, receipt.reason.as_deref());
        match reason {
            Some(reason) if state != State::Accepted => {
                tracing::warn!(?channel, ?purpose, ?state, reason, "The sender did not accept a message");
            }
            _ => tracing::info!(?channel, ?purpose, ?state, "The sender has a message"),
        }
        receipt
    }

    async fn dispatch(&self, app: &App, message: &Message<'_>) -> Receipt {
        match self.post(app, "/messages/send", message.tenant_id, message).await {
            Ok(answer) => read_receipt(&answer),
            Err(Failed::NoToken) => Receipt::failed("service-account-token"),
            Err(Failed::NoAnswer(Failure::Unreachable)) => Receipt::failed("unreachable"),
            // The message may be on its way.
            Err(Failed::NoAnswer(Failure::TimedOut)) => Receipt::new(State::Unknown, "timeout"),
            Err(Failed::NoAnswer(Failure::Broken)) => Receipt::new(State::Unknown, "transport"),
            Err(Failed::NoAnswer(Failure::TooLong)) => Receipt::new(State::Unknown, "unreadable-response"),
        }
    }

    pub(crate) async fn create_link(&self, app: &App, wish: &LinkWish<'_>) -> Result<Link, NoLink> {
        self.call(app, "/messages/link", wish.tenant_id, wish).await
    }

    pub(crate) async fn link_status(&self, app: &App, link: &LinkRef<'_>) -> Result<LinkStatus, NoLink> {
        self.call(app, "/messages/link/status", link.tenant_id, link).await
    }

    pub(crate) async fn confirm_link(&self, app: &App, link: &LinkRef<'_>) -> Result<LinkStatus, NoLink> {
        self.call(app, "/messages/link/confirm", link.tenant_id, link).await
    }

    async fn call<T: DeserializeOwned>(
        &self,
        app: &App,
        path: &str,
        tenant: Option<&str>,
        body: &impl Serialize,
    ) -> Result<T, NoLink> {
        let answer = self.post(app, path, tenant, body).await.map_err(|_| NoLink::NoAnswer)?;
        if !answer.is_good() {
            tracing::warn!(path, status = answer.status, "The sender refuses a request for a link");
            return Err(NoLink::Refused(answer.status));
        }
        answer.json().ok_or(NoLink::Unreadable)
    }

    async fn post(&self, app: &App, path: &str, tenant: Option<&str>, body: &impl Serialize) -> Result<Answer, Failed> {
        let realm = tenant.map(|tenant| format!("tenant-{tenant}")).ok_or(Failed::NoToken)?;
        let token = self.tokens.token(app, &realm).await.map_err(|error| {
            tracing::warn!(%error, "There is no token for the sender of messages");
            Failed::NoToken
        })?;
        let request = app.http.post(format!("{}{path}", self.base)).timeout(self.timeout);
        let request = request.bearer_auth(token.expose()).json(body);
        exchange(request, LARGEST).await.map_err(Failed::NoAnswer)
    }
}

fn read_receipt(answer: &Answer) -> Receipt {
    match answer.status {
        200..300 => answer.json().unwrap_or_else(|| Receipt::new(State::Unknown, "unreadable-response")),
        status @ 400..500 => Receipt::failed(format!("rejected-{status}")),
        status => Receipt::new(State::Unknown, format!("status-{status}")),
    }
}

/// The address as it is given, perhaps without a scheme or with a slash at the end.
fn base_url(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let text = if text.contains("://") { text.to_owned() } else { format!("http://{text}") };
    let url = url::Url::parse(&text).ok().filter(|url| matches!(url.scheme(), "http" | "https") && url.has_host());
    if url.is_none() {
        tracing::warn!("The address of the sender of messages is not one, so there is no such sender");
    }
    url.map(|_| text.trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_may_come_without_a_scheme() {
        let cases = [
            ("harvest:8400", Some("http://harvest:8400")),
            (" https://harvest.example.org/ ", Some("https://harvest.example.org")),
            ("", None),
            ("ftp://harvest", None),
            ("http://", None),
        ];
        for (text, expected) in cases {
            assert_eq!(base_url(text).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn an_answer_becomes_a_receipt() {
        let cases = [
            (200, r#"{"state": "QUEUED", "reason": "later"}"#, State::Queued, Some("later")),
            (201, "gibberish", State::Unknown, Some("unreadable-response")),
            (403, "", State::Failed, Some("rejected-403")),
            (302, "", State::Unknown, Some("status-302")),
            (500, r#"{"state": "ACCEPTED"}"#, State::Unknown, Some("status-500")),
        ];
        for (status, body, state, reason) in cases {
            let receipt = read_receipt(&Answer { status, body: body.into() });
            assert_eq!((receipt.state, receipt.reason.as_deref()), (state, reason), "{status}");
        }
    }
}
