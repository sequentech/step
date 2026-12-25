// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `GET /realms/{realm}/manual-verification/generate-link`: a link for a voter who was verified by hand.

use super::{
    CLIENT,
    link::{Claims, KIND},
    platform::{Phase, Platform, Verification},
    staff::Staff,
};
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::get,
};
use http::{HeaderValue, StatusCode, header};
use ironkeep::{
    ik_core::redirect,
    ik_login::extend::NewLink,
    ik_web::{Call, Fault, InRealm, Query, Web},
};
use serde_json::json;

const INITIATION: &str = "x-sequent-verification-initiation";
const PROOF: &str = "x-sequent-verification-proof";

pub(crate) fn router() -> Router<Web> {
    Router::new()
        .route("/realms/{realm}/manual-verification/ping", get(ping))
        .route("/realms/{realm}/manual-verification/generate-link", get(make))
}

async fn ping(_: InRealm) -> Response {
    Json(json!({"answer": "pong"})).into_response()
}

/// The checks go from what says least to what says most: nobody who may not ask gets to know which users there are, and the
/// platform is asked last, because it allows each link only once.
async fn make(
    State(web): State<Web>,
    InRealm { realm, call }: InRealm,
    Query(asked): Query,
) -> Result<Response, Fault> {
    let staff = Staff::identify(&web, &realm, &call).await?;
    let client = web.client(&realm, CLIENT).await?.filter(|client| client.is_enabled());
    let client = client.ok_or_else(|| broken("The application of the voters is missing"))?;
    let redirect_uri =
        match asked.get("redirectUri") {
            Some(given) => {
                let found = redirect::find(&redirect::registered(&client, &call.urls), given);
                Some(found.ok_or_else(|| {
                    Fault::new(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "Invalid redirect URI")
                })?)
            }
            None => None,
        };
    let platform = Platform::get();
    let urls = platform.urls(&call.urls).map_err(|error| {
        tracing::error!(realm = realm.name, "no links for voters: {error}");
        broken("The address for voters is not valid")
    })?;
    let id = asked.get("userId").unwrap_or_default();
    let user = web.store.get().await?.user(&realm.id, id).await?;
    // Programs have users too, but nobody can verify those.
    let user = user.filter(|user| user.service_client.is_none());
    let user = user.ok_or_else(|| Fault::new(StatusCode::NOT_FOUND, "not_found", "User not found"))?;
    staff.check_power_over(&web, &realm, &user).await?;
    let verification = Verification { initiation: header(&call, INITIATION), proof: header(&call, PROOF) };
    if !platform.allows(&web, &realm.name, &user.id, Phase::Issue, &verification).await {
        return Err(Fault::new(StatusCode::FORBIDDEN, "access_denied", "Manual verification is not authorized"));
    }
    let link = NewLink {
        kind: KIND,
        claims: Claims { redirect_uri, verification }.into_map()?,
        user: Some(&user),
        client: CLIENT,
        seconds: realm.settings.lifespans.admin_action,
    };
    let link = link.address(&web, &realm, &urls)?;
    let headers = [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
    Ok((headers, Json(json!({"link": link}))).into_response())
}

/// A header that nobody can read is there all the same, and wrong.
fn header(call: &Call, name: &str) -> Option<String> {
    call.headers.get(name).map(|value| value.to_str().unwrap_or_default().to_owned())
}

fn broken(why: &'static str) -> Fault {
    Fault::new(StatusCode::INTERNAL_SERVER_ERROR, "server_error", why)
}
