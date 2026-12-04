// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::jwt::*;
use crate::services::jwt_verification::{
    verify_bearer, verify_bearer_with_config,
};
use crate::services::keycloak::{
    get_third_party_client_access_token, KeycloakAdminClient,
    PubKeycloakAdminToken,
};
use anyhow::{anyhow, Result as AnyhowResult};
use keycloak::{KeycloakAdmin, KeycloakAdminToken};
use rocket::http::HeaderMap;
use rocket::http::Status;
use rocket::outcome::try_outcome;
use rocket::request::{FromRequest, Outcome, Request};
use rocket::State;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::RwLock;
use std::time::{Duration, Instant};
use tracing::{error, info, instrument, warn};

const TENANT_ID_HEADER: &str = "tenant-id";
const EVENT_ID_HEADER: &str = "event-id";
const AUTHORIZATION_HEADER: &str = "authorization";
pub const PRE_EXPIRATION_SECS: i64 = 5;
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthHeaders {
    pub key: String,
    pub value: String,
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for AuthHeaders {
    type Error = ();

    async fn from_request(
        request: &'r Request<'_>,
    ) -> Outcome<Self, Self::Error> {
        let headers = request.headers().clone();
        if headers.contains("X-Hasura-Admin-Secret") {
            Outcome::Success(AuthHeaders {
                key: "X-Hasura-Admin-Secret".to_string(),
                value: headers
                    .get_one("X-Hasura-Admin-Secret")
                    .unwrap()
                    .to_string(),
            })
        } else if headers.contains("authorization") {
            Outcome::Success(AuthHeaders {
                key: "authorization".to_string(),
                value: headers.get_one("authorization").unwrap().to_string(),
            })
        } else {
            warn!("AuthHeaders guard: missing authentication");
            Outcome::Error((Status::Unauthorized, ()))
        }
    }
}

/// Issuers the bearer guards trust, and the server their signing keys come
/// from. Applications that manage none use the Keycloak environment settings.
pub struct BearerIssuers {
    pub internal_base: String,
    pub trusted_bases: Vec<String>,
}

async fn verified_claims(
    request: &Request<'_>,
    token: &str,
) -> AnyhowResult<JwtClaims> {
    let verified = match request.rocket().state::<BearerIssuers>() {
        Some(issuers) => {
            let trusted: Vec<&str> =
                issuers.trusted_bases.iter().map(String::as_str).collect();
            verify_bearer_with_config(token, &trusted, &issuers.internal_base)
                .await?
        }
        None => verify_bearer(token).await?,
    };
    Ok(serde_json::from_value(verified)?)
}

/// Why a bearer guard refused a request. The guard logs it, never the
/// header's value.
enum BearerRefusal {
    Missing,
    UnsupportedScheme,
    Invalid,
}

impl BearerRefusal {
    fn reason(&self) -> &'static str {
        match self {
            BearerRefusal::Missing => "missing authentication",
            BearerRefusal::UnsupportedScheme => {
                "unsupported authorization scheme"
            }
            BearerRefusal::Invalid => "invalid bearer token",
        }
    }
}

