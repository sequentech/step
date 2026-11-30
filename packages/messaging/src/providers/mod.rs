// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Provider adapters. Each one sends through one provider's API and checks
//! an account's readiness; [`build`] picks the adapter from the account's
//! configuration, never from a customer or Post.

pub mod aws;
pub mod infobip;
pub mod infobip_whatsapp;
pub mod messenger;
pub mod smtp;
pub mod whatsapp;

use crate::sender::{ChannelSender, FailureKind, SendOutcome};
use anyhow::{anyhow, Result};
use chrono::{TimeZone, Utc};
use sequent_core::types::messaging::{
    AccountLimits, AccountSender, AppSecretStatus, CredentialName, MessageChannel, MessagePurpose,
    MessageReason, MessagingProvider, ProviderEndpoint, ProviderSupport, TemplateStatus,
    TokenStatus,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const META_GRAPH_URL: &str = "https://graph.facebook.com";
const SIMULATOR_AWS_REGION: &str = "us-east-1";
/// Requests that take longer end as unknown outcomes.
pub const PROVIDER_TIMEOUT: Duration = Duration::from_secs(15);

/// A sending account with its decrypted credentials.
#[derive(Clone)]
pub struct Account {
    pub id: String,
    pub channel: MessageChannel,
    pub sender: AccountSender,
    pub credentials: BTreeMap<CredentialName, String>,
    pub limits: AccountLimits,
    /// Where the provider sends delivery reports, when it takes one per
    /// request.
    pub callback_url: Option<String>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("sender", &self.sender)
            .field("credentials", &self.credentials.keys().collect::<Vec<_>>())
            .field("limits", &self.limits)
            .finish()
    }
}

impl Account {
    pub fn credential(&self, name: CredentialName) -> Result<&str> {
        self.credentials
            .get(&name)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| anyhow!("account {} has no {name}", self.id))
    }
}

pub const FAKE_PROVIDER_URL_ENV: &str = "MESSAGING_FAKE_PROVIDER_URL";
pub const PROVIDERS_ENV: &str = "MESSAGING_PROVIDERS";
/// Channels whose messages the deployment always simulates, comma
/// separated: FAKE_ONLY for them, whatever MESSAGING_PROVIDERS says.
pub const SIMULATED_CHANNELS_ENV: &str = "MESSAGING_SIMULATED_CHANNELS";
pub const FAKE_PROVIDER_NOT_CONFIGURED: &str = "This deployment has no local provider";
pub const PROVIDER_CANNOT_BE_SIMULATED: &str =
    "This deployment simulates every message and this provider has no simulator";

#[allow(non_camel_case_types)]
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, strum_macros::Display, strum_macros::EnumString,
)]
pub enum ProviderPolicy {
    #[default]
    ANY,
    FAKE_ONLY,
}

#[derive(Clone)]
pub struct SimulationKey([u8; 32]);

impl std::fmt::Debug for SimulationKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SimulationKey([redacted])")
    }
}

impl SimulationKey {
    pub fn new(secret: &[u8]) -> Result<Self> {
        use hmac::{Hmac, Mac};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret)?;
        mac.update(b"step:messaging:simulation:v1");
        Ok(Self(mac.finalize().into_bytes().into()))
    }

    fn credential(&self, account_id: &str, name: CredentialName) -> Result<String> {
        use hmac::{Hmac, Mac};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&self.0)?;
        mac.update(name.to_string().as_bytes());
        mac.update(b"\0");
        mac.update(account_id.as_bytes());
        Ok(format!(
            "STEPFAKE{}",
            hex::encode_upper(mac.finalize().into_bytes())
        ))
    }
}

/// Deployment simulator settings and provider policy.
#[derive(Debug, Clone, Default)]
pub struct Endpoints {
    /// Direct loopback peers for adapter integration tests.
    #[cfg(any(test, feature = "test-support"))]
    pub meta_graph: Option<String>,
    #[cfg(any(test, feature = "test-support"))]
    pub infobip: Option<String>,
    #[cfg(any(test, feature = "test-support"))]
    pub aws: Option<String>,
    /// An optional base shared by the fake Meta, Infobip and AWS adapters.
    pub fake_provider: Option<String>,
    pub policy: ProviderPolicy,
    /// Channels simulated whatever the policy (FAKE_ONLY for them).
    pub simulated_channels: BTreeSet<MessageChannel>,
    pub simulation_key: Option<SimulationKey>,
}

/// What the log shows of a deployment address: its host and port only,
/// never credentials, a path or a query that may come with it.
pub fn logged_address(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(url) => match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            (None, _) => "an address without a host".to_string(),
        },
        Err(_) => "an unreadable address".to_string(),
    }
}

fn simulator_base_url(base: &str) -> Result<reqwest::Url> {
    let invalid = || anyhow!("The deployment's local provider address is invalid");
    let url = reqwest::Url::parse(base).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}

