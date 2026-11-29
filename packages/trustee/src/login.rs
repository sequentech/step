// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee's login to the platform: Keycloak's password grant for the
//! trustee's user, as step-cli logs a trustee in, and the renewal of the token
//! it gets. A runner whose keys are sealed to the HSM logs in with its
//! client's service account instead, and renews its token with a new grant.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use async_trait::async_trait;
use protocol_board::trustee_sessions::RequestHeaders;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tokio::sync::Mutex;
use tracing::{info, warn};

/// Client reserved for explicitly provisioned native trustees.
pub(crate) const NATIVE_TRUSTEE_CLIENT: &str = "sequent-native-trustee";

/// How long before its expiry a token is renewed.
const RENEWAL_MARGIN: Duration = Duration::from_secs(30);

/// What the trustee logs in with. Read once from the environment and used
/// here only.
pub(crate) struct Credentials {
    pub(crate) keycloak_url: String,
    /// The tenant realm, `tenant-<tenant id>`.
    pub(crate) realm: String,
    pub(crate) client_id: String,
    /// Absent for a public client.
    pub(crate) client_secret: Option<String>,
    /// The trustee's name.
    pub(crate) username: String,
    pub(crate) password: String,
    /// Operator-updated private file; only one current code, never an OTP seed.
    pub(crate) otp_file: Option<PathBuf>,
    pub(crate) keycloak_ca_file: Option<PathBuf>,
}

/// The client whose service account a runner whose keys are sealed to the
/// HSM logs in as. Read once from the environment and used here only.
pub(crate) struct ServiceAccount {
    pub(crate) keycloak_url: String,
    /// The tenant realm, `tenant-<tenant id>`.
    pub(crate) realm: String,
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
    pub(crate) keycloak_ca_file: Option<PathBuf>,
}

/// How a runner logs in to the platform.
pub(crate) enum Login {
    /// As the trustee's user, with Keycloak's password grant.
    Password(Credentials),
    /// As its client's service account, with Keycloak's client credentials
    /// grant.
    ClientCredentials(ServiceAccount),
}

impl Login {
    fn keycloak_url(&self) -> &str {
        match self {
            Login::Password(credentials) => &credentials.keycloak_url,
            Login::ClientCredentials(account) => &account.keycloak_url,
        }
    }

    fn realm(&self) -> &str {
        match self {
            Login::Password(credentials) => &credentials.realm,
            Login::ClientCredentials(account) => &account.realm,
        }
    }

    fn client_id(&self) -> &str {
        match self {
            Login::Password(credentials) => &credentials.client_id,
            Login::ClientCredentials(account) => &account.client_id,
        }
    }

    fn client_secret(&self) -> Option<&str> {
        match self {
            Login::Password(credentials) => {
                credentials.client_secret.as_deref()
            }
            Login::ClientCredentials(account) => Some(&account.client_secret),
        }
    }
}

/// Access tokens of the runner's login, renewed before they expire.
pub(crate) struct TokenSource {
    http: reqwest::Client,
    token_url: String,
    login: Login,
    token: Option<Token>,
    last_otp: Option<String>,
}

/// The token source shared by the platform's calls and the board's.
pub(crate) type SharedTokens = Arc<Mutex<TokenSource>>;

/// The trustee's token on every request to the board service, which Harvest
/// fronts with the platform's authentication.
pub(crate) struct BoardHeaders {
    tokens: SharedTokens,
}

impl BoardHeaders {
    pub(crate) fn new(tokens: SharedTokens) -> BoardHeaders {
        BoardHeaders { tokens }
    }
}

#[async_trait(?Send)]
impl RequestHeaders for BoardHeaders {
    async fn headers(&self) -> Result<Vec<(String, String)>> {
        let mut tokens = self.tokens.lock().await;
        let token = tokens.access_token().await?;
        Ok(vec![(
            "Authorization".to_owned(),
            format!("Bearer {token}"),
        )])
    }
}

struct Token {
    access: String,
    refresh: Option<String>,
    renew_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    /// Seconds.
    expires_in: u64,
    refresh_token: Option<String>,
}

impl TokenSource {
    pub(crate) fn with_login(
        http: reqwest::Client,
        login: Login,
    ) -> TokenSource {
        let token_url = format!(
            "{}/realms/{}/protocol/openid-connect/token",
            login.keycloak_url().trim_end_matches('/'),
            login.realm()
        );
        TokenSource {
            http,
            token_url,
            login,
            token: None,
            last_otp: None,
        }
    }

    /// A token that is not due for renewal: the last one, a renewal of it, or
    /// the token of a new login when there is nothing to renew or the renewal
    /// failed.
    pub(crate) async fn access_token(&mut self) -> Result<&str> {
        let token = match self.token.take() {
            Some(token) if Instant::now() < token.renew_at => token,
            Some(Token {
                refresh: Some(refresh),
                ..
            }) => match self.renew(&refresh).await {
                Ok(token) => token,
                Err(err) => {
                    warn!(
                        "renewing the token failed, logging in again: {err:#}"
                    );
                    self.log_in().await?
                }
            },
            Some(Token { refresh: None, .. }) | None => self.log_in().await?,
        };
        Ok(self.token.insert(token).access.as_str())
    }

