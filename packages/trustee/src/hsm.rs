// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The runner's calls to the HSM service, for a trustee whose keys are sealed
//! to the HSM: seal the keys of a new identity, and have sealed keys opened
//! with the authorization of one of the trustee's members.
//!
//! The service is reached over mutual TLS: the runner presents its client
//! certificate and trusts only the CA it is given. Each action makes one
//! call, and a failed call is reported, not repeated: an open whose answer
//! was lost may already have used the member's token. Answers are never
//! quoted, since an open's answer holds the keys.

// Until the sealed start (S-4 step f) uses it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, ensure, Context as _, Result};
use async_trait::async_trait;
use protocol_board::sealed_keys::{
    ErrorBody, OpenedTrusteeKeys, SealedTrusteeKeys, TrusteeKeysOpen,
    TrusteeKeysSeal, TRUSTEE_KEYS_OPEN_PATH, TRUSTEE_KEYS_SEAL_PATH,
};
use protocol_board::{hsm_service_failure, TrusteeActionFailure};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// How long a call to the HSM service may take before it counts as failed.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Where the HSM service is, and the files of the TLS between the runner
/// and it.
pub(crate) struct HsmSettings {
    /// The service's `https` origin.
    pub(crate) url: String,
    /// The CA that issued the service's certificate: the only one trusted.
    pub(crate) ca_file: PathBuf,
    /// The runner's client certificate, and the chain up to its CA.
    pub(crate) client_certificate_file: PathBuf,
    /// The private key of the runner's client certificate.
    pub(crate) client_key_file: PathBuf,
}

/// Why a call to the HSM service failed, as the action reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HsmFailure {
    pub(crate) code: TrusteeActionFailure,
    pub(crate) detail: String,
}

impl HsmFailure {
    /// The failure of an answer with `status` and `body`, or, with no
    /// `status`, of a call that got no answer.
    fn of(status: Option<u16>, body: Option<&ErrorBody>) -> HsmFailure {
        let (code, detail) = hsm_service_failure(status, body);
        HsmFailure { code, detail }
    }
}

/// The HSM service's two calls. An action makes one of them, once.
#[async_trait(?Send)]
pub(crate) trait TrusteeKeysService {
    /// Seal the keys `request` carries.
    async fn seal(
        &self,
        request: &TrusteeKeysSeal,
    ) -> Result<SealedTrusteeKeys, HsmFailure>;

    /// Open the sealed file `request` carries, with its member's
    /// authorization.
    async fn open(
        &self,
        request: &TrusteeKeysOpen,
    ) -> Result<OpenedTrusteeKeys, HsmFailure>;
}

/// The HSM service, over mutual TLS.
pub(crate) struct HsmClient {
    http: reqwest::Client,
    seal_url: reqwest::Url,
    open_url: reqwest::Url,
}

impl HsmClient {
    /// The client `settings` describe. Its files are read now, and refused
    /// without being quoted.
    pub(crate) fn new(settings: &HsmSettings) -> Result<HsmClient> {
        let origin = hsm_origin(&settings.url)?;
        let ca = read(&settings.ca_file, "the HSM service's CA file")?;
        let roots = reqwest::Certificate::from_pem_bundle(&ca)
            .map_err(|_| anyhow!("the HSM service's CA file is not PEM"))?;
        ensure!(
            !roots.is_empty(),
            "the HSM service's CA file has no certificates"
        );
        let mut identity = read(
            &settings.client_certificate_file,
            "the HSM client certificate file",
        )?;
        identity.push(b'\n');
        identity.extend(read(
            &settings.client_key_file,
            "the HSM client key file",
        )?);
        let identity =
            reqwest::Identity::from_pem(&identity).map_err(|_| {
                anyhow!("the HSM client certificate and key cannot be used")
            })?;
        let mut builder = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .no_proxy()
            .tls_built_in_root_certs(false)
            .identity(identity)
            // A new connection for every call, on HTTP/1.1: nothing in the
            // client sends a request again.
            .pool_max_idle_per_host(0)
            .http1_only();
        for root in roots {
            builder = builder.add_root_certificate(root);
        }
        Ok(HsmClient {
            http: builder
                .build()
                .context("building the HSM service's client")?,
            seal_url: origin.join(TRUSTEE_KEYS_SEAL_PATH)?,
            open_url: origin.join(TRUSTEE_KEYS_OPEN_PATH)?,
        })
    }

    /// One call: `request` to `url`, and its answer.
    async fn call<Q: Serialize, A: DeserializeOwned>(
        &self,
        url: &reqwest::Url,
        request: &Q,
    ) -> Result<A, HsmFailure> {
        let response = self
            .http
            .post(url.clone())
            .json(request)
            .send()
            .await
            .map_err(|_| HsmFailure::of(None, None))?;
        let status = response.status().as_u16();
        let body = response
            .bytes()
            .await
            .map_err(|_| HsmFailure::of(Some(status), None))?;
        answer(status, &body)
    }
}

#[async_trait(?Send)]
impl TrusteeKeysService for HsmClient {
    async fn seal(
        &self,
        request: &TrusteeKeysSeal,
    ) -> Result<SealedTrusteeKeys, HsmFailure> {
        self.call(&self.seal_url, request).await
    }

    async fn open(
        &self,
        request: &TrusteeKeysOpen,
    ) -> Result<OpenedTrusteeKeys, HsmFailure> {
        self.call(&self.open_url, request).await
    }
}