impl Endpoints {
    /// Read the same way by harvest and windmill.
    pub fn from_env() -> Result<Self> {
        if matches!(
            std::env::var(PROVIDERS_ENV),
            Err(std::env::VarError::NotUnicode(_))
        ) {
            return Err(anyhow!("{PROVIDERS_ENV} must be ANY or FAKE_ONLY"));
        }
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Unset and blank variables are absent.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let read = |name: &str| {
            var(name)
                .map(|value| value.trim().trim_end_matches('/').to_string())
                .filter(|value| !value.is_empty())
        };
        let endpoints = Endpoints {
            fake_provider: read(FAKE_PROVIDER_URL_ENV),
            policy: var(PROVIDERS_ENV)
                .filter(|value| !value.trim().is_empty())
                .map(|value| value.trim().parse())
                .transpose()
                .map_err(|_| anyhow!("{PROVIDERS_ENV} must be ANY or FAKE_ONLY"))?
                .unwrap_or_default(),
            simulated_channels: var(SIMULATED_CHANNELS_ENV)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|channel| !channel.is_empty())
                .map(|channel| {
                    channel.parse::<MessageChannel>().map_err(|_| {
                        anyhow!(
                            "{SIMULATED_CHANNELS_ENV} must list channels among EMAIL, SMS, WHATSAPP, VIBER and MESSENGER"
                        )
                    })
                })
                .collect::<Result<_>>()?,
            ..Self::default()
        };
        if endpoints.policy == ProviderPolicy::FAKE_ONLY && endpoints.fake_provider.is_none() {
            return Err(anyhow!(
                "{FAKE_PROVIDER_URL_ENV} is required by {PROVIDERS_ENV}=FAKE_ONLY"
            ));
        }
        if !endpoints.simulated_channels.is_empty() && endpoints.fake_provider.is_none() {
            return Err(anyhow!(
                "{FAKE_PROVIDER_URL_ENV} is required by {SIMULATED_CHANNELS_ENV}"
            ));
        }
        if let Some(address) = &endpoints.fake_provider {
            simulator_base_url(address)?;
            tracing::info!(
                policy = %endpoints.policy,
                simulated_channels = ?endpoints.simulated_channels,
                "{FAKE_PROVIDER_URL_ENV} is configured ({})",
                logged_address(address)
            );
        } else {
            tracing::info!(policy = %endpoints.policy, "No messaging simulator is configured");
        }
        Ok(endpoints)
    }

    /// The policy for a channel's messages: FAKE_ONLY for a simulated
    /// channel, else the deployment's.
    pub fn policy_for(&self, channel: Option<MessageChannel>) -> ProviderPolicy {
        match channel {
            Some(channel) if self.simulated_channels.contains(&channel) => {
                ProviderPolicy::FAKE_ONLY
            }
            _ => self.policy,
        }
    }

    pub fn endpoint_for(&self, sender: &AccountSender) -> Result<ProviderEndpoint> {
        match (
            self.policy_for(sender.provider().channel()),
            sender.provider_endpoint(),
        ) {
            (ProviderPolicy::FAKE_ONLY, Some(_)) => Ok(ProviderEndpoint::FAKE_PROVIDER),
            (ProviderPolicy::FAKE_ONLY, None) => Err(anyhow!(PROVIDER_CANNOT_BE_SIMULATED)),
            (ProviderPolicy::ANY, endpoint) => Ok(endpoint.unwrap_or_default()),
        }
    }

    /// Simulated requests use an account-specific outbound credential set
    /// derived from the deployment key.
    pub fn simulated_credentials(
        &self,
        account_id: &str,
        sender: &AccountSender,
    ) -> Result<Option<BTreeMap<CredentialName, String>>> {
        let Some(key) = self.simulation_key_for(sender)? else {
            return Ok(None);
        };
        let provider = sender.provider();
        let names = match provider {
            MessagingProvider::AWS_SES | MessagingProvider::AWS_SNS => {
                provider.accepted_credentials()
            }
            _ => provider.required_credentials(),
        };
        names
            .into_iter()
            .map(|name| Ok((name, key.credential(account_id, name)?)))
            .collect::<Result<BTreeMap<_, _>>>()
            .map(Some)
    }

    /// Derive a credential for a simulated callback without exposing it to
    /// the outbound provider adapter.
    pub fn simulated_callback_credential(
        &self,
        account_id: &str,
        sender: &AccountSender,
        name: CredentialName,
    ) -> Result<Option<String>> {
        if self.fake_provider.is_none() {
            return Ok(None);
        }
        self.simulation_key_for(sender)?
            .map(|key| key.credential(account_id, name))
            .transpose()
    }

    fn simulation_key_for(&self, sender: &AccountSender) -> Result<Option<&SimulationKey>> {
        if self.endpoint_for(sender)? != ProviderEndpoint::FAKE_PROVIDER {
            return Ok(None);
        }
        self.simulation_key
            .as_ref()
            .map(Some)
            .ok_or_else(|| anyhow!("Simulator credentials are unavailable"))
    }

    /// Resolve the simulator when the account or deployment selects it.
    /// Missing or invalid deployment configuration must never fall back to
    /// the account's real provider.
    pub fn fake_address_for(&self, sender: &AccountSender) -> Result<Option<String>> {
        if self.endpoint_for(sender)? != ProviderEndpoint::FAKE_PROVIDER {
            return Ok(None);
        }
        let segment = match sender.provider() {
            MessagingProvider::WHATSAPP_CLOUD_API | MessagingProvider::MESSENGER_SEND_API => "meta",
            MessagingProvider::VIBER_INFOBIP | MessagingProvider::WHATSAPP_INFOBIP => "infobip",
            MessagingProvider::AWS_SES | MessagingProvider::AWS_SNS => "aws",
            _ => return Err(anyhow!(MessageReason::UNSUPPORTED_PROVIDER.as_str())),
        };
        let base = self
            .fake_provider
            .as_deref()
            .ok_or_else(|| anyhow!(FAKE_PROVIDER_NOT_CONFIGURED))?;
        let mut url = simulator_base_url(base)?;
        url.path_segments_mut()
            .map_err(|_| anyhow!("The deployment's local provider address is invalid"))?
            .pop_if_empty()
            .push(segment);
        Ok(Some(url.into()))
    }

    #[cfg(any(test, feature = "test-support"))]
    fn test_address(&self, provider: MessagingProvider) -> Option<&str> {
        match provider {
            MessagingProvider::WHATSAPP_CLOUD_API | MessagingProvider::MESSENGER_SEND_API => {
                self.meta_graph.as_deref()
            }
            MessagingProvider::VIBER_INFOBIP | MessagingProvider::WHATSAPP_INFOBIP => {
                self.infobip.as_deref()
            }
            MessagingProvider::AWS_SES | MessagingProvider::AWS_SNS => self.aws.as_deref(),
            MessagingProvider::SMTP | MessagingProvider::HTTP_API | MessagingProvider::CONSOLE => {
                None
            }
        }
    }

    /// The sender with the deployment's address in place of the account's,
    /// for the adapters that take their address from the account.
    fn apply_address(sender: &mut AccountSender, address: &str) {
        match sender {
            AccountSender::WHATSAPP_CLOUD_API { api_base_url, .. }
            | AccountSender::MESSENGER_SEND_API { api_base_url, .. } => {
                *api_base_url = Some(address.to_string());
            }
            AccountSender::VIBER_INFOBIP { base_url, .. }
            | AccountSender::WHATSAPP_INFOBIP { base_url, .. } => {
                *base_url = address.to_string();
            }
            _ => {}
        }
    }
}

