// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Credentials and region for AWS: from the environment, the token of a pod, the container or the machine, in the order
//! in which the libraries of AWS look for them.

use ironkeep::{ik_core::App, ik_crypto::Secret};
use reqwest::RequestBuilder;
use sequent_common::{
    moment::date,
    remote::{Answer, exchange},
};
use serde::Deserialize;
use std::{path::Path, time::Duration};
use tokio::sync::Mutex;
use url::{Host, Url};

/// Seconds before their end from which credentials are fetched again.
const MARGIN: i64 = 300;
/// The services next to this server answer at once or not at all.
const TIMEOUT: Duration = Duration::from_secs(2);
const LARGEST: usize = 64 << 10;
/// Bytes of a file with a token.
const LARGEST_FILE: u64 = 64 << 10;
/// What containers and machines ask.
const CONTAINER: &str = "http://169.254.170.2";
const MACHINE: &str = "http://169.254.169.254";

static KNOWN: Mutex<Option<Credentials>> = Mutex::const_new(None);
static REGION: Mutex<Option<String>> = Mutex::const_new(None);

#[derive(Clone, Debug)]
pub struct Credentials {
    pub access_key: String,
    pub secret_key: Secret,
    pub session: Option<Secret>,
    /// Second since 1970. None if they stay.
    pub until: Option<i64>,
}

/// Nobody has credentials for this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("there are no credentials for AWS")]
pub struct NoCredentials;

impl Credentials {
    /// Those of this server, kept until shortly before their end.
    pub async fn find(
        app: &App,
        environment: impl Fn(&str) -> Option<String> + Send + Sync,
    ) -> Result<Self, NoCredentials> {
        let now = app.clock.now();
        let mut known = KNOWN.lock().await;
        if let Some(credentials) = known.as_ref().filter(|known| known.until.is_none_or(|until| now < until - MARGIN)) {
            return Ok(credentials.clone());
        }
        let found = search(app, &environment).await.ok_or(NoCredentials)?;
        *known = Some(found.clone());
        Ok(found)
    }

    fn from_environment(environment: impl Fn(&str) -> Option<String>) -> Option<Self> {
        Some(Self {
            access_key: environment("AWS_ACCESS_KEY_ID")?.trim().to_owned(),
            secret_key: Secret::new(environment("AWS_SECRET_ACCESS_KEY")?.trim()),
            session: environment("AWS_SESSION_TOKEN").map(|token| Secret::new(token.trim())),
            until: None,
        })
    }
}

async fn search(app: &App, environment: &(impl Fn(&str) -> Option<String> + Sync)) -> Option<Credentials> {
    if let Some(credentials) = Credentials::from_environment(environment) {
        return Some(credentials);
    }
    if let Some(credentials) = of_web_identity(app, environment).await {
        return Some(credentials);
    }
    if let Some(credentials) = of_container(app, environment).await {
        return Some(credentials);
    }
    if environment("AWS_EC2_METADATA_DISABLED").is_some_and(|value| value.eq_ignore_ascii_case("true")) {
        return None;
    }
    of_machine(app).await
}

/// The region of this server.
pub async fn region(app: &App, environment: impl Fn(&str) -> Option<String>) -> Option<String> {
    let given = environment("AWS_REGION").or_else(|| environment("AWS_DEFAULT_REGION"));
    let region = match given {
        Some(region) => region.trim().to_owned(),
        None => {
            let mut known = REGION.lock().await;
            if known.is_none() {
                *known = region_of_machine(app).await;
            }
            known.clone()?
        }
    };
    // It becomes part of the name of a server.
    let is_region = !region.is_empty() && region.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    is_region.then_some(region)
}

/// A pod has a file with a token that AWS takes for the credentials of a role.
async fn of_web_identity(app: &App, environment: &(impl Fn(&str) -> Option<String> + Sync)) -> Option<Credentials> {
    let (role, file) = (environment("AWS_ROLE_ARN")?, environment("AWS_WEB_IDENTITY_TOKEN_FILE")?);
    let token = read_file(&file).await?;
    let name = environment("AWS_ROLE_SESSION_NAME").unwrap_or_else(|| "ironkeep".to_owned());
    let region = region(app, environment).await;
    let host = region
        .map_or_else(|| "sts.amazonaws.com".to_owned(), |region| format!("sts.{region}.{}", super::domain(&region)));
    let form = [
        ("Action", "AssumeRoleWithWebIdentity"),
        ("Version", "2011-06-15"),
        ("RoleArn", role.trim()),
        ("RoleSessionName", name.trim()),
        ("WebIdentityToken", token.expose()),
    ];
    let request = app
        .http
        .post(format!("https://{host}/"))
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish());
    let answer = exchange(request, LARGEST).await.ok()?;
    if !answer.is_good() {
        tracing::warn!(status = answer.status, "AWS does not give credentials for the token of this server");
        return None;
    }
    answer.json::<AssumedRole>()?.response.result.credentials.into_credentials()
}

