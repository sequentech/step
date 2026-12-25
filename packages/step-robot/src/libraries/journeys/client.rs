// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Clients for the public interfaces the stack keywords drive: HTTP with a
//! cookie jar and no automatic redirects, Hasura GraphQL, Keycloak's OIDC and
//! admin endpoints, and step-cli sessions. Ported from
//! `scripts/e2e/journeys/client.py`.
//!
//! The service endpoints come from the environment when first used, so a dry
//! run needs no stack.

use std::io::Read;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use base64::Engine;
use rand::RngCore;
use regex::Regex;
use serde_json::{json, Value as Json};
use sha2::Digest;

use super::diagnostics;
use crate::libraries::process::{self, Deadline, NotFinished};
use crate::libraries::{py, scratch};
use crate::library::Failure;

// ----- Environment ------------------------------------------------------------------------------

/// `os.environ[name]`.
///
/// # Errors
/// `KeyError` when it is not set.
pub fn env(name: &str) -> Result<String, Failure> {
    std::env::var(name).map_err(|_| py::key_error(name))
}

/// `os.environ.get(name, "")`.
pub fn env_or_empty(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// The super tenant's id.
///
/// # Errors
/// When `SUPER_ADMIN_TENANT_ID` is not set.
pub fn tenant_id() -> Result<String, Failure> {
    env("SUPER_ADMIN_TENANT_ID")
}

/// The tenant's Keycloak realm.
///
/// # Errors
/// When `SUPER_ADMIN_TENANT_ID` is not set.
pub fn tenant_realm() -> Result<String, Failure> {
    Ok(format!("tenant-{}", tenant_id()?))
}

/// Hasura's GraphQL endpoint.
///
/// # Errors
/// When `HASURA_ENDPOINT` is not set.
pub fn hasura_url() -> Result<String, Failure> {
    env("HASURA_ENDPOINT")
}

/// Keycloak's base URL, without a trailing slash.
///
/// # Errors
/// When `KEYCLOAK_URL` is not set.
pub fn keycloak_url() -> Result<String, Failure> {
    Ok(env("KEYCLOAK_URL")?.trim_end_matches('/').to_string())
}

/// The private S3 endpoint, without a trailing slash.
///
/// # Errors
/// When `AWS_S3_PRIVATE_URI` is not set.
pub fn s3_url() -> Result<String, Failure> {
    Ok(env("AWS_S3_PRIVATE_URI")?.trim_end_matches('/').to_string())
}

/// Where logs such as `step-cli.log` go.
pub fn output_dir() -> PathBuf {
    std::env::var_os("STEP_E2E_OUTPUT_DIR")
        .map_or_else(|| PathBuf::from("/tmp/step-e2e"), PathBuf::from)
}

/// The Keycloak realm windmill creates for an election event.
///
/// # Errors
/// When `SUPER_ADMIN_TENANT_ID` is not set.
pub fn event_realm(election_event_id: &str) -> Result<String, Failure> {
    Ok(format!("tenant-{}-event-{election_event_id}", tenant_id()?))
}

/// A Python exception of class `name`, as Robot reports it.
pub fn named(name: &str, message: impl std::fmt::Display) -> Failure {
    Failure::fail(format!("{name}: {message}"))
}

// ----- Errors -----------------------------------------------------------------------------------

/// A client failure: the kinds `wait_until` retries, and any other.
#[derive(Debug)]
pub enum Error {
    /// The service could not be reached (Python `OSError`).
    Transport(String),
    /// Hasura answered with `errors` (`GraphQLError`).
    GraphQl(Json),
    /// Anything else; not retried.
    Fail(Failure),
}

impl Error {
    fn describe(&self) -> String {
        match self {
            Error::Transport(message) => message.clone(),
            Error::GraphQl(errors) => format!("GraphQLError({})", py::repr_str(&py::dumps(errors))),
            Error::Fail(failure) => failure.message.clone(),
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Transport(message) => Failure::fail(message),
            Error::GraphQl(errors) => named("GraphQLError", py::dumps(&errors)),
            Error::Fail(failure) => failure,
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Self {
        Error::Fail(failure)
    }
}

/// Why a wait ended without its value.
#[derive(Debug)]
pub enum WaitFailure {
    /// `timeout` passed while the probe kept answering "not yet" or a retried error (Python's
    /// `TimeoutError`, as its message says).
    TimedOut(Failure),
    /// A probe failure that is not retried, or the test's own timeout.
    Failed(Failure),
}

impl From<WaitFailure> for Failure {
    fn from(failure: WaitFailure) -> Self {
        match failure {
            WaitFailure::TimedOut(failure) | WaitFailure::Failed(failure) => failure,
        }
    }
}

/// Polls `probe` until it returns a value, retrying transport and GraphQL
/// errors, and says whether it ended by timing out after `timeout` seconds.
///
/// # Errors
/// [`WaitFailure::TimedOut`], or [`WaitFailure::Failed`] for the test's own
/// timeout or a probe failure that is not retried.
pub fn poll_until<T, D: Deadline + ?Sized>(
    ctx: &mut D,
    description: &str,
    mut probe: impl FnMut(&mut D) -> Result<Option<T>, Error>,
    timeout: u64,
    interval: f64,
) -> Result<T, WaitFailure> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut last_error: Option<Error> = None;
    loop {
        match probe(ctx) {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => {}
            Err(Error::Fail(failure)) => return Err(WaitFailure::Failed(failure)),
            Err(error) => last_error = Some(error),
        }
        if Instant::now() >= deadline {
            let detail = last_error.as_ref().map_or_else(String::new, |error| {
                format!(" (last error: {})", error.describe())
            });
            return Err(WaitFailure::TimedOut(named(
                "TimeoutError",
                format!("Timed out after {timeout}s waiting for {description}{detail}"),
            )));
        }
        ctx.check_timeout().map_err(WaitFailure::Failed)?;
        let mut pause = Duration::from_secs_f64(interval);
        if let Some(remaining) = ctx.remaining() {
            pause = pause.min(remaining);
        }
        std::thread::sleep(pause);
        ctx.check_timeout().map_err(WaitFailure::Failed)?;
    }
}

/// Polls `probe` until it returns a value, retrying transport and GraphQL
/// errors, or fails with `TimeoutError` after `timeout` seconds.
///
/// # Errors
/// The timeout, the test's own timeout, or a probe failure that is not retried.
pub fn wait_until<T, D: Deadline + ?Sized>(
    ctx: &mut D,
    description: &str,
    probe: impl FnMut(&mut D) -> Result<Option<T>, Error>,
    timeout: u64,
    interval: f64,
) -> Result<T, Failure> {
    poll_until(ctx, description, probe, timeout, interval).map_err(Failure::from)
}

// ----- HTTP -------------------------------------------------------------------------------------

/// An HTTP answer, error statuses included.
pub struct Response {
    /// The status code.
    pub status: u16,
    /// Header names (lower case) and values.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// The URL requested.
    pub url: String,
}

impl Response {
    /// The body as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body as JSON.
    ///
    /// # Errors
    /// `JSONDecodeError` when it is not JSON.
    pub fn json(&self) -> Result<Json, Failure> {
        py::json_loads_bytes(&self.body)
    }

    /// A header's value.
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A request body.
pub enum Body<'a> {
    /// No body.
    None,
    /// An HTML form.
    Form(&'a [(String, String)]),
    /// JSON.
    Json(&'a Json),
}

/// One cookie jar, no automatic redirects, and error statuses as values.
#[derive(Default)]
pub struct Http {
    cookies: Vec<(String, String, String)>,
    timeout: Option<Duration>,
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(120))
        .build()
});

impl Http {
    /// A fresh session.
    pub fn new() -> Self {
        Self::default()
    }

    /// A fresh session whose requests give up after `timeout`, as `urlopen(timeout=…)`.
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout: Some(timeout),
            ..Self::default()
        }
    }

    /// Sends one request.
    ///
    /// # Errors
    /// `Error::Transport` when the service cannot be reached.
    pub fn request(
        &mut self,
        method: &str,
        url: &str,
        body: Body<'_>,
        headers: &[(&str, &str)],
    ) -> Result<Response, Error> {
        let parsed = url::Url::parse(url)
            .map_err(|error| Error::Transport(format!("ValueError: {error}: {url}")))?;
        let host = parsed.host_str().unwrap_or_default().to_string();
        let mut request = AGENT.request(method, url);
        if let Some(timeout) = self.timeout {
            request = request.timeout(timeout);
        }
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let cookies: Vec<String> = self
            .cookies
            .iter()
            .filter(|(domain, _, _)| *domain == host)
            .map(|(_, name, value)| format!("{name}={value}"))
            .collect();
        if !cookies.is_empty() {
            request = request.set("Cookie", &cookies.join("; "));
        }
        let has = |name: &str| {
            headers
                .iter()
                .any(|(key, _)| key.eq_ignore_ascii_case(name))
        };
        let result = match body {
            Body::None => request.call(),
            Body::Form(form) => {
                let encoded = url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs(form)
                    .finish();
                if !has("Content-Type") {
                    request = request.set("Content-Type", "application/x-www-form-urlencoded");
                }
                request.send_bytes(encoded.as_bytes())
            }
            Body::Json(value) => {
                if !has("Content-Type") {
                    request = request.set("Content-Type", "application/json");
                }
                request.send_bytes(py::dumps(value).as_bytes())
            }
        };
        let response = match result {
            Ok(response) | Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(error)) => {
                return Err(Error::Transport(format!(
                    "URLError: <urlopen error {error}>"
                )));
            }
        };
        for value in response.all("set-cookie") {
            let pair = value.split(';').next().unwrap_or_default();
            if let Some((name, value)) = pair.split_once('=') {
                let name = name.trim().to_string();
                self.cookies
                    .retain(|(domain, known, _)| !(*domain == host && *known == name));
                self.cookies
                    .push((host.clone(), name, value.trim().to_string()));
            }
        }
        let status = response.status();
        let headers = response
            .headers_names()
            .into_iter()
            .filter_map(|name| {
                response
                    .header(&name)
                    .map(|value| (name.to_ascii_lowercase(), value.to_string()))
            })
            .collect();
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(256 << 20)
            .read_to_end(&mut bytes)
            .map_err(|error| Error::Transport(format!("OSError: {error}")))?;
        Ok(Response {
            status,
            headers,
            body: bytes,
            url: url.to_string(),
        })
    }

    /// GET.
    ///
    /// # Errors
    /// See [`Http::request`].
    pub fn get(&mut self, url: &str) -> Result<Response, Error> {
        self.request("GET", url, Body::None, &[])
    }
}