/// What an administrator is told when the deployment's address replaces
/// the account's: the account's own address isn't used.
pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(PROVIDER_TIMEOUT)
        .build()?)
}

pub async fn build(
    account: &Account,
    http: &reqwest::Client,
    endpoints: &Endpoints,
) -> Result<Box<dyn ChannelSender>> {
    let provider = account.sender.provider();
    if provider.support() == ProviderSupport::UNSUPPORTED {
        return Err(anyhow!(MessageReason::UNSUPPORTED_PROVIDER.as_str()));
    }
    if provider.capabilities(account.channel).is_none() {
        return Err(anyhow!(
            "account {} uses {provider}, which cannot send {}",
            account.id,
            account.channel
        ));
    }
    let fake = endpoints.fake_address_for(&account.sender)?;
    let address = fake.as_deref();
    #[cfg(any(test, feature = "test-support"))]
    let address = address.or_else(|| endpoints.test_address(provider));
    let mut account = account.clone();
    if let Some(credentials) = endpoints.simulated_credentials(&account.id, &account.sender)? {
        account.credentials = credentials;
    }
    for credential in provider.required_credentials() {
        account
            .credential(credential)
            .map_err(|_| anyhow!(missing_credential_reason(credential)))?;
    }
    if let Some(address) = address {
        Endpoints::apply_address(&mut account.sender, address);
    }
    if fake.is_some() {
        if let AccountSender::AWS_SES { region, .. } | AccountSender::AWS_SNS { region, .. } =
            &mut account.sender
        {
            // A fake endpoint can sign any region. Avoid the workload
            // metadata fallback for accounts without a stored region.
            region.get_or_insert_with(|| SIMULATOR_AWS_REGION.to_string());
        }
    }
    Ok(match &account.sender {
        AccountSender::WHATSAPP_CLOUD_API { .. } => Box::new(whatsapp::WhatsAppSender::new(
            account.clone(),
            http.clone(),
            META_GRAPH_URL.to_string(),
        )?),
        AccountSender::MESSENGER_SEND_API { .. } => Box::new(messenger::MessengerSender::new(
            account.clone(),
            http.clone(),
            META_GRAPH_URL.to_string(),
        )?),
        AccountSender::VIBER_INFOBIP { .. } => Box::new(infobip::InfobipViberSender::new(
            account.clone(),
            http.clone(),
        )?),
        AccountSender::WHATSAPP_INFOBIP { .. } => Box::new(
            infobip_whatsapp::InfobipWhatsAppSender::new(account.clone(), http.clone())?,
        ),
        AccountSender::AWS_SNS { .. } => Box::new(aws::SnsSender::new(&account, address).await?),
        AccountSender::AWS_SES { .. } => Box::new(aws::SesSender::new(&account, address).await?),
        AccountSender::SMTP { .. } => Box::new(smtp::SmtpSender::new(&account)?),
        // Removed providers were refused above: their accounts load, and
        // can't send.
        AccountSender::HTTP_API(_) | AccountSender::CONSOLE {} => {
            return Err(anyhow!(MessageReason::UNSUPPORTED_PROVIDER.as_str()))
        }
    })
}

/// Graph API error codes that mean "try again later": application and
/// account rate limits, throughput and pair limits. Meta answers them with
/// a 4xx status, like permanent refusals.
const META_TRANSIENT_CODES: &[&str] = &["4", "17", "32", "613", "80007", "130429", "131056"];

/// Marks Meta's throttling refusals as transient.
pub(crate) fn meta_outcome(outcome: SendOutcome) -> SendOutcome {
    match outcome {
        SendOutcome::Rejected(mut failure)
            if failure
                .code
                .as_deref()
                .is_some_and(|code| META_TRANSIENT_CODES.contains(&code)) =>
        {
            failure.kind = FailureKind::TRANSIENT;
            SendOutcome::Rejected(failure)
        }
        other => other,
    }
}