/// The request's bearer token, as sent, and its verified claims.
async fn verified_bearer<'r>(
    request: &'r Request<'_>,
) -> Result<(&'r str, JwtClaims), BearerRefusal> {
    let authorization = request
        .headers()
        .get_one("authorization")
        .ok_or(BearerRefusal::Missing)?;
    let token = authorization
        .strip_prefix("Bearer ")
        .ok_or(BearerRefusal::UnsupportedScheme)?;
    let claims = verified_claims(request, token)
        .await
        .map_err(|_| BearerRefusal::Invalid)?;
    Ok((token, claims))
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for JwtClaims {
    type Error = ();

    async fn from_request(
        request: &'r Request<'_>,
    ) -> Outcome<Self, Self::Error> {
        match verified_bearer(request).await {
            Ok((_, claims)) => Outcome::Success(claims),
            Err(refusal) => {
                warn!("JwtClaims guard: {}", refusal.reason());
                Outcome::Error((Status::Unauthorized, ()))
            }
        }
    }
}

/// A verified bearer token kept as it was sent, for a route that passes it on
/// to a service that checks it itself. `Debug` shows neither the token nor
/// its claims.
pub struct BearerToken {
    pub claims: JwtClaims,
    token: String,
}

impl BearerToken {
    /// The token as sent, without the `Bearer ` scheme.
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl std::fmt::Debug for BearerToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BearerToken({REDACTED})")
    }
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for BearerToken {
    type Error = ();

    async fn from_request(
        request: &'r Request<'_>,
    ) -> Outcome<Self, Self::Error> {
        match verified_bearer(request).await {
            Ok((token, claims)) => Outcome::Success(BearerToken {
                claims,
                token: token.to_string(),
            }),
            Err(refusal) => {
                warn!("BearerToken guard: {}", refusal.reason());
                Outcome::Error((Status::Unauthorized, ()))
            }
        }
    }
}

pub struct UserLocation {
    pub ip: Option<IpAddr>,
    pub country_code: Option<String>,
    pub user_agent: Option<String>,
}

fn is_cf_country_code(value: &str) -> bool {
    let bytes = value.as_bytes();
    value == "T1"
        || (bytes.len() == 2 && bytes.iter().all(u8::is_ascii_alphabetic))
}
impl std::fmt::Debug for UserLocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UserLocation(<redacted>)")
    }
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for UserLocation {
    type Error = ();

    async fn from_request(
        request: &'r Request<'_>,
    ) -> Outcome<Self, Self::Error> {
        let ip = request
            .headers()
            .get_one("CF-Connecting-IP")
            .or_else(|| request.headers().get_one("X-Forwarded-For"))
            .and_then(|ip_str| ip_str.parse().ok());

        let country_code = request
            .headers()
            .get_one("CF-IPCountry")
            .filter(|value| is_cf_country_code(value))
            .map(|s| s.to_string());

        let user_agent = request
            .headers()
            .get_one("User-Agent")
            .map(|value| value.chars().take(1024).collect());
        Outcome::Success(UserLocation {
            ip,
            country_code,
            user_agent,
        })
    }
}

/// Placeholder printed in place of secret values in `Debug` output.
pub const REDACTED: &str = "<redacted>";

#[derive(Debug)]
pub struct DatafixClaims {
    pub jwt_claims: JwtClaims,
    pub tenant_id: String,
    /// Event ID matching the election event Datafix:id in annotations
    pub datafix_event_id: String,
}

struct DatafixCredentials {
    client_id: String,
    client_secret: String,
}

impl std::fmt::Debug for DatafixCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatafixCredentials")
            .field("client_id", &self.client_id)
            .field("client_secret", &REDACTED)
            .finish()
    }
}

#[derive(Debug)]
struct DatafixHeaders {
    tenant_id: String,
    event_id: String,
    authorization: DatafixCredentials,
}

/// Returns None if any of the required headers are missing or is incomplete
#[instrument(skip_all)]
fn parse_datafix_headers(headers: &HeaderMap) -> Option<DatafixHeaders> {
    let required_headers =
        [TENANT_ID_HEADER, EVENT_ID_HEADER, AUTHORIZATION_HEADER];
    let mut missing_headers = vec![];
    for header in required_headers {
        if !headers.contains(header) {
            warn!("DatafixClaims guard: missing required {header} header");
            missing_headers.push(header);
        }
    }

    if !missing_headers.is_empty() {
        return None;
    }

    let (tenant_id, event_id, authorization) = (
        headers.get_one(TENANT_ID_HEADER).unwrap_or_default(),
        headers.get_one(EVENT_ID_HEADER).unwrap_or_default(),
        headers.get_one(AUTHORIZATION_HEADER).unwrap_or_default(),
    );

    let mut auth_collection = authorization.split(":");
    let client_id = auth_collection.nth(0); // get the first item and consumes it
    let client_secret = auth_collection.nth(0);
    let (client_id, client_secret) =
        if let (Some(client_id), Some(client_secret)) =
            (client_id, client_secret)
        {
            (client_id, client_secret)
        } else {
            return None;
        };

    Some(DatafixHeaders {
        tenant_id: tenant_id.to_string(),
        event_id: event_id.to_string(),
        authorization: DatafixCredentials {
            client_id: client_id.to_string(),
            client_secret: client_secret.to_string(),
        },
    })
}