/// A GET in a fresh session.
///
/// # Errors
/// See [`Http::request`].
pub fn http_get(url: &str) -> Result<Response, Error> {
    Http::new().get(url)
}

/// Decodes a JWT payload without verifying it; verification is the server's job.
pub fn jwt_claims(token: &str) -> Json {
    let payload = token.split('.').nth(1).unwrap_or_default();
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Json::Null)
}

// ----- Hasura -----------------------------------------------------------------------------------

/// GraphQL over Hasura, as admin (secret) or with a bearer token.
#[derive(Clone, Default)]
pub struct Hasura {
    token: Option<String>,
    admin_secret: Option<String>,
    role: Option<String>,
}

impl Hasura {
    /// With a bearer token and an optional role.
    pub fn with_token(token: &str, role: Option<&str>) -> Self {
        Self {
            token: Some(token.to_string()),
            admin_secret: None,
            role: role.map(str::to_string),
        }
    }

    /// As admin.
    ///
    /// # Errors
    /// When `HASURA_ADMIN_SECRET` is not set.
    pub fn admin() -> Result<Self, Failure> {
        Ok(Self {
            token: None,
            admin_secret: Some(env("HASURA_ADMIN_SECRET")?),
            role: None,
        })
    }

    /// The whole answer.
    ///
    /// # Errors
    /// When Hasura cannot be reached or answers with a status other than 200.
    pub fn execute(&self, query: &str, variables: Json) -> Result<Json, Error> {
        let mut headers: Vec<(&str, String)> = Vec::new();
        if let Some(secret) = &self.admin_secret {
            headers.push(("x-hasura-admin-secret", secret.clone()));
        }
        if let Some(role) = &self.role {
            headers.push(("x-hasura-role", role.clone()));
        }
        if let Some(token) = &self.token {
            headers.push(("Authorization", format!("Bearer {token}")));
        }
        let headers: Vec<(&str, &str)> = headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let variables = if variables.is_null() {
            json!({})
        } else {
            variables
        };
        let body = json!({"query": query, "variables": variables});
        let response = Http::new().request("POST", &hasura_url()?, Body::Json(&body), &headers)?;
        if response.status != 200 {
            return Err(Error::Fail(Failure::fail(format!(
                "Hasura answered HTTP {}: {}",
                response.status,
                py::head(&response.text(), 500)
            ))));
        }
        Ok(response.json()?)
    }

