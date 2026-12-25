// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What pages of the platform ask a realm: which channels it offers for codes.

use crate::{change, channel::Channel, config::Messaging};
use axum::{
    Json, Router,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use ironkeep::{
    ik_core::token::Interest,
    ik_store::UserRow,
    ik_web::{InRealm, Web},
};
use serde_json::json;

pub(crate) fn router() -> Router<Web> {
    Router::new().route("/realms/{realm}/messaging-channels", get(channels).options(preflight))
}

/// Everybody may ask. Those who show their token get the channels of their own elections.
async fn channels(InRealm { realm, call }: InRealm, web: axum::extract::State<Web>) -> Response {
    let found = match user(&web, &realm, &call).await {
        Some(user) => change::for_user(&realm, Messaging::of(&web).sender(&realm), &user),
        None => change::for_event(&realm),
    };
    let names = |channels: Vec<Channel>| channels.into_iter().map(Channel::name).collect::<Vec<_>>();
    let body = match found {
        Ok(channels) => json!({"code_channels": names(channels)}),
        Err(reason) => json!({"code_channels": [], "reason": reason.to_string()}),
    };
    let mut headers = open();
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    (headers, Json(body)).into_response()
}

/// Who asks. A token that does not count is as good as none: there is nothing secret in the answer.
async fn user(web: &Web, realm: &ironkeep::ik_core::Realm, call: &ironkeep::ik_web::Call) -> Option<UserRow> {
    let token = call.access_token()?;
    let holder = web.presented(realm, call, token, Interest::Claims).await.ok()?;
    Some(holder.user)
}

async fn preflight() -> Response {
    let mut headers = open();
    for (name, value) in [
        ("access-control-allow-methods", "GET, OPTIONS"),
        ("access-control-allow-headers", "Authorization, Accept"),
        ("access-control-max-age", "600"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    (StatusCode::NO_CONTENT, headers).into_response()
}

/// Any page may read the answer. It is asked without cookies, so there is nobody whom a foreign page could pretend to be.
fn open() -> HeaderMap {
    HeaderMap::from_iter([(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"))])
}