/// What an answer of the service with `status` and `body` is: a success
/// reads as `A`, anything else as the failure it reports. Neither is quoted.
fn answer<A: DeserializeOwned>(
    status: u16,
    body: &[u8],
) -> Result<A, HsmFailure> {
    if (200..300).contains(&status) {
        return serde_json::from_slice(body).map_err(|_| HsmFailure {
            code: TrusteeActionFailure::HsmUnavailable,
            detail: format!(
                "The HSM service answered {status} with an answer this runner \
                 cannot read"
            ),
        });
    }
    let error = serde_json::from_slice::<ErrorBody>(body).ok();
    Err(HsmFailure::of(Some(status), error.as_ref()))
}

/// The HSM service's origin `value`: `https`, with a host, and without user
/// information, a path, a query or a fragment.
pub(crate) fn hsm_origin(value: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(value)
        .map_err(|_| anyhow!("the HSM service URL is not a URL"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("the HSM service URL must be an https origin, without user information, path, query or fragment");
    }
    Ok(url)
}

/// The file at `path`, which an error calls `name`.
fn read(path: &Path, name: &str) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|_| anyhow!("cannot read {name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Not real keys: a recognisable text to look for in the failures.
    const KEYS: &str = "T3BlbmVkS2V5czVjMmE=";

    fn sealed_file() -> serde_json::Value {
        json!({
            "format": "sequent-trustee-keys-v1", "tenant_id": "tenant-1",
            "election_event_id": "event-1", "trustee": "trustee-1",
            "keys_ceremony_id": "ceremony-1",
            "key_id": "trustee-keys/tenant-1/trustee-1", "key_version": 1,
            "sealed_at": "2026-11-28T10:00:00Z",
            "sealed": "AAECAwQFBgcICQoLDA0ODw=="
        })
    }

    fn failure<A: std::fmt::Debug>(
        result: Result<A, HsmFailure>,
    ) -> HsmFailure {
        match result {
            Ok(answer) => panic!("expected a failure, got {answer:?}"),
            Err(failure) => failure,
        }
    }

    #[test]
    fn a_successful_answer_reads_as_the_sealed_file_or_the_opened_keys() {
        let file = sealed_file();
        let sealed: SealedTrusteeKeys =
            answer(200, file.to_string().as_bytes()).unwrap();
        assert_eq!(serde_json::to_value(&sealed).unwrap(), file);

        let opened: OpenedTrusteeKeys =
            answer(200, json!({"keys": KEYS}).to_string().as_bytes()).unwrap();
        assert_eq!(opened.keys, KEYS);
    }

    /// A success this runner can't read is the service being unavailable,
    /// and what it answered is not quoted.
    #[test]
    fn an_unreadable_successful_answer_is_unavailable_and_unquoted() {
        for body in [
            json!({"keyz": KEYS}).to_string(),
            format!("{{\"keys\": \"{KEYS}\""),
            KEYS.to_string(),
        ] {
            let failure =
                failure(answer::<OpenedTrusteeKeys>(200, body.as_bytes()));
            assert_eq!(failure.code, TrusteeActionFailure::HsmUnavailable);
            assert!(failure.detail.contains("200"), "{failure:?}");
            assert!(!failure.detail.contains(KEYS), "{failure:?}");
        }
    }

    #[test]
    fn an_error_answer_reports_the_failure_of_its_code_or_status() {
        let error = |code: &str| {
            json!({"error": "the service said so", "code": code}).to_string()
        };
        for (status, body, code) in [
            (403, error("forbidden"), TrusteeActionFailure::FileRefused),
            (400, error("bad_request"), TrusteeActionFailure::FileDamaged),
            (401, error("step_up"), TrusteeActionFailure::SignInAgain),
            (503, error("device"), TrusteeActionFailure::HsmUnavailable),
            // Without a body this copy reads, the status decides.
            (
                409,
                "<html>busy</html>".to_string(),
                TrusteeActionFailure::SignInAgain,
            ),
            (403, String::new(), TrusteeActionFailure::FileRefused),
            (502, String::new(), TrusteeActionFailure::HsmUnavailable),
        ] {
            let failure =
                failure(answer::<OpenedTrusteeKeys>(status, body.as_bytes()));
            assert_eq!(failure.code, code, "{status} {body}");
            assert!(
                failure.detail.contains(&status.to_string()),
                "{failure:?}"
            );
        }
    }

    #[test]
    fn the_service_url_is_an_https_origin() {
        for good in ["https://hsm.site.test", "https://hsm.site.test:8443/"] {
            assert!(hsm_origin(good).is_ok(), "{good}");
        }
        for bad in [
            "http://hsm.site.test",
            "https://u:p@hsm.site.test",
            "https://hsm.site.test/prefix",
            "https://hsm.site.test?unsafe=1",
            "https://hsm.site.test#unsafe",
            "hsm.site.test",
        ] {
            assert!(hsm_origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_client_without_usable_files_is_refused_without_quoting_them() {
        let tmp = tempfile::tempdir().unwrap();
        let not_pem = tmp.path().join("not-pem");
        let secret = "FixtureKeyMaterial7f3a";
        std::fs::write(&not_pem, secret).unwrap();
        let settings = |url: &str, ca_file: PathBuf| HsmSettings {
            url: url.to_string(),
            ca_file,
            client_certificate_file: not_pem.clone(),
            client_key_file: not_pem.clone(),
        };

        for (settings, expected) in [
            (
                settings("http://hsm.site.test", not_pem.clone()),
                "https origin",
            ),
            (
                settings("https://hsm.site.test", tmp.path().join("absent")),
                "cannot read the HSM service's CA file",
            ),
            (
                settings("https://hsm.site.test", not_pem.clone()),
                "the HSM service's CA file",
            ),
        ] {
            let error = match HsmClient::new(&settings) {
                Ok(_) => panic!("the client was built"),
                Err(err) => format!("{err:#}"),
            };
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(secret), "{error}");
        }
    }
}