    async fn log_in(&mut self) -> Result<Token> {
        let credentials = match &self.login {
            Login::Password(credentials) => credentials,
            Login::ClientCredentials(account) => {
                let form = [
                    ("grant_type", "client_credentials"),
                    ("client_id", account.client_id.as_str()),
                    ("client_secret", account.client_secret.as_str()),
                ];
                let mut token =
                    self.request(&form).await.with_context(|| {
                        format!(
                            "logging in to realm {} as client {}",
                            account.realm, account.client_id
                        )
                    })?;
                // A service account's token is renewed by a new grant, not
                // with a refresh token.
                token.refresh = None;
                info!(
                    realm = %account.realm,
                    client = %account.client_id,
                    "logged in to the platform as the client's service account"
                );
                return Ok(token);
            }
        };
        let mut form = vec![
            ("grant_type", "password"),
            ("scope", "openid"),
            ("client_id", credentials.client_id.as_str()),
            ("username", credentials.username.as_str()),
            ("password", credentials.password.as_str()),
        ];
        if let Some(secret) = &credentials.client_secret {
            form.push(("client_secret", secret.as_str()));
        }
        let otp = credentials.otp_file.as_deref().map(read_otp).transpose()?;
        if let Some(code) = &otp {
            // Don't hammer Keycloak with the same expired/invalid code each
            // poll. A fresh input is required even after a failed login.
            if self.last_otp.as_ref() == Some(code) {
                anyhow::bail!("a fresh trustee OTP is required");
            }
            self.last_otp = Some(code.clone());
            form.push(("otp", code.as_str()));
        }
        let token = self.request(&form).await.with_context(|| {
            format!(
                "logging in to realm {} as {}",
                credentials.realm, credentials.username
            )
        })?;
        info!(
            realm = %credentials.realm,
            user = %credentials.username,
            "logged in to the platform"
        );
        Ok(token)
    }

    async fn renew(&self, refresh_token: &str) -> Result<Token> {
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("client_id", self.login.client_id()),
            ("refresh_token", refresh_token),
        ];
        if let Some(secret) = self.login.client_secret() {
            form.push(("client_secret", secret));
        }
        self.request(&form).await.context("renewing the token")
    }

    async fn request(&self, form: &[(&str, &str)]) -> Result<Token> {
        let requested_at = Instant::now();
        // Do not log a provider error body, which might contain submitted
        // authentication material or an unexpected token.
        let response = self
            .http
            .post(&self.token_url)
            .form(form)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("Keycloak token request failed"))?;
        if !response.status().is_success() {
            anyhow::bail!(
                "Keycloak token request returned HTTP {}",
                response.status()
            );
        }
        let answer: TokenResponse = response.json().await.map_err(|_| {
            anyhow::anyhow!("Keycloak returned an invalid token response")
        })?;
        let lifetime = Duration::from_secs(answer.expires_in);
        Ok(Token {
            access: answer.access_token,
            refresh: answer.refresh_token,
            renew_at: requested_at + lifetime.saturating_sub(RENEWAL_MARGIN),
        })
    }
}

fn read_otp(path: &Path) -> Result<String> {
    let mut raw = String::new();
    File::open(path)
        .and_then(|file| file.take(16).read_to_string(&mut raw))
        .map_err(|_| {
            anyhow::anyhow!("cannot read the private trustee OTP file")
        })?;
    let code = raw.trim_end_matches(['\r', '\n']);
    if raw.len() > 8
        || code.len() != 6
        || !code.bytes().all(|b| b.is_ascii_digit())
    {
        anyhow::bail!("the trustee OTP file must contain one six-digit code");
    }
    Ok(code.to_owned())
}

#[cfg(test)]
mod otp_tests {
    use super::read_otp;

    #[test]
    fn reads_a_single_six_digit_otp_and_does_not_echo_invalid_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("otp");
        std::fs::write(&file, "012345\r\n").unwrap();
        assert!(read_otp(&file).is_ok_and(|code| code == "012345"));
        for invalid in [
            "too-private-to-log",
            "012345\n6",
            " 012345",
            "01234",
            "012345\n\n\n",
        ] {
            std::fs::write(&file, invalid).unwrap();
            assert!(!read_otp(&file)
                .unwrap_err()
                .to_string()
                .contains(invalid));
        }
        assert_eq!(
            read_otp(&tmp.path().join("absent"))
                .unwrap_err()
                .to_string(),
            "cannot read the private trustee OTP file"
        );
    }
}

#[cfg(test)]
mod grant_tests {
    use super::*;

    /// The token requests of a login go to its realm and name its client,
    /// with the client's secret when it has one, whichever grant it uses.
    #[test]
    fn a_login_names_its_realm_client_and_secret_for_either_grant() {
        let password = Login::Password(Credentials {
            keycloak_url: "https://id.fixture.invalid".into(),
            realm: "tenant-a".into(),
            client_id: "public-client".into(),
            client_secret: None,
            username: "trustee1".into(),
            password: "fixture-password".into(),
            otp_file: None,
            keycloak_ca_file: None,
        });
        let account = Login::ClientCredentials(ServiceAccount {
            keycloak_url: "https://id.fixture.invalid".into(),
            realm: "tenant-b".into(),
            client_id: "sealed-client".into(),
            client_secret: "fixture-client-secret".into(),
            keycloak_ca_file: None,
        });
        assert_eq!(
            (
                password.realm(),
                password.client_id(),
                password.client_secret()
            ),
            ("tenant-a", "public-client", None)
        );
        assert_eq!(
            (
                account.realm(),
                account.client_id(),
                account.client_secret()
            ),
            ("tenant-b", "sealed-client", Some("fixture-client-secret"))
        );
        assert_eq!(password.keycloak_url(), account.keycloak_url());
    }
}