/// Meta's `debug_token` on the account's own token: whether it is valid,
/// when it expires, and which of the `needed` permissions it lacks. `None`
/// when Meta didn't answer it: the check says nothing it didn't read.
pub(crate) async fn meta_token_status(
    http: &reqwest::Client,
    base_url: &str,
    token: &str,
    needed: &[&str],
) -> Option<TokenStatus> {
    let (status, body) = exchange(
        http.get(format!("{base_url}/debug_token"))
            .query(&[("input_token", token)])
            .bearer_auth(token),
    )
    .await
    .ok()?;
    if status != 200 {
        return None;
    }
    let body: Value = serde_json::from_str(&body).ok()?;
    let data = body.get("data")?;
    let valid = data["is_valid"].as_bool()?;
    // 0 means the token doesn't expire.
    let expires_at = data["expires_at"]
        .as_i64()
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| Utc.timestamp_opt(seconds, 0).single())
        .map(|at| at.to_rfc3339());
    let missing_scopes = match data["scopes"].as_array() {
        Some(scopes) => needed
            .iter()
            .filter(|scope| !scopes.iter().any(|s| s.as_str() == Some(scope)))
            .map(|scope| scope.to_string())
            .collect(),
        None => vec![],
    };
    Some(TokenStatus {
        valid,
        expires_at,
        missing_scopes,
    })
}

/// Meta's `message_templates` answer: every template with its category
/// and status per language, and the languages approved per purpose
/// (authentication templates carry codes, utility templates notices).
pub(crate) fn meta_templates(
    body: &str,
) -> (Vec<TemplateStatus>, BTreeMap<MessagePurpose, Vec<String>>) {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    whatsapp_templates(
        body["data"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    )
}

/// WhatsApp templates, as Meta or a partner relaying it lists them (`name`,
/// `language`, `status`, `category`): every one with its status per
/// language, and the languages approved per purpose.
pub(crate) fn whatsapp_templates(
    list: &[Value],
) -> (Vec<TemplateStatus>, BTreeMap<MessagePurpose, Vec<String>>) {
    let mut templates = vec![];
    let mut approved: BTreeMap<MessagePurpose, Vec<String>> = BTreeMap::new();
    for template in list {
        let (Some(name), Some(language), Some(status)) = (
            template["name"].as_str(),
            template["language"].as_str(),
            template["status"].as_str(),
        ) else {
            continue;
        };
        let category = template["category"].as_str();
        templates.push(TemplateStatus {
            name: name.to_string(),
            language: language.to_string(),
            category: category.map(str::to_string),
            status: status.to_string(),
        });
        if status != "APPROVED" {
            continue;
        }
        let purpose = match category {
            Some("AUTHENTICATION") => MessagePurpose::OTP,
            Some("UTILITY") => MessagePurpose::NOTICE,
            _ => continue,
        };
        let languages = approved.entry(purpose).or_default();
        if !languages.iter().any(|l| l == language) {
            languages.push(language.to_string());
        }
    }
    (templates, approved)
}

/// The reason given when a provider has an API for templates and it
/// couldn't be read.
pub const TEMPLATES_NOT_READ: &str = "The provider's templates couldn't be read";

// The provider checks' reasons (R5-15): constants, or a constant start
// followed by one value, so the Admin Portal translates every one of them
// (`messagingReasons.ts`). Never a provider's body or a credential.

/// The provider's API didn't answer.
pub const PROVIDER_UNREACHABLE: &str = "The provider couldn't be reached";
/// Followed by the HTTP status the provider answered a check with.
pub const PROVIDER_STATUS_PREFIX: &str = "The provider answered with status ";
/// Followed by the name of the credential the account lacks.
pub const MISSING_CREDENTIAL_PREFIX: &str = "Missing credential: ";
/// Followed by what the provider's SDK said (AWS).
pub const CHECK_FAILED_PREFIX: &str = "The provider's check failed: ";
/// Followed by Meta's code for the number's status (`PENDING`, ...).
pub const NUMBER_STATUS_PREFIX: &str = "The number's status is ";
/// Followed by Meta's code for the display name's review.
pub const NUMBER_NAME_PREFIX: &str = "The number's display name is ";
pub const NUMBER_IN_SANDBOX: &str = "The number is in sandbox mode";
pub const NUMBER_NOT_VERIFIED: &str = "The number's code is not verified";
pub const SMS_SANDBOX: &str = "The account is in the SMS sandbox";
pub const SES_SANDBOX: &str = "The account is in the SES sandbox";
pub const SES_SENDING_DISABLED: &str = "Sending is disabled for this account";
pub const SMTP_REFUSED: &str = "SMTP server unreachable or credentials rejected";
/// Meta's `debug_token` says the token isn't valid, or it has expired.
pub const TOKEN_INVALID: &str = "The access token isn't valid or has expired";
/// The token lacks the permission to send (R5-11).
pub const TOKEN_CANNOT_SEND: &str = "The access token lacks the permission to send";
/// Meta's `debug_token` didn't answer.
pub const TOKEN_NOT_CHECKED: &str = "The access token couldn't be checked";
/// Meta refused the proof made with the app secret (R5-16).
pub const APP_SECRET_REFUSED: &str = "Meta refused the app secret";
/// The proof made with the app secret couldn't be checked (R5-16).
pub const APP_SECRET_NOT_CHECKED: &str = "The app secret couldn't be checked";

/// [`PROVIDER_STATUS_PREFIX`] with the status.
pub fn provider_status_reason(status: u16) -> String {
    format!("{PROVIDER_STATUS_PREFIX}{status}")
}

/// [`MISSING_CREDENTIAL_PREFIX`] with the credential's name.
pub fn missing_credential_reason(name: CredentialName) -> String {
    format!("{MISSING_CREDENTIAL_PREFIX}{name}")
}

/// [`CHECK_FAILED_PREFIX`] with what failed.
pub fn check_failed_reason(detail: impl std::fmt::Display) -> String {
    format!("{CHECK_FAILED_PREFIX}{detail}")
}

/// The permission a Meta token needs to send, by provider: WhatsApp's and
/// the Page's messaging permission. `None` for other providers.
pub fn meta_send_scope(provider: MessagingProvider) -> Option<&'static str> {
    match provider {
        MessagingProvider::WHATSAPP_CLOUD_API => Some("whatsapp_business_messaging"),
        MessagingProvider::MESSENGER_SEND_API => Some("pages_messaging"),
        _ => None,
    }
}