    /// `data`, failing with `GraphQLError` when Hasura reports errors.
    ///
    /// # Errors
    /// See [`Hasura::execute`]; `Error::GraphQl` for reported errors.
    pub fn query(&self, query: &str, variables: Json) -> Result<Json, Error> {
        let mut result = self.execute(query, variables)?;
        if let Some(errors) = result
            .get("errors")
            .filter(|errors| !crate::libraries::settings::is_falsy(errors))
        {
            return Err(Error::GraphQl(errors.clone()));
        }
        Ok(result
            .get_mut("data")
            .map(Json::take)
            .ok_or_else(|| py::key_error("data"))?)
    }

    /// `query(...)["rows"]` as a list.
    ///
    /// # Errors
    /// See [`Hasura::query`].
    pub fn rows(&self, query: &str, variables: Json) -> Result<Vec<Json>, Error> {
        let data = self.query(query, variables)?;
        Ok(py::at(&data, "rows")?
            .as_array()
            .cloned()
            .unwrap_or_default())
    }
}

// ----- HTML forms -------------------------------------------------------------------------------

/// A form of a page: its id, action and the inputs a browser would submit.
#[derive(Debug, Clone)]
pub struct Form {
    /// The `id` attribute.
    pub id: Option<String>,
    /// The `action` attribute.
    pub action: Option<String>,
    /// Named inputs in document order.
    pub inputs: Vec<(String, String)>,
}

impl Form {
    fn set(&mut self, name: &str, value: String) {
        match self.inputs.iter_mut().find(|(known, _)| known == name) {
            Some(entry) => entry.1 = value,
            None => self.inputs.push((name.to_string(), value)),
        }
    }

    /// Whether an input is named `name`.
    pub fn has(&self, name: &str) -> bool {
        self.inputs.iter().any(|(known, _)| known == name)
    }

    /// Python's `repr` of the form's dict: `{'id': …, 'action': …, 'inputs': {…}}`.
    pub fn repr(&self) -> String {
        let text = |value: &Option<String>| value.as_deref().map_or("None".into(), py::repr_str);
        let inputs: Vec<String> = self
            .inputs
            .iter()
            .map(|(name, value)| format!("{}: {}", py::repr_str(name), py::repr_str(value)))
            .collect();
        format!(
            "{{'id': {}, 'action': {}, 'inputs': {{{}}}}}",
            text(&self.id),
            text(&self.action),
            inputs.join(", ")
        )
    }
}

/// Unescapes HTML character references, as `html.unescape` does for the common ones.
pub fn unescape(text: &str) -> String {
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[a-zA-Z]+);").expect("valid pattern")
    });
    REFERENCE
        .replace_all(text, |captures: &regex::Captures<'_>| {
            let name = &captures[1];
            let decoded =
                if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                } else if let Some(decimal) = name.strip_prefix('#') {
                    decimal
                        .parse::<u32>()
                        .ok()
                        .and_then(char::from_u32)
                        .map(String::from)
                } else {
                    match name {
                        "amp" => Some("&".into()),
                        "lt" => Some("<".into()),
                        "gt" => Some(">".into()),
                        "quot" => Some("\"".into()),
                        "apos" => Some("'".into()),
                        "nbsp" => Some("\u{a0}".into()),
                        _ => None,
                    }
                };
            decoded.unwrap_or_else(|| captures[0].to_string())
        })
        .into_owned()
}

/// Every form with its action and named inputs; plain buttons and unchecked
/// boxes are left out, as browsers never submit them.
pub fn parse_forms(page: &str) -> Vec<Form> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<!--.*?-->|<([a-zA-Z][a-zA-Z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>"#)
            .expect("valid pattern")
    });
    static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([^\s=/>"']+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?"#)
            .expect("valid pattern")
    });
    let mut forms: Vec<Form> = Vec::new();
    for captures in TAG.captures_iter(page) {
        let Some(tag) = captures.get(1) else { continue };
        let tag = tag.as_str().to_ascii_lowercase();
        let mut attributes: Vec<(String, Option<String>)> = Vec::new();
        for attribute in ATTRIBUTE.captures_iter(captures.get(2).map_or("", |m| m.as_str())) {
            let name = attribute[1].to_ascii_lowercase();
            let value = attribute
                .get(2)
                .or_else(|| attribute.get(3))
                .or_else(|| attribute.get(4))
                .map(|m| unescape(m.as_str()));
            // dict(attrs): the last of a repeated attribute wins.
            attributes.retain(|(known, _)| *known != name);
            attributes.push((name, value));
        }
        let get = |name: &str| {
            attributes
                .iter()
                .find(|(known, _)| known == name)
                .and_then(|(_, value)| value.clone())
        };
        let present = |name: &str| attributes.iter().any(|(known, _)| known == name);
        let kind = get("type")
            .filter(|kind| !kind.is_empty())
            .unwrap_or_else(|| {
                if tag == "button" {
                    "submit".into()
                } else {
                    "text".into()
                }
            })
            .to_lowercase();
        if tag == "form" {
            forms.push(Form {
                id: get("id"),
                action: get("action"),
                inputs: Vec::new(),
            });
        } else if (tag == "input" || tag == "button") && !forms.is_empty() {
            let Some(name) = get("name").filter(|name| !name.is_empty()) else {
                continue;
            };
            if kind == "button" || (tag == "button" && kind != "submit") {
                continue;
            }
            if (kind == "checkbox" || kind == "radio") && !present("checked") {
                continue;
            }
            let value = get("value").unwrap_or_default();
            if let Some(form) = forms.last_mut() {
                form.set(&name, value);
            }
        }
    }
    forms
}

