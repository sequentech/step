// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `POST /realms/{realm}/redirect-provider/redirect`: where a login ends that began at the provider of the client `vp-sso`.
//!
//! The provider sends people here with a SAML answer, and with the address of the application that they came for as the
//! `RelayState`. The session is there by then, so all that is left is to go to that address, if the client has it.

use axum::{
    Json, Router,
    extract::{Request, State},
    response::{IntoResponse, Response},
    routing::post,
};
use http::{HeaderValue, StatusCode, header};
use ironkeep::{
    ik_core::{Result, redirect},
    ik_web::{Form, InRealm, Web, body},
};
use serde_json::json;

const CLIENT: &str = "vp-sso";

pub fn router() -> Router<Web> {
    Router::new().route("/realms/{realm}/redirect-provider/redirect", post(follow))
}

/// What keeps a browser from going on. The texts are those that the addresses always had.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
enum Refusal {
    #[error("Service configuration error.")]
    NoClient,
    #[error("RelayState has an invalid redirect uri or vp-sso saml client is not set.")]
    NotAllowed,
    #[error("Invalid RelayState URL format.")]
    NoAddress,
    #[error("Internal server error.")]
    Failed,
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let status = match self {
            Self::NoClient | Self::Failed => StatusCode::INTERNAL_SERVER_ERROR,
            Self::NotAllowed | Self::NoAddress => StatusCode::BAD_REQUEST,
        };
        (status, Json(json!({"error": self.to_string()}))).into_response()
    }
}

async fn follow(State(web): State<Web>, InRealm { realm, call }: InRealm, request: Request) -> Response {
    // The answer of the provider comes along, and is larger than other forms.
    let form = match Form::read(&web, request, body::LIMIT).await {
        Ok(form) => form,
        Err(fault) => return fault.into_response(),
    };
    let registered = async || -> Result<Option<Vec<String>>> {
        let client = web.client(&realm, CLIENT).await?;
        Ok(client.map(|client| redirect::registered(&client, &call.urls)))
    };
    let found = match registered().await {
        Ok(Some(registered)) => check(&registered, form.get("RelayState")),
        Ok(None) => Err(Refusal::NoClient),
        Err(error) => {
            tracing::error!(realm = realm.name, %error, "cannot look up where a login of a provider may go");
            Err(Refusal::Failed)
        }
    };
    match found {
        Ok(address) => (StatusCode::FOUND, [(header::LOCATION, address)]).into_response(),
        Err(refusal) => {
            tracing::warn!(realm = realm.name, client = CLIENT, "a login of a provider ends here: {refusal}");
            refusal.into_response()
        }
    }
}

fn check(registered: &[String], given: Option<&str>) -> Result<HeaderValue, Refusal> {
    let address = given.and_then(|given| redirect::find(registered, given)).ok_or(Refusal::NotAllowed)?;
    HeaderValue::from_str(&address).map_err(|_| Refusal::NoAddress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_the_client_are_followed() {
        let registered = ["https://vote.example/*".to_owned(), "https://other.example/one".to_owned()];
        let table = [
            (Some("https://vote.example/tenant/1/event/2/login"), Ok("https://vote.example/tenant/1/event/2/login")),
            (Some("https://other.example/one"), Ok("https://other.example/one")),
            (Some("https://other.example/two"), Err(Refusal::NotAllowed)),
            (Some("https://vote.example.evil/"), Err(Refusal::NotAllowed)),
            (Some("https://vote.example/\u{e9}"), Err(Refusal::NoAddress)),
            (Some(""), Err(Refusal::NotAllowed)),
            (None, Err(Refusal::NotAllowed)),
        ];
        for (given, expected) in table {
            let found = check(&registered, given);
            assert_eq!(found, expected.map(HeaderValue::from_static), "{given:?}");
        }
    }
}