/// TokenResponse, timestamp before sending the request and the credentials to
/// make sure the requester is the same.
#[derive(Clone)]
struct TokenResponseExtended {
    token_resp: PubKeycloakAdminToken,
    stamp: Instant,
    client_id: String,
    client_secret: String,
    tenant_id: String,
}

impl std::fmt::Debug for TokenResponseExtended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResponseExtended")
            .field("token_resp", &self.token_resp)
            .field("stamp", &self.stamp)
            .field("client_id", &self.client_id)
            .field("client_secret", &REDACTED)
            .field("tenant_id", &self.tenant_id)
            .finish()
    }
}

/// Last access token can be reused if it´s not expired, this is to avoid
/// Keycloak having to hold one token per Api request which could lead quickly
/// to many thousands of tokens.<br>
/// Keycloak can hold multiple tokens for the same client, so we do not care
/// about using the previous token if one thread read it and while didn´t send
/// it yet other thread wrote it. As long as it is not expired, we can reuse it.
/// The same goes for scalability as each container can hold a different
/// token being all valid.
#[derive(Debug, Default)]
pub struct LastDatafixAccessToken(RwLock<Option<TokenResponseExtended>>);

impl LastDatafixAccessToken {
    pub fn init() -> Self {
        LastDatafixAccessToken(RwLock::new(None))
    }
}

/// Reads the access token if it has been requested successfully before and it
/// is not expired.
#[instrument(skip_all)]
async fn read_access_token(
    client_id: &str,
    client_secret: &str,
    tenant_id: &str,
    lst_acc_tkn: &LastDatafixAccessToken,
) -> Option<PubKeycloakAdminToken> {
    let token_resp_ext_opt = match lst_acc_tkn.0.read() {
        Ok(read) => read.clone(),
        Err(err) => {
            warn!("Error acquiring read lock {err:?}");
            return None;
        }
    };

    if let Some(data) = token_resp_ext_opt {
        let pre_expiration_time: i64 =
            data.token_resp.expires_in as i64 - PRE_EXPIRATION_SECS; // Renew the token 5 seconds before it expires

        if data.client_id.eq(client_id)
            && data.client_secret.eq(client_secret)
            && data.tenant_id.eq(tenant_id)
            && pre_expiration_time.is_positive()
            && data.stamp.elapsed()
                < Duration::from_secs(pre_expiration_time as u64)
        {
            return Some(data.token_resp);
        }
    }
    return None;
}

/// Request a new access token and writes it to the cache
#[instrument(err, skip_all)]
async fn request_access_token(
    client_id: String,
    client_secret: String,
    tenant_id: String,
    lst_acc_tkn: &LastDatafixAccessToken,
) -> AnyhowResult<PubKeycloakAdminToken> {
    let stamp: Instant = Instant::now(); // Capture the stamp before sending the request
    let keycloak_adm_tkn = get_third_party_client_access_token(
        client_id.clone(),
        client_secret.clone(),
        tenant_id.clone(),
    )
    .await?;

    let token_resp: PubKeycloakAdminToken = keycloak_adm_tkn.try_into()?;
    let mut write = match lst_acc_tkn.0.write() {
        Ok(write) => write,
        Err(err) => {
            return Err(anyhow!("Error acquiring write lock: {err:?}"));
        }
    };
    *write = Some(TokenResponseExtended {
        token_resp: token_resp.clone(),
        stamp,
        client_id,
        client_secret,
        tenant_id,
    });

    Ok(token_resp)
} // release the lock