// ----- Keycloak ---------------------------------------------------------------------------------

/// A failed password grant: `PasswordGrantError`.
pub struct PasswordGrantError {
    /// The OAuth error code.
    pub code: Json,
    /// Its description.
    pub description: Json,
    /// The message.
    pub message: String,
}

impl From<PasswordGrantError> for Failure {
    fn from(error: PasswordGrantError) -> Self {
        named("PasswordGrantError", error.message)
    }
}

/// Keycloak's OIDC endpoints and its admin REST API (master realm admin).
#[derive(Default)]
pub struct Keycloak {
    admin_token: Option<String>,
    admin_expiry: Option<Instant>,
}

/// Exit code, output and the trustees step-cli reported, from one run.
type RunOutcome = (i32, String, Vec<(String, bool)>);

/// A login that did not finish.
pub fn login_error(message: impl std::fmt::Display) -> Failure {
    named("LoginError", message)
}

fn token_urlsafe(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buffer);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

impl Keycloak {
    /// A client with no admin token yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A realm's token endpoint.
    ///
    /// # Errors
    /// When `KEYCLOAK_URL` is not set.
    pub fn token_url(realm: &str) -> Result<String, Failure> {
        Ok(format!(
            "{}/realms/{realm}/protocol/openid-connect/token",
            keycloak_url()?
        ))
    }

