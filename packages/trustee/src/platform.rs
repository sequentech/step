// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The trustee's calls to the platform: which boards are its own, and the
//! report of a halt on one of them. A runner whose keys are sealed to the HSM
//! also registers the public keys of each identity it generates.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context as _, Result};
use protocol_board::{
    TrusteeActionResult, TrusteeBoard, TrusteeBoardsResponse,
    TrusteeEventUpdates, TrusteeKeysCustody, TrusteePublicKeys, TrusteeReport,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::login::{
    BoardHeaders, Credentials, Login, ServiceAccount, SharedTokens, TokenSource,
};

/// How long a request to the platform may take before it counts as failed.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

const TRUSTEE_ROLE: &str = "trustee-ceremony";
const EVENT_UPDATES: &str =
    "query TrusteeEventUpdates { trustee_event_updates }";
const ACTION_RESULT: &str = "mutation SubmitTrusteeActionResult($result: jsonb!) { submit_trustee_action_result(result: $result) { accepted } }";

const LIST_BOARDS: &str =
    "query ListTrusteeBoards { list_trustee_boards { boards { name kind parent } } }";
const REPORT_BOARD: &str =
    "mutation ReportTrusteeBoard($report: jsonb!) { report_trustee_board(report: $report) { accepted } }";
const REGISTER_KEYS: &str =
    "mutation RegisterTrusteeKeys($registration: jsonb!) { register_trustee_keys(registration: $registration) { status } }";

/// The answer of a registration that took the keys.
const REGISTERED: &str = "REGISTERED";
/// The refusal of a registration while a running keys ceremony uses keys of
/// this trustee that are not sealed for it.
const KEYS_IN_USE: &str = "TRUSTEE_KEYS_IN_USE";

#[derive(Deserialize)]
struct RegistrationResult {
    register_trustee_keys: Option<RegistrationStatus>,
}

#[derive(Deserialize)]
struct RegistrationStatus {
    status: String,
}

/// What the platform answered a registration of keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Registration {
    /// New keys ceremonies take the registered keys.
    Registered,
    /// A running keys ceremony uses keys of this trustee that are not sealed
    /// for it: the registration is tried again on the next cycle.
    InUse,
    /// Another refusal, by its code.
    Refused(String),
}

#[derive(Deserialize)]
struct GraphqlResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
}

#[derive(Deserialize)]
struct BoardListing {
    list_trustee_boards: TrusteeBoardsResponse,
}

#[derive(Deserialize)]
struct ReportResult {
    report_trustee_board: Option<ReportAcknowledgement>,
}

#[derive(Deserialize)]
struct ReportAcknowledgement {
    accepted: bool,
}

#[derive(Deserialize)]
struct EventUpdatesResult {
    trustee_event_updates: TrusteeEventUpdates,
}

#[derive(Deserialize)]
struct ActionResultAcknowledgement {
    submit_trustee_action_result: Option<ReportAcknowledgement>,
}

/// The same public Hasura actions browser trustees call, using HTTP and JSON.
pub(crate) struct PlatformClient {
    http: reqwest::Client,
    graphql_url: String,
    tokens: SharedTokens,
}

impl PlatformClient {
    pub(crate) fn new(
        graphql_url: &str,
        credentials: Credentials,
    ) -> Result<PlatformClient> {
        PlatformClient::with_login(graphql_url, Login::Password(credentials))
    }

