// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee's login to the platform: Keycloak's password grant for the
//! trustee's user, as step-cli logs a trustee in, and the renewal of the token
//! it gets. A runner whose keys are sealed to the HSM logs in with its
//! client's service account instead, and renews its token with a new grant.
//! A login Keycloak refuses holds the next one back, so that a runner's
//! retries never trip the realm's brute-force lock on its user.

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

/// The wait after a login Keycloak refused, before the next login: longer
/// than the realms' quick-login check (one second), which locks out a user
/// whose failed logins come closer together.
const FIRST_LOGIN_WAIT: Duration = Duration::from_secs(2);

/// The longest wait between two logins after refusals in a row.
const MAX_LOGIN_WAIT: Duration = Duration::from_secs(30);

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
    /// Logins Keycloak refused in a row.
    refused_logins: u32,
    /// The earliest next login, after a refused one.
    next_login_at: Option<Instant>,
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
            refused_logins: 0,
            next_login_at: None,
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

    /// A new login, unless Keycloak refused the last one and its wait has
    /// not ended. A login with an OTP file has no wait: it sends each code
    /// once, so the operator's fresh codes pace it.
    async fn log_in(&mut self) -> Result<Token> {
        let paced_by_codes = matches!(
            &self.login,
            Login::Password(credentials) if credentials.otp_file.is_some()
        );
        if let Some(at) = self.next_login_at.filter(|_| !paced_by_codes) {
            let now = Instant::now();
            if now < at {
                anyhow::bail!(
                    "Keycloak refused the last login: waiting {}s before logging in again",
                    (at - now).as_secs() + 1
                );
            }
        }
        let login = self.send_login().await;
        match &login {
            Ok(_) => {
                self.refused_logins = 0;
                self.next_login_at = None;
            }
            Err(error) if error.downcast_ref::<Refused>().is_some() => {
                self.refused_logins = self.refused_logins.saturating_add(1);
                self.next_login_at =
                    Some(Instant::now() + login_wait(self.refused_logins));
            }
            Err(_) => {}
        }
        login
    }

    async fn send_login(&mut self) -> Result<Token> {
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
        let status = response.status();
        if status.is_client_error() {
            return Err(Refused(status).into());
        }
        if !status.is_success() {
            anyhow::bail!("Keycloak token request returned HTTP {status}");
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

/// A token request Keycloak refused, such as a password grant for a wrong
/// password or a locked user, or a client's grant with a wrong secret.
#[derive(Debug)]
struct Refused(reqwest::StatusCode);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keycloak token request returned HTTP {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// The wait before the next login after `refused` logins in a row:
/// [`FIRST_LOGIN_WAIT`], doubled after each further refusal, up to
/// [`MAX_LOGIN_WAIT`].
fn login_wait(refused: u32) -> Duration {
    let doublings = refused.saturating_sub(1).min(31);
    FIRST_LOGIN_WAIT
        .checked_mul(1u32 << doublings)
        .map_or(MAX_LOGIN_WAIT, |wait| wait.min(MAX_LOGIN_WAIT))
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

#[cfg(test)]
mod login_wait_tests {
    use super::*;
    use crate::platform::tests::{serve, TOKEN};
    use std::net::TcpListener;

    const REFUSED: (u16, &str) = (
        401,
        r#"{"error":"invalid_grant","error_description":"Invalid user credentials"}"#,
    );

    fn password_login(url: String, otp_file: Option<PathBuf>) -> Login {
        Login::Password(Credentials {
            keycloak_url: url,
            realm: "tenant-fixture".into(),
            client_id: "api-key-client".into(),
            client_secret: None,
            username: "trustee1".into(),
            password: "fixture-password".into(),
            otp_file,
            keycloak_ca_file: None,
        })
    }

    fn tokens(login: Login) -> TokenSource {
        TokenSource::with_login(reqwest::Client::new(), login)
    }

    #[test]
    fn the_wait_starts_above_the_quick_login_check_and_doubles_to_its_cap() {
        assert!(FIRST_LOGIN_WAIT > Duration::from_secs(1));
        assert_eq!(login_wait(1), FIRST_LOGIN_WAIT);
        assert_eq!(login_wait(2), FIRST_LOGIN_WAIT * 2);
        assert_eq!(login_wait(4), FIRST_LOGIN_WAIT * 8);
        assert_eq!(login_wait(5), MAX_LOGIN_WAIT);
        assert_eq!(login_wait(u32::MAX), MAX_LOGIN_WAIT);
    }

    /// Two calls in one cycle, or in two cycles a second apart, send one
    /// refused login; the one after the wait logs in and ends the wait.
    #[tokio::test]
    async fn a_refused_login_holds_the_next_one_back_until_its_wait_ends() {
        let (url, server) = serve(vec![REFUSED, REFUSED, (200, TOKEN)]);
        let mut tokens = tokens(password_login(url, None));

        let refused = format!("{:#}", tokens.access_token().await.unwrap_err());
        assert!(refused.contains("HTTP 401"), "{refused}");
        let held = format!("{:#}", tokens.access_token().await.unwrap_err());
        assert!(held.contains("before logging in again"), "{held}");
        let first_wait = tokens.next_login_at.unwrap() - Instant::now();
        assert!(first_wait > Duration::from_secs(1), "{first_wait:?}");

        tokens.next_login_at = Some(Instant::now());
        assert!(tokens.access_token().await.is_err());
        let second_wait = tokens.next_login_at.unwrap() - Instant::now();
        assert!(second_wait > FIRST_LOGIN_WAIT, "{second_wait:?}");

        tokens.next_login_at = Some(Instant::now());
        assert_eq!(tokens.access_token().await.unwrap(), "issued-token");
        assert_eq!((tokens.refused_logins, tokens.next_login_at), (0, None));
        assert_eq!(server.join().unwrap().len(), 3);
    }

    /// A Keycloak that cannot be reached refused nothing: the next login is
    /// not held back.
    #[tokio::test]
    async fn an_unreachable_keycloak_holds_no_login_back() {
        let closed = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let mut tokens = tokens(password_login(url, None));
        for _ in 0..2 {
            let error =
                format!("{:#}", tokens.access_token().await.unwrap_err());
            assert!(error.contains("token request failed"), "{error}");
        }
        assert_eq!((tokens.refused_logins, tokens.next_login_at), (0, None));
    }

    /// A login with an OTP file sends each code once, so its fresh codes,
    /// not a wait, pace it: a fresh code after a refusal is sent at once.
    #[tokio::test]
    async fn a_fresh_otp_is_sent_at_once_after_a_refused_login() {
        let tmp = tempfile::tempdir().unwrap();
        let otp = tmp.path().join("otp");
        std::fs::write(&otp, "012345\n").unwrap();
        let (url, server) = serve(vec![REFUSED, (200, TOKEN)]);
        let mut tokens = tokens(password_login(url, Some(otp.clone())));

        assert!(tokens.access_token().await.is_err());
        let same = format!("{:#}", tokens.access_token().await.unwrap_err());
        assert!(same.contains("a fresh trustee OTP is required"), "{same}");
        std::fs::write(&otp, "543210\n").unwrap();
        assert_eq!(tokens.access_token().await.unwrap(), "issued-token");
        assert_eq!(server.join().unwrap().len(), 2);
    }
}