    /// The resource-owner password grant.
    ///
    /// # Errors
    /// `Err(Ok(..))` for a refused grant, `Err(Err(..))` for anything else.
    #[allow(
        clippy::result_large_err,
        reason = "a refused grant carries Keycloak's answer; it is rare and short-lived"
    )]
    pub fn password_grant(
        realm: &str,
        client_id: &str,
        username: &str,
        password: &str,
        client_secret: Option<&str>,
    ) -> Result<Json, Result<PasswordGrantError, Error>> {
        let mut form: Vec<(String, String)> = vec![
            ("grant_type".into(), "password".into()),
            ("client_id".into(), client_id.into()),
            ("username".into(), username.into()),
            ("password".into(), password.into()),
            ("scope".into(), "openid".into()),
        ];
        if let Some(secret) = client_secret.filter(|secret| !secret.is_empty()) {
            form.push(("client_secret".into(), secret.into()));
        }
        let url = Self::token_url(realm).map_err(|failure| Err(Error::Fail(failure)))?;
        let response = Http::new()
            .request("POST", &url, Body::Form(&form), &[])
            .map_err(Err)?;
        let body = response
            .json()
            .map_err(|failure| Err(Error::Fail(failure)))?;
        if response.status != 200 {
            let code = body.get("error").cloned().unwrap_or(Json::Null);
            let description = body.get("error_description").cloned().unwrap_or(Json::Null);
            let message = format!(
                "{client_id} password grant for {username}: {} ({})",
                py::str(&code),
                py::str(&description)
            );
            return Err(Ok(PasswordGrantError {
                code,
                description,
                message,
            }));
        }
        Ok(body)
    }

    /// A password grant whose refusal is a plain failure.
    ///
    /// # Errors
    /// Any refusal or transport failure.
    pub fn grant(
        realm: &str,
        client_id: &str,
        username: &str,
        password: &str,
        client_secret: Option<&str>,
    ) -> Result<Json, Error> {
        Self::password_grant(realm, client_id, username, password, client_secret).map_err(|error| {
            match error {
                Ok(refused) => Error::Fail(refused.into()),
                Err(error) => error,
            }
        })
    }

    /// The master realm administrator's token, renewed before it expires.
    ///
    /// # Errors
    /// When the grant fails.
    pub fn admin_token(&mut self) -> Result<String, Error> {
        if let (Some(token), Some(expiry)) = (&self.admin_token, self.admin_expiry) {
            if Instant::now() < expiry {
                return Ok(token.clone());
            }
        }
        let body = Self::grant(
            "master",
            "admin-cli",
            &env("KEYCLOAK_ADMIN")?,
            &env("KEYCLOAK_ADMIN_PASSWORD")?,
            None,
        )?;
        let token = py::str(py::at(&body, "access_token")?);
        let lifetime = py::at(&body, "expires_in")?.as_f64().unwrap_or(60.0);
        self.admin_token = Some(token.clone());
        self.admin_expiry =
            Some(Instant::now() + Duration::from_secs_f64((lifetime - 10.0).max(0.0)));
        Ok(token)
    }

    /// One admin REST call; `expect` lists the accepted statuses.
    ///
    /// # Errors
    /// Another status, or a transport failure.
    pub fn admin(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Json>,
        expect: &[u16],
    ) -> Result<Json, Error> {
        let token = self.admin_token()?;
        let url = format!("{}/admin/realms/{path}", keycloak_url()?);
        let authorization = format!("Bearer {token}");
        let body = body.map_or(Body::None, Body::Json);
        let response =
            Http::new().request(method, &url, body, &[("Authorization", &authorization)])?;
        if !expect.contains(&response.status) {
            return Err(Error::Fail(Failure::fail(format!(
                "Keycloak admin {method} {path}: HTTP {} {}",
                response.status,
                py::head(&response.text(), 300)
            ))));
        }
        if response.body.is_empty() {
            Ok(Json::Null)
        } else {
            Ok(response.json()?)
        }
    }

    /// The only user `username` of `realm`.
    ///
    /// # Errors
    /// When there is not exactly one.
    pub fn user(&mut self, realm: &str, username: &str) -> Result<Json, Error> {
        let quoted: String = url::form_urlencoded::byte_serialize(username.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let users = self.admin(
            "GET",
            &format!("{realm}/users?exact=true&username={quoted}"),
            None,
            &[200],
        )?;
        let users = users.as_array().cloned().unwrap_or_default();
        if users.len() != 1 {
            return Err(Error::Fail(Failure::fail(format!(
                "Expected one {username} in {realm}, found {}",
                users.len()
            ))));
        }
        Ok(users.into_iter().next().unwrap_or(Json::Null))
    }

    /// Authorization-code login with PKCE, submitting the realm's own HTML forms.
    ///
    /// # Errors
    /// `LoginError` when a page is not what a login expects.
    #[allow(clippy::too_many_lines)]
    pub fn browser_login(
        realm: &str,
        client_id: &str,
        redirect_uri: &str,
        username: &str,
        password: &str,
        otp: Option<&str>,
    ) -> Result<Json, Error> {
        static FEEDBACK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"kc-feedback-text">([^<]+)<|alert-error[^>]*>\s*([^<]+)<"#)
                .expect("valid pattern")
        });
        let base = keycloak_url()?;
        let mut session = Http::new();
        let verifier = token_urlsafe(48);
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()));
        let (state, nonce) = (token_urlsafe(16), token_urlsafe(16));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("client_id", client_id),
                ("redirect_uri", redirect_uri),
                ("response_type", "code"),
                ("response_mode", "fragment"),
                ("scope", "openid"),
                ("state", &state),
                ("nonce", &nonce),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
            ])
            .finish();
        let mut response = session.get(&format!(
            "{base}/realms/{realm}/protocol/openid-connect/auth?{query}"
        ))?;
        let endpoint =
            url::Url::parse(&base).map_err(|error| Error::Fail(py::value_error(error)))?;
        for _ in 0..4 {
            if response.status == 302 || response.status == 303 {
                break;
            }
            if response.status != 200 {
                return Err(login_error(format!(
                    "Login page for {username} answered HTTP {}",
                    response.status
                ))
                .into());
            }
            let page = response.text();
            let forms = parse_forms(&page);
            let (mut form, login) = match forms
                .iter()
                .find(|form| form.id.as_deref() == Some("kc-form-login"))
            {
                Some(login) => (login.clone(), true),
                None => match (forms.iter().find(|form| form.has("code")), otp) {
                    (Some(form), Some(_)) => (form.clone(), false),
                    _ => {
                        let detail = match FEEDBACK.captures(&page) {
                            Some(captures) => {
                                let group = |index| {
                                    captures
                                        .get(index)
                                        .map_or("None".to_string(), |m: regex::Match<'_>| {
                                            py::repr_str(m.as_str())
                                        })
                                };
                                format!("({}, {})", group(1), group(2))
                            }
                            None => format!(
                                "[{}]",
                                forms.iter().map(Form::repr).collect::<Vec<_>>().join(", ")
                            ),
                        };
                        return Err(login_error(format!(
                            "Unexpected login page for {username}: {detail}"
                        ))
                        .into());
                    }
                },
            };
            if login {
                form.set("username", username.into());
                form.set("password", password.into());
            } else if let Some(otp) = otp {
                for (index, digit) in otp.chars().enumerate() {
                    form.set(&format!("otp{}", index + 1), digit.to_string());
                }
                form.set("code", otp.into());
            }
            let action = unescape(form.action.as_deref().unwrap_or_default());
            let target = url::Url::parse(&response.url)
                .and_then(|page| page.join(&action))
                .map_err(|error| Error::Fail(py::value_error(error)))?;
            // The advertised browser hostname may be localhost outside Compose: keep
            // form posts and their session cookies on the reachable endpoint.
            let mut target = target;
            let _ = target.set_scheme(endpoint.scheme());
            let _ = target.set_host(endpoint.host_str());
            let _ = target.set_port(endpoint.port());
            response = session.request("POST", target.as_str(), Body::Form(&form.inputs), &[])?;
        }
        let location = response.header("location").unwrap_or_default().to_string();
        let prefix = redirect_uri.split('?').next().unwrap_or_default();
        if !location.starts_with(prefix) {
            return Err(login_error(format!(
                "Login for {username} did not return to the client: {} {}",
                response.status,
                py::head(&location, 200)
            ))
            .into());
        }
        let fragment = location
            .split_once('#')
            .map_or("", |(_, fragment)| fragment);
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(fragment.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        let values = |key: &str| {
            pairs
                .iter()
                .filter(|(name, _)| name == key)
                .map(|(_, value)| value.clone())
                .collect::<Vec<_>>()
        };
        let code = values("code");
        if values("state") != [state] || code.is_empty() {
            return Err(login_error(format!(
                "OAuth callback for {username} lacks the code or state"
            ))
            .into());
        }
        let form: Vec<(String, String)> = vec![
            ("grant_type".into(), "authorization_code".into()),
            ("code".into(), code[0].clone()),
            ("client_id".into(), client_id.into()),
            ("redirect_uri".into(), redirect_uri.into()),
            ("code_verifier".into(), verifier),
        ];
        let token = session.request("POST", &Self::token_url(realm)?, Body::Form(&form), &[])?;
        let body = token.json()?;
        if token.status != 200 || body.get("access_token").is_none() {
            return Err(login_error(format!(
                "Token exchange for {username} failed: {}",
                py::repr(&body)
            ))
            .into());
        }
        let id_token = body.get("id_token").map(py::str).unwrap_or_default();
        if jwt_claims(&id_token).get("nonce") != Some(&json!(nonce)) {
            return Err(login_error("OIDC nonce mismatch").into());
        }
        Ok(body)
    }
}