async fn of_container(app: &App, environment: &(impl Fn(&str) -> Option<String> + Sync)) -> Option<Credentials> {
    let url = match environment("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI") {
        Some(path) => Url::parse(&format!("{CONTAINER}/{}", path.trim().trim_start_matches('/'))).ok()?,
        None => Url::parse(environment("AWS_CONTAINER_CREDENTIALS_FULL_URI")?.trim()).ok()?,
    };
    if !is_near(&url) {
        tracing::warn!("The address for the credentials of this container is not one of a container");
        return None;
    }
    let token = match environment("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE") {
        Some(file) => Some(read_file(&file).await?),
        None => environment("AWS_CONTAINER_AUTHORIZATION_TOKEN").map(Secret::new),
    };
    let request = app.http.get(url);
    let request = match &token {
        Some(token) => request.header("authorization", token.expose()),
        None => request,
    };
    ask(request).await?.json::<Found>()?.into_credentials()
}

/// Without encryption, credentials come only from the addresses next to this server.
fn is_near(url: &Url) -> bool {
    match (url.scheme(), url.host()) {
        ("https", Some(_)) => true,
        ("http", Some(Host::Ipv4(ip))) => ip.is_loopback() || matches!(ip.octets(), [169, 254, 170, 2 | 23]),
        ("http", Some(Host::Ipv6(ip))) => ip.is_loopback() || ip.segments() == [0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x23],
        ("http", Some(Host::Domain(name))) => name == "localhost",
        _ => false,
    }
}

/// The role of a machine, by version 2 of its service only: it asks for a token first.
async fn of_machine(app: &App) -> Option<Credentials> {
    let token = machine_token(app).await?;
    let list = format!("{MACHINE}/latest/meta-data/iam/security-credentials/");
    let get = |url: &str| app.http.get(url).header("x-aws-ec2-metadata-token", token.expose());
    let roles = String::from_utf8(ask(get(&list)).await?.body).ok()?;
    let role = roles.lines().next().map(str::trim).filter(|role| is_role(role))?;
    ask(get(&format!("{list}{role}"))).await?.json::<Found>()?.into_credentials()
}

async fn region_of_machine(app: &App) -> Option<String> {
    let token = machine_token(app).await?;
    let request = app.http.get(format!("{MACHINE}/latest/meta-data/placement/region"));
    let answer = ask(request.header("x-aws-ec2-metadata-token", token.expose())).await?;
    String::from_utf8(answer.body).ok().map(|region| region.trim().to_owned())
}

async fn machine_token(app: &App) -> Option<Secret> {
    let request = app.http.put(format!("{MACHINE}/latest/api/token"));
    let answer = ask(request.header("x-aws-ec2-metadata-token-ttl-seconds", "300")).await?;
    String::from_utf8(answer.body).ok().map(Secret::new)
}

fn is_role(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+=,.@-_".contains(&byte))
}

async fn ask(request: RequestBuilder) -> Option<Answer> {
    exchange(request.timeout(TIMEOUT), LARGEST).await.ok().filter(Answer::is_good)
}

async fn read_file(path: &str) -> Option<Secret> {
    let path = Path::new(path.trim());
    let size = tokio::fs::metadata(path).await.ok()?.len();
    if size > LARGEST_FILE {
        return None;
    }
    tokio::fs::read_to_string(path).await.ok().map(|text| Secret::new(text.trim()))
}

/// Credentials as containers and machines answer them.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Found {
    access_key_id: String,
    secret_access_key: String,
    #[serde(alias = "SessionToken")]
    token: Option<String>,
    expiration: Option<Moment>,
}

/// A text, or seconds since 1970, which may have a fraction.
#[derive(Deserialize)]
#[serde(untagged)]
enum Moment {
    Text(String),
    Seconds(f64),
}

#[derive(Deserialize)]
struct AssumedRole {
    #[serde(rename = "AssumeRoleWithWebIdentityResponse")]
    response: RoleResponse,
}