#[rocket::async_trait]
impl<'r> FromRequest<'r> for DatafixClaims {
    type Error = ();
    #[instrument(skip_all)]
    async fn from_request(
        request: &'r Request<'_>,
    ) -> Outcome<Self, Self::Error> {
        let (tenant_id, datafix_event_id, authorization) =
            match parse_datafix_headers(request.headers()) {
                Some(datafix_headers) => (
                    datafix_headers.tenant_id,
                    datafix_headers.event_id,
                    datafix_headers.authorization,
                ),
                None => {
                    error!("DatafixClaims guard: Missing headers!");
                    return Outcome::Error((Status::BadRequest, ()));
                }
            };

        // Try to read the access token from the cache, if it´s not there or
        // expired request a new one and write it to the cache.
        let lst_acc_tkn = try_outcome!(
            request.guard::<&State<LastDatafixAccessToken>>().await
        );
        let token_resp = match read_access_token(
            &authorization.client_id,
            &authorization.client_secret,
            &tenant_id,
            &lst_acc_tkn,
        )
        .await
        {
            Some(token_resp) => token_resp,
            None => {
                match request_access_token(
                    authorization.client_id,
                    authorization.client_secret,
                    tenant_id.clone(),
                    &lst_acc_tkn,
                )
                .await
                {
                    Ok(token_resp) => token_resp,
                    Err(err) => {
                        error!("DatafixClaims guard: request_access_token error {err:?}");
                        return Outcome::Error((Status::Unauthorized, ()));
                    }
                }
            }
        };

        match verified_claims(request, &token_resp.access_token).await {
            Ok(jwt_claims) => Outcome::Success(DatafixClaims {
                jwt_claims,
                tenant_id,
                datafix_event_id,
            }),
            Err(_) => {
                warn!("DatafixClaims guard: invalid bearer token");
                Outcome::Error((Status::Unauthorized, ()))
            }
        }
    }
}

#[cfg(test)]
mod redaction_tests {
    use super::*;

    const CLIENT_SECRET: &str = "ClientSecretValue9f3b";
    const ACCESS_TOKEN: &str = "AccessTokenValue1c7e";

    #[test]
    fn datafix_credentials_debug_omits_client_secret() {
        let credentials = DatafixCredentials {
            client_id: "datafix-client".to_string(),
            client_secret: CLIENT_SECRET.to_string(),
        };

        let debug = format!("{credentials:?}");

        assert!(debug.contains("datafix-client"), "{debug}");
        assert!(debug.contains(REDACTED), "{debug}");
        assert!(!debug.contains(CLIENT_SECRET), "{debug}");
    }

    #[test]
    fn extended_token_debug_omits_client_secret_and_access_token() {
        let extended = TokenResponseExtended {
            token_resp: PubKeycloakAdminToken {
                access_token: ACCESS_TOKEN.to_string(),
                expires_in: 60,
                not_before_policy: None,
                refresh_expires_in: None,
                refresh_token: None,
                scope: "profile".to_string(),
                session_state: None,
                token_type: "Bearer".to_string(),
            },
            stamp: Instant::now(),
            client_id: "datafix-client".to_string(),
            client_secret: CLIENT_SECRET.to_string(),
            tenant_id: "tenant".to_string(),
        };

        let debug = format!("{extended:?}");

        assert!(debug.contains("datafix-client"), "{debug}");
        assert!(debug.contains("tenant"), "{debug}");
        assert!(!debug.contains(CLIENT_SECRET), "{debug}");
        assert!(!debug.contains(ACCESS_TOKEN), "{debug}");
    }
}