// ----- step-cli ---------------------------------------------------------------------------------

const NO_SPACE: &str = "No space left on device";

/// A step-cli failure.
pub fn step_cli_error(message: impl std::fmt::Display) -> Failure {
    named("StepCliError", message)
}

/// step-cli in a private directory: it keeps its session beside the path it
/// was started from, so each session runs a hard link of the one binary.
/// How long one step-cli command may run.
const STEP_CLI_TIMEOUT: Duration = Duration::from_secs(900);

pub struct StepCli {
    /// The session's directory.
    pub directory: PathBuf,
    /// The linked binary.
    pub binary: PathBuf,
    log: PathBuf,
}

impl StepCli {
    /// A session of `$STEP_E2E_BIN_DIR/step-cli`.
    ///
    /// # Errors
    /// When the directory or link cannot be made.
    pub fn new() -> Result<Self, Failure> {
        let source = process::in_bin_dir("step-cli")
            .unwrap_or_else(|| PathBuf::from("/opt/step-e2e/bin/step-cli"));
        let directory = scratch::private_directory("step-cli-")
            .map_err(|error| space_or(&error, error.to_string()))?;
        match scratch::link_executable(&source, &directory) {
            Ok(binary) => Ok(Self {
                directory,
                binary,
                log: output_dir().join("step-cli.log"),
            }),
            Err(error) => {
                scratch::remove(Some(&directory));
                Err(space_or(&error, format!("{}: {}", error, source.display())))
            }
        }
    }

    /// Removes the session.
    pub fn close(&self) {
        scratch::remove(Some(&self.directory));
    }

    /// Runs a command; legacy commands report failures only as `Error!` lines.
    /// The output is redacted before it is logged or returned.
    ///
    /// # Errors
    /// A failed command when `check`, a timeout, or a full disk.
    pub fn run<D: Deadline + ?Sized>(
        &self,
        ctx: &mut D,
        args: &[String],
        check: bool,
    ) -> Result<(i32, String), Failure> {
        self.run_within(ctx, args, check, STEP_CLI_TIMEOUT)
    }

    /// [`StepCli::run`] with another limit than its fifteen minutes.
    ///
    /// # Errors
    /// See [`StepCli::run`].
    pub fn run_within<D: Deadline + ?Sized>(
        &self,
        ctx: &mut D,
        args: &[String],
        check: bool,
        timeout: Duration,
    ) -> Result<(i32, String), Failure> {
        let (code, output, _) = self.run_inner(ctx, args, check, None, timeout)?;
        Ok((code, output))
    }

    /// `run("step", ...)`'s output.
    ///
    /// # Errors
    /// See [`StepCli::run`].
    pub fn step<D: Deadline + ?Sized>(
        &self,
        ctx: &mut D,
        args: &[&str],
    ) -> Result<String, Failure> {
        let mut all = vec!["step".to_string()];
        all.extend(args.iter().map(|arg| (*arg).to_string()));
        Ok(self.run(ctx, &all, true)?.1)
    }

    /// Lists trustees and matches the expected name/key pairs without exposing raw output.
    ///
    /// # Errors
    /// See [`StepCli::run`].
    pub fn trustee_matches<D: Deadline + ?Sized>(
        &self,
        ctx: &mut D,
        expected: &[(String, String)],
    ) -> Result<Vec<(String, bool)>, Failure> {
        let args = vec!["step".to_string(), "list-trustees".to_string()];
        Ok(self
            .run_inner(ctx, &args, true, Some(expected), STEP_CLI_TIMEOUT)?
            .2)
    }