/// Checks the account's app secret with Meta (R5-16): a Graph lookup of
/// `object_id` with `appsecret_proof`, the HMAC-SHA256 of the token keyed
/// by the secret. Graph refuses a proof that doesn't match the app's
/// secret, with an error that names `appsecret_proof`. `None` when the
/// account has no app secret.
pub(crate) async fn meta_app_secret_status(
    http: &reqwest::Client,
    base_url: &str,
    object_id: &str,
    token: &str,
    app_secret: Option<&str>,
) -> Option<AppSecretStatus> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    let app_secret = app_secret.filter(|secret| !secret.is_empty())?;
    let not_checked = || AppSecretStatus {
        valid: None,
        reason: Some(APP_SECRET_NOT_CHECKED.to_string()),
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(app_secret.as_bytes()) else {
        return Some(not_checked());
    };
    mac.update(token.as_bytes());
    let proof = hex::encode(mac.finalize().into_bytes());
    Some(
        match exchange(
            http.get(format!("{base_url}/{object_id}"))
                .query(&[("fields", "id"), ("appsecret_proof", proof.as_str())])
                .bearer_auth(token),
        )
        .await
        {
            Ok((200, _)) => AppSecretStatus {
                valid: Some(true),
                reason: None,
            },
            Ok((400 | 403, body)) if body.contains("appsecret_proof") => AppSecretStatus {
                valid: Some(false),
                reason: Some(APP_SECRET_REFUSED.to_string()),
            },
            _ => not_checked(),
        },
    )
}

/// Sends a request and reads its body, keeping the error for outcome
/// classification.
pub(crate) async fn exchange(
    request: reqwest::RequestBuilder,
) -> std::result::Result<(u16, String), reqwest::Error> {
    let response = request.send().await?;
    let status = response.status().as_u16();
    let body = response.text().await?;
    Ok((status, body))
}

#[cfg(test)]
mod tests {

    /// Regression (R1-17): an override URL was logged whole, credentials
    /// in it too.
    #[test]
    fn logs_name_an_override_by_its_host_only() {
        assert_eq!(
            super::logged_address("https://user:pass@graph.example.org:8443/v1?token=x"),
            "graph.example.org:8443"
        );
        assert_eq!(
            super::logged_address("http://harvest:8400/fake-provider/meta"),
            "harvest:8400"
        );
        assert_eq!(super::logged_address("not a url"), "an unreadable address");
    }
    use super::*;
    use crate::destination::Destination;
    use crate::sender::OutboundMessage;
    use crate::test_server::{Reply, TestServer};
    use sequent_core::types::messaging::{MessageContent, MessagePurpose, OutOfWindowPolicy};
    use serde_json::json;
    use std::collections::HashMap;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn whatsapp(api_base_url: Option<&str>) -> AccountSender {
        AccountSender::WHATSAPP_CLOUD_API {
            provider_endpoint: Default::default(),
            business_account_id: "waba-1".to_string(),
            phone_number_id: "pn-1".to_string(),
            display_phone_number: "+63 917 000 0000".to_string(),
            display_name: None,
            api_version: "v23.0".to_string(),
            api_base_url: api_base_url.map(str::to_string),
        }
    }

    fn viber(base_url: &str) -> AccountSender {
        AccountSender::VIBER_INFOBIP {
            provider_endpoint: Default::default(),
            base_url: base_url.to_string(),
            sender: "Elections".to_string(),
            content_mode: Default::default(),
            approved_templates: BTreeMap::new(),
        }
    }

    #[test]
    fn legacy_environment_addresses_cannot_override_real_accounts() {
        let endpoints = Endpoints::from_vars(vars(&[
            ("MESSAGING_META_GRAPH_URL", "http://127.0.0.1:9"),
            ("MESSAGING_INFOBIP_URL", "http://127.0.0.1:9"),
            ("MESSAGING_AWS_ENDPOINT_URL", "http://127.0.0.1:9"),
        ]))
        .unwrap();
        assert!(endpoints.fake_provider.is_none());
        assert_eq!(
            endpoints.endpoint_for(&whatsapp(None)).unwrap(),
            ProviderEndpoint::PROVIDER
        );
        assert!(endpoints
            .test_address(MessagingProvider::VIBER_INFOBIP)
            .is_none());
    }

    fn account(channel: MessageChannel, sender: AccountSender) -> Account {
        Account {
            id: "account-1".to_string(),
            channel,
            sender,
            credentials: BTreeMap::from([(CredentialName::API_KEY, "key-1".to_string())]),
            limits: AccountLimits::default(),
            callback_url: None,
        }
    }

