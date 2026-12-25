// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The addresses that the scanner and the page call, below `/realms/{realm}/identity-verification/`.
//!
//! The scanner proves who it is with the secret of the realm and the token of a page. The page has only its token.

use crate::{
    names,
    sessions::{self, Order, Outcome, Recorded, Service, holding},
};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use ironkeep::{
    ik_core::{Error, Result},
    ik_web::{Query, Web, body},
};
use serde_json::{Value, json};

/// Results of the scanner have several pictures in them.
const LARGEST_RESULT: usize = 32 * 1024 * 1024;

/// Of the scanner.
const TOKEN: &str = "x-token";
const CASE: &str = "case-id";
/// Of the page.
const PAGE_TOKEN: &str = "x-capture-token";

pub const HOLDING: &str = "capture/holding";
pub const LIVENESS: &str = "capture/liveness";
const BASE: &str = "/realms/{realm}/identity-verification";

pub fn router() -> Router<Web> {
    Router::new()
        .route(&format!("{BASE}/{{service}}/verify"), get(verify))
        .route(&format!("{BASE}/{{service}}/callback"), post(record))
        .route(&format!("{BASE}/{HOLDING}"), put(keep))
        .route(&format!("{BASE}/{LIVENESS}"), get(liveness))
}

/// The status, which every answer has in its body too.
struct Status(StatusCode);

impl IntoResponse for Status {
    fn into_response(self) -> Response {
        let Self(status) = self;
        let body = Json(json!({"status": status.canonical_reason().unwrap_or_default()}));
        (status, [(header::CACHE_CONTROL, NO_STORE)], body).into_response()
    }
}

const NO_STORE: HeaderValue = HeaderValue::from_static("no-store");

impl From<Error> for Status {
    fn from(error: Error) -> Self {
        tracing::error!(%error, "a request about a scan failed");
        Self(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl From<StatusCode> for Status {
    fn from(status: StatusCode) -> Self {
        Self(status)
    }
}

const UNAUTHORIZED: Status = Status(StatusCode::UNAUTHORIZED);

fn text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok()).filter(|value| !value.is_empty())
}

/// The scanner asks whether it may start a session.
async fn verify(
    State(web): State<Web>,
    Path((_, service)): Path<(String, String)>,
    Query(params): Query,
    headers: HeaderMap,
) -> Result<Status, Status> {
    let service = Service::parse(&service).ok_or(Status(StatusCode::NOT_FOUND))?;
    let (Some(token), Some(secret)) = (text(&headers, TOKEN), params.get("secret")) else { return Err(UNAUTHORIZED) };
    if sessions::start(&web, service, token, secret, text(&headers, CASE)).await? {
        return Ok(Status(StatusCode::OK));
    }
    tracing::warn!(service = service.path(), "the scanner asked with a token or a secret that is not right");
    Err(UNAUTHORIZED)
}

/// The scanner says that a session has started, or what it has found.
async fn record(
    State(web): State<Web>,
    Path((_, service)): Path<(String, String)>,
    Query(params): Query,
    headers: HeaderMap,
    body: Body,
) -> Result<Status, Status> {
    let service = Service::parse(&service).ok_or(Status(StatusCode::NOT_FOUND))?;
    let secret = params.get("secret").ok_or(UNAUTHORIZED)?;
    let (token, body) = match text(&headers, TOKEN) {
        // Whoever does not know the secret sends us no pictures.
        Some(token) if sessions::is_known(&web, service, token, secret).await? => {
            (Some(token), body::read_trusted(body, LARGEST_RESULT).await?)
        }
        Some(_) => return Err(UNAUTHORIZED),
        None => (None, body::read(&web, body, LARGEST_RESULT).await?),
    };
    let message: Option<Value> = serde_json::from_slice(&body).ok();
    drop(body);
    let token_inside = || message.as_ref()?.pointer("/onprem_params/token")?.as_str();
    let token = token.or_else(token_inside).ok_or(UNAUTHORIZED)?.to_owned();
    let recorded = sessions::record(&web, service, &token, secret, message.as_ref().unwrap_or(&Value::Null)).await?;
    match recorded {
        Recorded::Done(end) => {
            if let Some((order, outcome)) = end.as_deref() {
                read_name(&web, &token, order, outcome);
            }
            Ok(Status(StatusCode::OK))
        }
        Recorded::Ignored => Ok(Status(StatusCode::OK)),
        Recorded::Unauthorized => Err(UNAUTHORIZED),
        Recorded::Invalid => Err(Status(StatusCode::BAD_REQUEST)),
    }
}

/// People still have to show their face, which is time enough to read the middle name from the photo of the document.
fn read_name(web: &Web, token: &str, order: &Order, outcome: &Outcome) {
    if let (true, Some(photo), Some(reading)) = (order.wants_name, &outcome.document, &outcome.reading) {
        names::begin(web, token, photo, reading, order.document.as_deref());
    }
}

/// The page sends the photo of somebody with their document.
async fn keep(State(web): State<Web>, headers: HeaderMap, body: Body) -> Result<Status, Status> {
    let token = text(&headers, PAGE_TOKEN).ok_or(UNAUTHORIZED)?;
    if !holding::is_known(&web, token).await? {
        return Err(UNAUTHORIZED);
    }
    let photo: Bytes = body::read(&web, body, holding::LARGEST).await?;
    let status = if photo.is_empty() {
        StatusCode::BAD_REQUEST
    } else if !holding::is_photo(&photo) {
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    } else if holding::keep(&web, token, &photo).await? {
        StatusCode::OK
    } else {
        StatusCode::UNAUTHORIZED
    };
    Ok(Status(status))
}

/// The page asks whether the face was accepted, so that nobody takes a photo for nothing. The step looks again.
async fn liveness(State(web): State<Web>, headers: HeaderMap) -> Result<Response, Status> {
    let verdict = match text(&headers, PAGE_TOKEN) {
        Some(token) => sessions::verdict(&web, Service::Liveness, token).await?,
        None => None,
    };
    let result = match verdict {
        Some(true) => "passed",
        Some(false) => "failed",
        None => "pending",
    };
    Ok(([(header::CACHE_CONTROL, NO_STORE)], Json(json!({"result": result}))).into_response())
}