    fn run_inner<D: Deadline + ?Sized>(
        &self,
        ctx: &mut D,
        args: &[String],
        check: bool,
        expected_trustees: Option<&[(String, String)]>,
        timeout: Duration,
    ) -> Result<RunOutcome, Failure> {
        static ANSI: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[a-zA-Z]").expect("valid pattern"));
        static ERROR_LINE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?m)^Error!").expect("valid pattern"));
        static TRUSTEE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?m)^Trustee: name=(.+?) public_key=(\S+)[ \t\r\f\v]*$")
                .expect("valid pattern")
        });
        let started = Instant::now();
        let home = self.directory.to_string_lossy().into_owned();
        let finished = process::run_merged(
            &*ctx,
            &self.binary,
            args,
            timeout,
            &[("NO_COLOR", "1"), ("HOME", home.as_str())],
        );
        let finished = match finished {
            Ok(finished) => finished,
            Err(NotFinished::TimedOut(_)) => {
                ctx.check_timeout()?;
                return Err(named(
                    "TimeoutExpired",
                    process::timeout_expired(
                        &process::command_line(&self.binary, args),
                        timeout.as_secs(),
                    ),
                ));
            }
            Err(NotFinished::Spawn(error)) => return Err(named("OSError", error)),
        };
        let plain = ANSI.replace_all(&finished.stdout, "").into_owned();
        let output = diagnostics::redact(&plain);
        let printable: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                if index > 0
                    && matches!(
                        args[index - 1].as_str(),
                        "--keycloak-password" | "--keycloak-client-secret"
                    )
                {
                    "<redacted>".to_string()
                } else {
                    diagnostics::redact(arg).chars().take(200).collect()
                }
            })
            .collect();
        if let Some(parent) = self.log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
        {
            use std::io::Write;
            let _ = write!(
                log,
                "$ step-cli {}  # exit {}, {:.1}s\n{output}\n",
                printable.join(" "),
                finished.code,
                started.elapsed().as_secs_f64()
            );
        }
        let failed = finished.code != 0 || ERROR_LINE.is_match(&output);
        let first_two = py::repr(&json!(args.iter().take(2).collect::<Vec<_>>()))
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let first_two = if args.len() == 1 {
            format!("({first_two},)")
        } else {
            format!("({first_two})")
        };
        if failed && output.contains(NO_SPACE) {
            return Err(step_cli_error(format!(
                "step-cli {first_two} found no space left on the device: {}",
                scratch::space_report()
            )));
        }
        if check && failed {
            return Err(step_cli_error(format!(
                "step-cli {first_two} failed (exit {}):\n{}",
                finished.code,
                diagnostics::summary(&output)
            )));
        }
        let mut matches: Vec<(String, bool)> = Vec::new();
        if let Some(expected) = expected_trustees {
            for captures in TRUSTEE.captures_iter(&plain) {
                let (name, key) = (&captures[1], &captures[2]);
                if let Some((_, wanted)) = expected.iter().find(|(known, _)| known == name) {
                    if matches.iter().any(|(known, _)| known == name) {
                        return Err(step_cli_error("The trustee list contains a duplicate name"));
                    }
                    matches.push((name.to_string(), key == wanted));
                }
            }
        }
        Ok((finished.code, output, matches))
    }

    /// The ID printed on step-cli's final `Success! ... ID <uuid>` line.
    ///
    /// # Errors
    /// When the output has no UUID.
    pub fn last_id(output: &str) -> Result<String, Failure> {
        static UUID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
                .expect("valid pattern")
        });
        UUID.find_iter(output)
            .last()
            .map(|found| found.as_str().to_string())
            .ok_or_else(|| {
                step_cli_error(format!(
                    "No ID in step-cli output:\n{}",
                    diagnostics::summary(output)
                ))
            })
    }
}