    #[test]
    fn fake_accounts_use_one_base_url_with_a_provider_path() {
        let endpoints = Endpoints::from_vars(vars(&[(
            "MESSAGING_FAKE_PROVIDER_URL",
            "http://harvest:8400/fake-provider/",
        )]))
        .unwrap();
        let mut senders = [
            (serde_json::to_value(whatsapp(None)).unwrap(), "meta"),
            (
                serde_json::to_value(viber("https://abc.api.infobip.com")).unwrap(),
                "infobip",
            ),
            (
                json!({"provider": "AWS_SNS", "sender_id": "Elections"}),
                "aws",
            ),
        ];
        for (wire, path) in &mut senders {
            let real = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(endpoints.fake_address_for(&real).unwrap(), None);
            wire["provider_endpoint"] = json!("FAKE_PROVIDER");
            let fake = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(
                endpoints.fake_address_for(&fake).unwrap().as_deref(),
                Some(format!("http://harvest:8400/fake-provider/{path}").as_str())
            );
        }
    }

    #[tokio::test]
    async fn a_fake_account_cannot_build_an_adapter_without_a_fake_address() {
        let sender = serde_json::from_value(json!({
            "provider": "VIBER_INFOBIP",
            "provider_endpoint": "FAKE_PROVIDER",
            "base_url": "https://abc.api.infobip.com",
            "sender": "Elections"
        }))
        .unwrap();
        let error = build(
            &account(MessageChannel::VIBER, sender),
            &reqwest::Client::new(),
            &Endpoints::default(),
        )
        .await
        .err()
        .expect("a fake account without a fake address must be refused");
        assert_eq!(error.to_string(), "This deployment has no local provider");
    }

    #[tokio::test]
    async fn fake_only_does_not_build_a_real_adapter_when_simulation_credentials_are_unavailable() {
        let endpoints = Endpoints::from_vars(vars(&[
            ("MESSAGING_PROVIDERS", "FAKE_ONLY"),
            (FAKE_PROVIDER_URL_ENV, "http://127.0.0.1:9/fake-provider"),
        ]))
        .unwrap();
        let error = build(
            &account(MessageChannel::VIBER, viber("https://abc.api.infobip.com")),
            &reqwest::Client::new(),
            &endpoints,
        )
        .await
        .err()
        .expect("the account must not send with its real credentials");
        assert_eq!(error.to_string(), "Simulator credentials are unavailable");
    }

    fn sender(value: Value) -> AccountSender {
        serde_json::from_value(value).unwrap()
    }

    /// One account per channel, each with no saved choice: its provider.
    fn senders() -> Vec<(MessageChannel, AccountSender)> {
        vec![
            (
                MessageChannel::EMAIL,
                sender(json!({"provider": "AWS_SES", "from_address": "codes@example.org"})),
            ),
            (
                MessageChannel::SMS,
                sender(json!({"provider": "AWS_SNS", "region": "ap-southeast-1"})),
            ),
            (MessageChannel::WHATSAPP, whatsapp(None)),
            (MessageChannel::VIBER, viber("https://abc.api.infobip.com")),
            (
                MessageChannel::MESSENGER,
                sender(json!({
                    "provider": "MESSENGER_SEND_API",
                    "page_id": "page-1",
                    "api_version": "v23.0"
                })),
            ),
        ]
    }

    const SIMULATED: &str = "WHATSAPP,VIBER,MESSENGER";
    const FAKE_URL: &str = "http://127.0.0.1:9/fake-provider";

    fn endpoints_with(pairs: &[(&str, &str)]) -> Endpoints {
        let mut all = vec![(FAKE_PROVIDER_URL_ENV, FAKE_URL)];
        all.extend_from_slice(pairs);
        Endpoints::from_vars(vars(&all)).unwrap()
    }

    fn endpoints_by_channel(endpoints: &Endpoints) -> Vec<(MessageChannel, ProviderEndpoint)> {
        senders()
            .iter()
            .map(|(channel, sender)| (*channel, endpoints.endpoint_for(sender).unwrap()))
            .collect()
    }

    #[test]
    fn simulated_channels_use_the_fake_provider_and_the_others_their_provider() {
        let endpoints = endpoints_with(&[(SIMULATED_CHANNELS_ENV, SIMULATED)]);
        assert_eq!(
            endpoints_by_channel(&endpoints),
            vec![
                (MessageChannel::EMAIL, ProviderEndpoint::PROVIDER),
                (MessageChannel::SMS, ProviderEndpoint::PROVIDER),
                (MessageChannel::WHATSAPP, ProviderEndpoint::FAKE_PROVIDER),
                (MessageChannel::VIBER, ProviderEndpoint::FAKE_PROVIDER),
                (MessageChannel::MESSENGER, ProviderEndpoint::FAKE_PROVIDER),
            ]
        );
        assert_eq!(
            endpoints.policy_for(Some(MessageChannel::EMAIL)),
            ProviderPolicy::ANY
        );
        assert_eq!(
            endpoints.policy_for(Some(MessageChannel::VIBER)),
            ProviderPolicy::FAKE_ONLY
        );
        assert_eq!(endpoints.policy_for(None), ProviderPolicy::ANY);
    }

    #[test]
    fn an_accounts_saved_choice_still_simulates_a_channel_that_is_not() {
        let endpoints = endpoints_with(&[(SIMULATED_CHANNELS_ENV, SIMULATED)]);
        let email = sender(json!({
            "provider": "AWS_SES",
            "provider_endpoint": "FAKE_PROVIDER",
            "from_address": "codes@example.org"
        }));
        assert_eq!(
            endpoints.endpoint_for(&email).unwrap(),
            ProviderEndpoint::FAKE_PROVIDER
        );
    }

