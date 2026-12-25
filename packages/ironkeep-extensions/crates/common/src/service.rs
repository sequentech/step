// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Access tokens with which the modules talk to the rest of the platform, as the service account of a client.

use crate::remote::{Failure, exchange};
use ironkeep::{ik_core::App, ik_crypto::Secret};
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};
use tokio::sync::Mutex;

/// Milliseconds before its end from which a token is not used anymore.
const MARGIN: i64 = 30_000;
/// Seconds that a token counts if the answer does not say.
const DEFAULT_LIFE: i64 = 60;
const TIMEOUT: Duration = Duration::from_secs(10);
/// Bytes.
const LARGEST: usize = 64 << 10;
/// Tokens of so many realms are kept.
const MOST: usize = 1000;

/// Why there is no token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoToken {
    #[error("the service account is not configured")]
    NotConfigured,
    #[error("the token endpoint does not answer: {0}")]
    NoAnswer(#[from] Failure),
    #[error("the token endpoint answers with status {0}")]
    Refused(u16),
    #[error("the answer of the token endpoint has no token")]
    Unreadable,
}

/// The service account of one client, which exists in each realm that needs it.
#[derive(Clone, Debug)]
pub struct Account {
    /// Of the server with the realms.
    pub base: String,
    pub client_id: String,
    pub secret: Secret,
}

impl Account {
    /// The one of the environment.
    pub fn from_environment(read: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let read = |name| read(name).filter(|value| !value.trim().is_empty());
        Some(Self {
            base: read("KEYCLOAK_URL")?.trim().trim_end_matches('/').to_owned(),
            client_id: read("KEYCLOAK_CLIENT_ID")?,
            secret: Secret::new(read("KEYCLOAK_CLIENT_SECRET")?),
        })
    }
}

/// Fetches the tokens of an account and keeps them as long as they count.
#[derive(Debug)]
pub struct ServiceTokens {
    account: Option<Account>,
    /// By realm.
    known: Mutex<HashMap<String, Token>>,
}

#[derive(Clone, Debug)]
struct Token {
    text: Secret,
    /// Millisecond.
    until: i64,
}

#[derive(Deserialize)]
struct Answer {
    access_token: Option<String>,
    expires_in: Option<i64>,
}

impl ServiceTokens {
    pub fn new(account: Option<Account>) -> Self {
        Self { account, known: Mutex::default() }
    }

    /// A token of a realm.
    pub async fn token(&self, app: &App, realm: &str) -> Result<Secret, NoToken> {
        let account = self.account.as_ref().ok_or(NoToken::NotConfigured)?;
        let now = app.clock.millis();
        if let Some(token) = self.known.lock().await.get(realm).filter(|token| now < token.until) {
            return Ok(token.text.clone());
        }
        let token = fetch(app, account, realm, now).await?;
        let mut known = self.known.lock().await;
        known.retain(|_, token| now < token.until);
        if known.len() < MOST {
            known.insert(realm.to_owned(), token.clone());
        }
        Ok(token.text)
    }
}

async fn fetch(app: &App, account: &Account, realm: &str, now: i64) -> Result<Token, NoToken> {
    let url = format!("{}/realms/{realm}/protocol/openid-connect/token", account.base);
    let form = [
        ("client_id", account.client_id.as_str()),
        ("client_secret", account.secret.expose()),
        ("grant_type", "client_credentials"),
        ("scope", "openid"),
    ];
    let form = encode(&form);
    let request = app
        .http
        .post(url)
        .timeout(TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(form);
    let answer = exchange(request, LARGEST).await?;
    if answer.status != 200 {
        return Err(NoToken::Refused(answer.status));
    }
    let read: Answer = answer.json().ok_or(NoToken::Unreadable)?;
    let text = read.access_token.filter(|token| !token.is_empty()).ok_or(NoToken::Unreadable)?;
    let life = read.expires_in.unwrap_or(DEFAULT_LIFE).clamp(0, 86_400) * 1000;
    Ok(Token { text: Secret::new(text), until: now + life - MARGIN })
}

/// Fields as a form sends them.
fn encode(fields: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
}