fn space_or(error: &std::io::Error, message: String) -> Failure {
    if error.raw_os_error() == Some(28) {
        step_cli_error(format!(
            "No space for a step-cli session: {}",
            scratch::space_report()
        ))
    } else {
        named("OSError", message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review round 7: only a wait that ran out of time says so; a probe failure that merely
    /// reads like one is no timeout.
    #[test]
    fn only_running_out_of_time_is_a_timeout() {
        use crate::libraries::process::Unbounded;
        let transport = || Err::<Option<()>, Error>(Error::Transport("OSError: refused".into()));
        let waited = poll_until(&mut Unbounded, "a service", |_| transport(), 0, 0.0);
        let Err(WaitFailure::TimedOut(failure)) = waited else {
            panic!("a retried error until the timeout is a timeout: {waited:?}");
        };
        assert_eq!(
            failure.message,
            "TimeoutError: Timed out after 0s waiting for a service (last error: OSError: refused)"
        );
        let lookalike = named("TimeoutError", "a socket read timed out");
        let waited = poll_until(
            &mut Unbounded,
            "a service",
            |_| Err::<Option<()>, Error>(Error::Fail(lookalike.clone())),
            5,
            0.0,
        );
        assert!(
            matches!(&waited, Err(WaitFailure::Failed(failure)) if failure.message == lookalike.message),
            "{waited:?}"
        );
    }

    #[test]
    fn forms_keep_what_a_browser_submits() {
        let page = r#"<form id="kc-form-login" action="/login?a=1&amp;b=2" method="post">
            <input type="hidden" name="token" value="t&amp;1">
            <input name="username"><input type="checkbox" name="remember">
            <input type="checkbox" name="kept" checked value="on">
            <button type="button" name="plain">x</button><button name="login" value="yes">Go</button>
            </form><form><input name="code"></form>"#;
        let forms = parse_forms(page);
        assert_eq!(forms.len(), 2);
        assert_eq!(forms[0].id.as_deref(), Some("kc-form-login"));
        assert_eq!(forms[0].action.as_deref(), Some("/login?a=1&b=2"));
        let names: Vec<_> = forms[0]
            .inputs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        assert_eq!(names, ["token=t&1", "username=", "kept=on", "login=yes"]);
        assert!(forms[1].has("code"));
    }

    #[test]
    fn last_id_takes_the_final_uuid() {
        let output = "a 11111111-1111-1111-1111-111111111111\nSuccess! ID 22222222-2222-2222-2222-222222222222";
        assert_eq!(
            StepCli::last_id(output).ok().as_deref(),
            Some("22222222-2222-2222-2222-222222222222")
        );
    }

    // Ported from ScratchTests in scripts/e2e/test_robot.py: step-cli sessions. Each
    // runs in a child process with a lane's environment (see step_cli_lane).

    use crate::exec::Ctx;
    use crate::library::{Args, KwResult};
    use crate::output::Status;
    use crate::test_support::{fragments_left, run_keyword, step_cli_lane, SYNTHETIC_JWT};
    use crate::value::Value;
    use std::ffi::OsStr;

    fn lane_directory() -> PathBuf {
        PathBuf::from(std::env::var_os("STEP_E2E_BIN_DIR").expect("bin")).join("..")
    }

    fn write_script(script: &str) {
        use std::os::unix::fs::PermissionsExt;
        let binary = lane_directory().join("bin").join("step-cli");
        std::fs::write(&binary, script).expect("script");
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }

    fn passes(body: crate::library::KwFn) {
        let (status, message) = run_keyword(body);
        assert_eq!(status, Status::Pass, "{message}");
    }

    const TRUSTEE_SECRETS: [&str; 2] = ["first-test-name", "second-test-name"];

    #[test]
    fn trustee_names_that_match_secrets_still_identify_the_correct_keys() {
        let env = [
            ("TRUSTEE1_PASSWORD", OsStr::new(TRUSTEE_SECRETS[0])),
            ("TRUSTEE2_PASSWORD", OsStr::new(TRUSTEE_SECRETS[1])),
        ];
        let test = "trustee_names_that_match_secrets_still_identify_the_correct_keys";
        if step_cli_lane(module_path!(), test, &env).is_none() {
            return;
        }
        write_script(
            "#!/bin/sh\n\
             echo 'Trustee: name=first-test-name public_key=first-key'\n\
             echo 'Trustee: name=second-test-name public_key=second-key'\n\
             echo 'Success! Listed trustees, count: 2'\n",
        );
        fn body(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
            let cli = StepCli::new()?;
            let pairs = |keys: [&str; 2]| -> Vec<(String, String)> {
                TRUSTEE_SECRETS
                    .iter()
                    .zip(keys)
                    .map(|(name, key)| ((*name).to_string(), key.to_string()))
                    .collect()
            };
            let all = |matched: bool| -> Vec<(String, bool)> {
                TRUSTEE_SECRETS
                    .iter()
                    .map(|name| ((*name).to_string(), matched))
                    .collect()
            };
            let expected = pairs(["first-key", "second-key"]);
            assert_eq!(cli.trustee_matches(ctx, &expected)?, all(true));
            let swapped = pairs(["second-key", "first-key"]);
            assert_eq!(cli.trustee_matches(ctx, &swapped)?, all(false));
            let unknown = [("unknown".to_string(), "first-key".to_string())];
            assert!(cli.trustee_matches(ctx, &unknown)?.is_empty());
            let output = cli.step(ctx, &["list-trustees"])?;
            let log = std::fs::read_to_string(output_dir().join("step-cli.log")).expect("log");
            cli.close();
            for secret in TRUSTEE_SECRETS {
                assert!(!output.contains(secret), "{output}");
                assert!(!log.contains(secret), "{log}");
            }
            Ok(Value::None)
        }
        passes(body);
    }

    const CLIENT_SECRET: &str = "SyntheticCliSecret42";

    #[test]
    fn the_step_cli_log_and_failure_hold_no_token_or_credential() {
        let env = [("ROBOT_PROBE_CLIENT_SECRET", OsStr::new(CLIENT_SECRET))];
        let test = "the_step_cli_log_and_failure_hold_no_token_or_credential";
        if step_cli_lane(module_path!(), test, &env).is_none() {
            return;
        }
        let printed = format!(
            "Error! request failed\nAuthorization: Bearer {}\ntoken {SYNTHETIC_JWT}\n\
             {{\"access_token\": \"opaque-probe-value\", \"token_type\": \"Bearer\"}}\n\
             x-hasura-admin-secret: probe-header-value\n\
             Cookie: KEYCLOAK_SESSION=probe-session-value\nclient secret {CLIENT_SECRET}\n",
            "k".repeat(40)
        );
        write_script(&format!(
            "#!/bin/sh\ncat <<'PRINTED'\n{printed}PRINTED\nexit 1\n"
        ));
        fn body(ctx: &mut Ctx<'_>, _: &Args) -> KwResult {
            let cli = StepCli::new()?;
            let args = ["step", "probe", "--auth-token", SYNTHETIC_JWT].map(String::from);
            let (_, output) = cli.run(ctx, &args, false)?;
            let failure = cli
                .run(ctx, &["step", "probe"].map(String::from), true)
                .expect_err("a failed command");
            cli.close();
            let results = output_dir();
            let log = std::fs::read_to_string(results.join("step-cli.log")).expect("log");
            let k = "k".repeat(20);
            for text in [&log, &output, &failure.message] {
                for fragment in [
                    CLIENT_SECRET,
                    "opaque-probe-value",
                    "probe-header-value",
                    "probe-session-value",
                    k.as_str(),
                ] {
                    assert!(!text.contains(fragment), "{fragment} in {text}");
                }
                for segment in SYNTHETIC_JWT.split('.') {
                    assert_eq!(fragments_left(text, segment), Vec::<String>::new());
                }
            }
            assert!(log.contains("Error! request failed"));
            let secrets = crate::tools::scan_artifacts::Secrets::from([(
                CLIENT_SECRET.to_string(),
                "ROBOT_PROBE_CLIENT_SECRET".to_string(),
            )]);
            let found = crate::tools::scan_artifacts::findings(
                &results,
                &secrets,
                &std::collections::BTreeSet::new(),
            );
            assert!(found.is_empty(), "{found:?}");
            Ok(Value::None)
        }
        passes(body);
    }

    #[test]
    fn a_session_is_removed_even_when_its_case_fails() {
        let test = "a_session_is_removed_even_when_its_case_fails";
        let Some(directory) = step_cli_lane(module_path!(), test, &[]) else {
            return;
        };
        let cli = StepCli::new().expect("session");
        /// A case that fails after taking a session, which a guard closes.
        fn failing_case(cli: &StepCli) -> Result<(), &'static str> {
            let _close = Close(cli);
            Err("the case failed")
        }
        let failed = failing_case(&cli);
        assert_eq!(failed, Err("the case failed"));
        assert!(!cli.directory.exists());
        assert!(directory.join("bin").join("step-cli").exists());
    }

    /// Closes a session however the case ends, as the libraries' teardowns do.
    struct Close<'a>(&'a StepCli);

    impl Drop for Close<'_> {
        fn drop(&mut self) {
            self.0.close();
        }
    }

    #[test]
    fn a_full_disk_is_named_as_such() {
        let test = "a_full_disk_is_named_as_such";
        if step_cli_lane(module_path!(), test, &[]).is_none() {
            return;
        }
        let failure = space_or(
            &std::io::Error::from_raw_os_error(28),
            "No space left".into(),
        );
        let pattern = Regex::new(r"No space for a step-cli session: .* MiB free").expect("pattern");
        assert!(pattern.is_match(&failure.message), "{}", failure.message);
        assert!(
            failure.message.starts_with("StepCliError: "),
            "{}",
            failure.message
        );
    }
}