    #[test]
    fn fake_only_simulates_every_channel_and_no_simulated_channel_none() {
        let simulated = endpoints_with(&[
            (PROVIDERS_ENV, "FAKE_ONLY"),
            (SIMULATED_CHANNELS_ENV, SIMULATED),
        ]);
        assert!(endpoints_by_channel(&simulated)
            .iter()
            .all(|(_, endpoint)| *endpoint == ProviderEndpoint::FAKE_PROVIDER));
        let providers = endpoints_with(&[(PROVIDERS_ENV, "ANY")]);
        assert!(endpoints_by_channel(&providers)
            .iter()
            .all(|(_, endpoint)| *endpoint == ProviderEndpoint::PROVIDER));
        let blank = endpoints_with(&[(SIMULATED_CHANNELS_ENV, " , ")]);
        assert!(blank.simulated_channels.is_empty());
    }

    #[test]
    fn a_simulated_channels_real_credentials_are_replaced() {
        let mut endpoints = endpoints_with(&[(SIMULATED_CHANNELS_ENV, SIMULATED)]);
        let (_, viber) = &senders()[3];
        let (_, email) = &senders()[0];
        assert_eq!(
            endpoints
                .simulated_credentials("account-1", viber)
                .err()
                .map(|error| error.to_string()),
            Some("Simulator credentials are unavailable".to_string())
        );
        endpoints.simulation_key = Some(SimulationKey::new(b"synthetic test secret").unwrap());
        let replaced = endpoints
            .simulated_credentials("account-1", viber)
            .unwrap()
            .expect("a simulated channel's credentials must be replaced");
        assert!(replaced.values().all(|value| value.starts_with("STEPFAKE")));
        assert!(endpoints
            .simulated_credentials("account-1", email)
            .unwrap()
            .is_none());
    }

    #[test]
    fn unknown_simulated_channels_and_a_missing_address_are_refused() {
        for listed in ["TELEGRAM", "whatsapp", "WHATSAPP;VIBER", "SMS,PIGEON"] {
            let error = Endpoints::from_vars(vars(&[
                (FAKE_PROVIDER_URL_ENV, FAKE_URL),
                (SIMULATED_CHANNELS_ENV, listed),
            ]))
            .unwrap_err();
            assert_eq!(
                error.to_string(),
                "MESSAGING_SIMULATED_CHANNELS must list channels among EMAIL, SMS, WHATSAPP, VIBER and MESSENGER",
                "{listed}"
            );
        }
        let missing =
            Endpoints::from_vars(vars(&[(SIMULATED_CHANNELS_ENV, "WHATSAPP")])).unwrap_err();
        assert_eq!(
            missing.to_string(),
            "MESSAGING_FAKE_PROVIDER_URL is required by MESSAGING_SIMULATED_CHANNELS"
        );
    }

    #[test]
    fn unknown_policy_and_missing_fake_only_address_are_refused() {
        let invalid = Endpoints::from_vars(vars(&[(PROVIDERS_ENV, "FAKE-ONLY")])).unwrap_err();
        assert_eq!(
            invalid.to_string(),
            "MESSAGING_PROVIDERS must be ANY or FAKE_ONLY"
        );
        let missing = Endpoints::from_vars(vars(&[(PROVIDERS_ENV, "FAKE_ONLY")])).unwrap_err();
        assert_eq!(
            missing.to_string(),
            "MESSAGING_FAKE_PROVIDER_URL is required by MESSAGING_PROVIDERS=FAKE_ONLY"
        );
    }

    #[test]
    fn invalid_simulator_addresses_are_refused_at_startup() {
        for address in [
            "harvest:8400/fake-provider",
            "http://user@harvest:8400/fake-provider",
            "http://harvest:8400/fake-provider?query=yes",
        ] {
            assert!(Endpoints::from_vars(vars(&[(FAKE_PROVIDER_URL_ENV, address)])).is_err());
        }
    }

    #[tokio::test]
    async fn fake_only_replaces_real_credentials_before_sending() {
        let real = TestServer::start(vec![]).await;
        let fake = TestServer::start(vec![Reply::Json(
            200,
            json!({
                "messages": [{"messageId": "k:1"}]
            }),
        )])
        .await;
        let mut endpoints = Endpoints::from_vars(vars(&[
            (PROVIDERS_ENV, "FAKE_ONLY"),
            (FAKE_PROVIDER_URL_ENV, &fake.base_url),
        ]))
        .unwrap();
        endpoints.simulation_key = Some(SimulationKey::new(b"simulation test").unwrap());
        let account = account(MessageChannel::VIBER, viber(&real.base_url));
        let sender = build(&account, &reqwest::Client::new(), &endpoints)
            .await
            .unwrap();
        assert!(matches!(
            sender.send(&viber_notice()).await,
            SendOutcome::Accepted { .. }
        ));
        assert!(real.requests().is_empty());
        let requests = fake.requests();
        assert_eq!(requests[0].path, "/infobip/viber/2/messages");
        let auth = requests[0].header("authorization").unwrap();
        assert!(auth.starts_with("App STEPFAKE"));
        assert!(!auth.contains("key-1"));
    }