#[derive(Deserialize)]
struct RoleResponse {
    #[serde(rename = "AssumeRoleWithWebIdentityResult")]
    result: RoleResult,
}

#[derive(Deserialize)]
struct RoleResult {
    #[serde(rename = "Credentials")]
    credentials: Found,
}

impl Found {
    fn into_credentials(self) -> Option<Credentials> {
        let until = match self.expiration {
            None => None,
            Some(Moment::Text(text)) => Some(seconds(&text)?),
            #[allow(clippy::cast_possible_truncation, reason = "a second of a date that people see")]
            Some(Moment::Seconds(seconds)) => Some(seconds as i64),
        };
        let is_complete = !self.access_key_id.is_empty() && !self.secret_access_key.is_empty();
        is_complete.then(|| Credentials {
            access_key: self.access_key_id,
            secret_key: Secret::new(self.secret_access_key),
            session: self.token.map(Secret::new),
            until,
        })
    }
}

/// Reads a moment such as `2026-12-25T10:00:00Z`, always in UTC.
fn seconds(text: &str) -> Option<i64> {
    let (day, time) = text.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, separator: char| -> Option<[i64; 3]> {
        text.split(separator).map(|part| part.parse().ok()).collect::<Option<Vec<i64>>>()?.try_into().ok()
    };
    let [year, month, day] = numbers(day, '-')?;
    let [hour, minute, second] = numbers(time.split('.').next()?, ':')?;
    let is_real = (1970..10_000).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day);
    // The first day of the month is found among those that the other direction gives.
    let guess = (year - 1970) * 365 + (month - 1) * 30;
    let first = (guess..guess + 2_600).find(|days| date(*days) == (year, month, 1)).filter(|_| is_real)?;
    Some((first + day - 1) * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_read() {
        let cases = [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2015-08-30T12:36:00Z", Some(1_440_938_160)),
            ("2026-12-25T10:00:00.123Z", Some(1_798_192_800)),
            ("2026-13-25T10:00:00Z", None),
            ("2026-12-25 10:00:00", None),
        ];
        for (text, expected) in cases {
            assert_eq!(seconds(text), expected, "{text}");
        }
    }

    #[test]
    fn the_environment_comes_first() {
        let find = |name: &str| match name {
            "AWS_ACCESS_KEY_ID" => Some("AKID".to_owned()),
            "AWS_SECRET_ACCESS_KEY" => Some("secret".to_owned()),
            _ => None,
        };
        let found = Credentials::from_environment(find).unwrap();
        assert_eq!((found.access_key.as_str(), found.secret_key.expose()), ("AKID", "secret"));
        assert!(found.session.is_none() && !format!("{found:?}").contains("secret\""));
        assert!(Credentials::from_environment(|name| (name == "AWS_ACCESS_KEY_ID").then(String::new)).is_none());
    }

    #[test]
    fn answers_become_credentials() {
        let container = r#"{"RoleArn": "r", "AccessKeyId": "A", "SecretAccessKey": "S", "Token": "T",
            "Expiration": "2015-08-30T12:36:00Z"}"#;
        let found = serde_json::from_str::<Found>(container).unwrap().into_credentials().unwrap();
        assert_eq!((found.until, found.session.unwrap().expose()), (Some(1_440_938_160), "T"));

        let role = r#"{"AssumeRoleWithWebIdentityResponse": {"AssumeRoleWithWebIdentityResult": {"Credentials":
            {"AccessKeyId": "A", "SecretAccessKey": "S", "SessionToken": "T", "Expiration": 1.44093816E9}}}}"#;
        let role: AssumedRole = serde_json::from_str(role).unwrap();
        let found = role.response.result.credentials.into_credentials().unwrap();
        assert_eq!((found.until, found.session.unwrap().expose()), (Some(1_440_938_160), "T"));
    }

    #[test]
    fn containers_are_asked_only_nearby() {
        let near = [
            "http://169.254.170.2/a",
            "http://169.254.170.23/v1/credentials",
            "http://localhost/",
            "http://127.0.0.1/",
            "http://[fd00:ec2::23]/",
            "https://example.org/",
        ];
        let far = ["http://example.org/", "http://10.0.0.1/", "ftp://localhost/", "http://169.254.169.254/"];
        for (urls, expected) in [(&near[..], true), (&far[..], false)] {
            for url in urls {
                assert_eq!(is_near(&Url::parse(url).unwrap()), expected, "{url}");
            }
        }
    }
}