    /// A client of the platform that logs in as `login` says.
    pub(crate) fn with_login(
        graphql_url: &str,
        login: Login,
    ) -> Result<PlatformClient> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .context("building the platform's HTTP client")?;
        let token_http = match &login {
            Login::Password(credentials)
                if credentials.client_id
                    == crate::login::NATIVE_TRUSTEE_CLIENT =>
            {
                let path = credentials
                    .keycloak_ca_file
                    .as_ref()
                    .context("the native trustee client needs its site CA")?;
                keycloak_http(
                    path,
                    "building the native trustee Keycloak client",
                )?
            }
            Login::ClientCredentials(ServiceAccount {
                keycloak_ca_file: Some(path),
                ..
            }) => keycloak_http(
                path,
                "building the service account's Keycloak client",
            )?,
            // Keep the established shared transport for other clients.
            Login::Password(_) | Login::ClientCredentials(_) => http.clone(),
        };
        Ok(PlatformClient {
            tokens: Arc::new(Mutex::new(TokenSource::with_login(
                token_http, login,
            ))),
            http,
            graphql_url: graphql_url.to_owned(),
        })
    }

    /// The headers of the board service's requests: this client's token.
    pub(crate) fn board_headers(&self) -> BoardHeaders {
        BoardHeaders::new(Arc::clone(&self.tokens))
    }

    /// The boards that need this trustee's work, oldest first.
    pub(crate) async fn list(&mut self) -> Result<Vec<TrusteeBoard>> {
        let answer: BoardListing = self.query(LIST_BOARDS, json!({})).await?;
        Ok(answer.list_trustee_boards.boards)
    }

    /// One discovery request carries board assignments and pending actions.
    /// During a rolling upgrade only an absent new field falls back to the
    /// previous discovery endpoint; authentication and data errors still fail.
    pub(crate) async fn updates(&mut self) -> Result<TrusteeEventUpdates> {
        match self
            .query::<EventUpdatesResult>(EVENT_UPDATES, json!({}))
            .await
        {
            Ok(answer) => Ok(answer.trustee_event_updates),
            Err(error) if missing_event_updates_field(&error) => {
                Ok(TrusteeEventUpdates {
                    boards: self.list().await?,
                    actions: Vec::new(),
                    sealed_boards: None,
                })
            }
            Err(error) => Err(error),
        }
    }

    /// The updates of a runner whose keys are sealed to the HSM: the event
    /// updates query only. A platform without it holds no sealed keys, so
    /// there is no falling back to the board list.
    pub(crate) async fn sealed_updates(
        &mut self,
    ) -> Result<TrusteeEventUpdates> {
        let answer: EventUpdatesResult =
            self.query(EVENT_UPDATES, json!({})).await?;
        Ok(answer.trustee_event_updates)
    }

    /// Register `keys` as the trustee's, with their secret halves sealed to
    /// the HSM.
    pub(crate) async fn register_keys(
        &mut self,
        keys: &TrusteePublicKeys,
    ) -> Result<Registration> {
        let registration = json!({
            "signing_public_key": keys.signing_public_key,
            "share_encryption_public_key": keys.share_encryption_public_key,
            "keys_custody": TrusteeKeysCustody::HSM_SEALED,
        });
        let answer: RegistrationResult = self
            .query(REGISTER_KEYS, json!({"registration": registration}))
            .await
            .context("registering the trustee's keys")?;
        let status = answer
            .register_trustee_keys
            .context("the platform did not answer the registration")?
            .status;
        Ok(match status.as_str() {
            REGISTERED => Registration::Registered,
            KEYS_IN_USE => Registration::InUse,
            _ => Registration::Refused(status),
        })
    }

    pub(crate) async fn action_result(
        &mut self,
        result: &TrusteeActionResult,
    ) -> Result<()> {
        let answer: ActionResultAcknowledgement =
            self.query(ACTION_RESULT, json!({"result": result})).await?;
        if !answer
            .submit_trustee_action_result
            .is_some_and(|ack| ack.accepted)
        {
            bail!("The platform did not acknowledge the trustee action result");
        }
        Ok(())
    }

    /// Report a halt; only an explicit acknowledgement settles it.
    pub(crate) async fn report(
        &mut self,
        report: &TrusteeReport,
    ) -> Result<()> {
        let answer: ReportResult = self
            .query(REPORT_BOARD, json!({"report": report}))
            .await
            .with_context(|| format!("reporting board {}", report.board))?;
        if !answer
            .report_trustee_board
            .is_some_and(|acknowledgement| acknowledgement.accepted)
        {
            bail!("the platform did not acknowledge the halted board");
        }
        Ok(())
    }

    /// Fixed operations sent through the existing HTTP client. GraphQL errors
    /// may arrive with HTTP 200 and partial data; neither counts as success.
    async fn query<T: DeserializeOwned>(
        &mut self,
        query: &str,
        variables: Value,
    ) -> Result<T> {
        let token = self.tokens.lock().await.access_token().await?.to_owned();
        let answer: GraphqlResponse<T> = call(
            self.http
                .post(&self.graphql_url)
                .bearer_auth(token)
                .header("x-hasura-role", TRUSTEE_ROLE)
                .json(&json!({"query": query, "variables": variables})),
        )
        .await
        .with_context(|| format!("POST {}", self.graphql_url))?;
        if !answer.errors.is_empty() {
            bail!(
                "trustee API: {}",
                answer
                    .errors
                    .iter()
                    .map(|error| error.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        answer.data.context("the trustee API returned no data")
    }
}

/// The client of Keycloak's token requests that trusts only the CA in `path`:
/// https only, without redirects or a proxy. `building` names it if it can't
/// be built.
fn keycloak_http(
    path: &Path,
    building: &'static str,
) -> Result<reqwest::Client> {
    let pem = std::fs::read(path).map_err(|_| {
        anyhow::anyhow!("cannot read the Keycloak CA certificate file")
    })?;
    let certs = reqwest::Certificate::from_pem_bundle(&pem)
        .context("loading the Keycloak CA certificates")?;
    if certs.is_empty() {
        anyhow::bail!("the Keycloak CA file has no certificates");
    }
    let mut builder = reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .tls_built_in_root_certs(false);
    for certificate in certs {
        builder = builder.add_root_certificate(certificate);
    }
    builder.build().context(building)
}

/// Send a request and read its JSON answer.
pub(crate) async fn call<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<T> {
    send(request)
        .await?
        .json()
        .await
        .context("reading the answer")
}

/// Send a request. An answer that is not a success is an error with its
/// status and its body.
async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    let response = request.send().await?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    match response.text().await {
        Ok(body) => bail!("HTTP {status}: {body}"),
        Err(err) => {
            bail!("HTTP {status}, with a body that cannot be read: {err}")
        }
    }
}

#[cfg(test)]
#[path = "platform_tests.rs"]
pub(crate) mod tests;

fn missing_event_updates_field(error: &anyhow::Error) -> bool {
    let message = error.to_string();
    message.contains("Cannot query field \"trustee_event_updates\"")
        || message.contains(
            "field 'trustee_event_updates' not found in type: 'query_root'",
        )
}
