// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The few requests to AWS that we need, signed by ourselves.

pub mod credentials;
pub mod ses;
pub mod sign;
pub mod sns;

use credentials::{Credentials, NoCredentials};
use ironkeep::ik_core::App;
use sequent_common::remote::{Answer, Failure, exchange};
use std::time::Duration;

/// Bytes of an answer.
const LARGEST: usize = 256 << 10;
const TIMEOUT: Duration = Duration::from_secs(20);

/// Why AWS did not do what we asked for. It never has the text of the answer: that may repeat the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AwsError {
    #[error(transparent)]
    NoCredentials(#[from] NoCredentials),
    #[error("no region is configured")]
    NoRegion,
    #[error(transparent)]
    NoAnswer(#[from] Failure),
}

/// Sends a request to a service of AWS in the region of this server.
async fn call(app: &App, service: &str, request: Request<'_>) -> Result<Answer, AwsError> {
    let environment = |name: &str| std::env::var(name).ok().filter(|value| !value.trim().is_empty());
    let region = credentials::region(app, environment).await.ok_or(AwsError::NoRegion)?;
    let credentials = Credentials::find(app, environment).await?;
    let endpoint = environment(&format!("AWS_ENDPOINT_URL_{}", service.to_uppercase()))
        .or_else(|| environment("AWS_ENDPOINT_URL"))
        .unwrap_or_else(|| format!("https://{}.{region}.{}", request.host, domain(&region)));
    let url = url::Url::parse(&format!("{}{}", endpoint.trim_end_matches('/'), request.path))
        .map_err(|_| AwsError::NoRegion)?;
    let headers = [("content-type", request.content_type)];
    let scope = sign::Scope { region: &region, service, seconds: app.clock.now() };
    let signed = sign::sign(&credentials, &scope, "POST", &url, &headers, &request.body);
    let mut wire = app.http.post(url).timeout(TIMEOUT).header("content-type", request.content_type);
    for (name, value) in signed {
        wire = wire.header(name, value);
    }
    Ok(exchange(wire.body(request.body), LARGEST).await?)
}

/// What to ask for.
struct Request<'a> {
    /// The start of the name of the server.
    host: &'a str,
    path: &'a str,
    content_type: &'a str,
    body: Vec<u8>,
}

/// The regions in China have a domain of their own.
fn domain(region: &str) -> &'static str {
    if region.starts_with("cn-") { "amazonaws.com.cn" } else { "amazonaws.com" }
}
