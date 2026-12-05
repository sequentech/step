// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! viz-ocr HTTP service (port 5080).

use std::sync::Arc;
use viz_ocr::server::{router, AppState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let workers: usize = std::env::var("VIZ_OCR_WORKERS").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    viz_ocr::pipeline::init()?;
    let addr = std::env::var("VIZ_OCR_LISTEN").unwrap_or_else(|_| "0.0.0.0:5080".into());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, workers, version = viz_ocr::pipeline::VERSION, "listening");
    let app = router(AppState { gate: Arc::new(tokio::sync::Semaphore::new(workers)) });
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