    #[tokio::test]
    async fn simulated_aws_checks_without_a_saved_region_use_a_local_default() {
        let fake = TestServer::start(vec![Reply::Raw(
            200,
            "text/xml",
            concat!(
                "<GetSMSSandboxAccountStatusResponse xmlns=\"http://sns.amazonaws.com/doc/2010-03-31/\">",
                "<GetSMSSandboxAccountStatusResult><IsInSandbox>false</IsInSandbox>",
                "</GetSMSSandboxAccountStatusResult><ResponseMetadata><RequestId>test</RequestId>",
                "</ResponseMetadata></GetSMSSandboxAccountStatusResponse>"
            )
            .to_string(),
        )]).await;
        let mut endpoints = Endpoints::from_vars(vars(&[
            (PROVIDERS_ENV, "FAKE_ONLY"),
            (FAKE_PROVIDER_URL_ENV, &fake.base_url),
        ]))
        .unwrap();
        endpoints.simulation_key = Some(SimulationKey::new(b"simulation test").unwrap());
        let sender = serde_json::from_value(json!({
            "provider": "AWS_SNS",
            "sender_id": "Elections"
        }))
        .unwrap();
        let adapter = build(
            &account(MessageChannel::SMS, sender),
            &reqwest::Client::new(),
            &endpoints,
        )
        .await
        .unwrap();
        assert!(adapter.check().await.connected);
        let requests = fake.requests();
        let auth = requests[0].header("authorization").unwrap();
        assert!(auth.contains("Credential=STEPFAKE"));
        assert!(auth.contains("/us-east-1/sns/aws4_request"));
    }

    #[tokio::test]
    async fn the_infobip_adapter_supports_an_injected_loopback_peer() {
        let server = TestServer::start(vec![Reply::Json(
            200,
            json!({"messages": [{"messageId": "k:1"}]}),
        )])
        .await;
        let endpoints = Endpoints {
            infobip: Some(server.base_url.clone()),
            ..Default::default()
        };
        let sender = build(
            &account(MessageChannel::VIBER, viber("https://unused.example.org")),
            &reqwest::Client::new(),
            &endpoints,
        )
        .await
        .unwrap();
        let outcome = sender.send(&viber_notice()).await;
        assert!(
            matches!(outcome, SendOutcome::Accepted { .. }),
            "{outcome:?}"
        );
        assert_eq!(server.requests()[0].path, "/viber/2/messages");
    }

    #[tokio::test]
    async fn real_and_fake_infobip_accounts_send_to_their_own_addresses() {
        let reply = || Reply::Json(200, json!({"messages": [{"messageId": "k:1"}]}));
        let real = TestServer::start(vec![reply(), reply()]).await;
        let fake = TestServer::start(vec![reply()]).await;
        let mut endpoints =
            Endpoints::from_vars(vars(&[(FAKE_PROVIDER_URL_ENV, &fake.base_url)])).unwrap();
        endpoints.simulation_key = Some(SimulationKey::new(b"simulation test").unwrap());
        let mut wire = serde_json::to_value(viber(&real.base_url)).unwrap();
        wire["provider_endpoint"] = json!("FAKE_PROVIDER");
        let fake_sender = serde_json::from_value(wire).unwrap();
        for sender in [viber(&real.base_url), fake_sender, viber(&real.base_url)] {
            let adapter = build(
                &account(MessageChannel::VIBER, sender),
                &reqwest::Client::new(),
                &endpoints,
            )
            .await
            .unwrap();
            let outcome = adapter.send(&viber_notice()).await;
            assert!(
                matches!(outcome, SendOutcome::Accepted { .. }),
                "{outcome:?}"
            );
        }
        let real_requests = real.requests();
        assert_eq!(real_requests.len(), 2);
        for request in real_requests {
            assert_eq!(request.path, "/viber/2/messages");
            assert_eq!(request.header("authorization"), Some("App key-1"));
        }
        assert_eq!(fake.requests()[0].path, "/infobip/viber/2/messages");
        assert!(fake.requests()[0]
            .header("authorization")
            .unwrap()
            .starts_with("App STEPFAKE"));
    }

    #[tokio::test]
    async fn fake_aws_accounts_cannot_use_the_workload_role() {
        let sender = serde_json::from_value(json!({
            "provider": "AWS_SNS",
            "sender_id": "Elections",
            "provider_endpoint": "FAKE_PROVIDER"
        }))
        .unwrap();
        let endpoints =
            Endpoints::from_vars(vars(&[(FAKE_PROVIDER_URL_ENV, "http://127.0.0.1:9")])).unwrap();
        let error = build(
            &account(MessageChannel::SMS, sender),
            &reqwest::Client::new(),
            &endpoints,
        )
        .await
        .err()
        .expect("a fake AWS account needs simulator credentials");
        assert_eq!(error.to_string(), "Simulator credentials are unavailable");
    }

    fn viber_notice() -> OutboundMessage {
        OutboundMessage {
            channel: MessageChannel::VIBER,
            purpose: MessagePurpose::NOTICE,
            destination: Destination::parse(MessageChannel::VIBER, "+639171234567").unwrap(),
            language: Some("en".to_string()),
            content: MessageContent {
                subject: None,
                text: "Voting opens tomorrow.".to_string(),
                html: None,
                template_parameters: vec![],
                code: None,
            },
            provider_template: Some("tpl".to_string()),
            template_buttons: None,
            idempotency_key: "k:1".to_string(),
            expires_at: None,
            last_inbound_at: None,
            out_of_window: OutOfWindowPolicy::DISABLED,
        }
    }

    #[tokio::test]
    async fn removed_providers_load_and_cannot_send() {
        for sender in [
            serde_json::from_value::<AccountSender>(json!({"provider": "CONSOLE"})).unwrap(),
            serde_json::from_value::<AccountSender>(json!({
                "provider": "HTTP_API",
                "send": {"url": "https://gateway.example.org/send"},
            }))
            .unwrap(),
        ] {
            let error = build(
                &account(MessageChannel::SMS, sender),
                &reqwest::Client::new(),
                &Endpoints::default(),
            )
            .await
            .err()
            .expect("refused");
            assert_eq!(
                error.to_string(),
                "Unsupported provider: replace this account"
            );
        }
    }
}
