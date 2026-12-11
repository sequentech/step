// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! HTTP surface: `POST /v1/read`, `GET /healthz`.

use crate::api::ReadRequest;
use crate::pipeline;
use axum::extract::rejection::JsonRejection;
use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Max request body (contract: 15 MB).
pub const MAX_BODY: usize = 15 * 1024 * 1024;

/// Shared state: limits concurrent pipeline runs to the configured worker count.
#[derive(Clone)]
pub struct AppState {
    /// Concurrency gate.
    pub gate: Arc<Semaphore>,
}

/// Build the router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/read", post(read))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(state)
}

fn bad(msg: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({"error": msg})),
    )
        .into_response()
}

async fn read(
    axum::extract::State(state): axum::extract::State<AppState>,
    body: Result<Json<ReadRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(req)) = body else {
        return bad("invalid JSON body");
    };
    let b64 = req.image.trim();
    let b64 = b64.split_once(";base64,").map_or(b64, |(_, d)| d);
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) else {
        return bad("image is not valid base64");
    };
    let Ok(_permit) = state.gate.clone().acquire_owned().await else {
        return bad("shutting down");
    };
    let out = tokio::task::spawn_blocking(move || pipeline::run(&req, &bytes)).await;
    Json(answer(out)).into_response()
}

/// The response for a finished (or panicked) pipeline task.
fn answer(
    out: Result<crate::api::ReadResponse, tokio::task::JoinError>,
) -> crate::api::ReadResponse {
    match out {
        Ok(resp) => {
            tracing::info!(tier = %resp.tier, total_ms = resp.timings_ms.get("total").copied().unwrap_or(0), "read");
            resp
        }
        Err(_) => {
            // A panic inside the pipeline still answers 200 / tier C (contract: never 5xx).
            let req = ReadRequest {
                document_type: None,
                image: String::new(),
                expect: None,
                fields: None,
            };
            pipeline::run_failed(&req, "internal_error")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn panic_reports_internal_error_once() {
        let out =
            tokio::task::spawn_blocking(|| -> crate::api::ReadResponse { panic!("boom") }).await;
        assert!(out.is_err());
        let resp = answer(out);
        assert_eq!(resp.tier, "C");
        assert_eq!(resp.reasons, vec!["internal_error".to_string()]);
    }
}
