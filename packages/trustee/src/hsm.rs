// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The runner's calls to the HSM service, for a trustee whose keys are sealed
//! to the HSM: seal the keys of a new identity, and have sealed keys opened
//! with the authorization of one of the trustee's members.
//!
//! The service is reached over mutual TLS: the runner presents its client
//! certificate and trusts only the CA it is given. Each attempt at an action
//! makes one call, and a failed call is reported, never retried within the
//! attempt. An open is attempted once: one whose answer was lost may already
//! have used the member's token. A seal that failed is attempted again later,
//! as its action is answered again. Answers are never quoted, since an open's
//! answer holds the keys.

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

/// The HSM service's two calls. Each attempt at an action makes one of them,
/// once.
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
    use crate::platform::tests::{pem_block, serve, Request, DAMAGED_PEM};
    use protocol_board::sealed_keys::{
        MemberAuthorization, TrusteeKeysPurpose,
    };
    use serde_json::json;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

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
        let damaged = tmp.path().join("damaged.pem");
        std::fs::write(&damaged, DAMAGED_PEM).unwrap();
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
            (
                settings("https://hsm.site.test", damaged),
                "the HSM service's CA file is not PEM",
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

    /// Not a real token: a recognisable text to look for in the failures.
    const TOKEN: &str = "FixtureStepUpToken9d1e";

    /// A client whose calls go to `origin` over plain HTTP. What a call
    /// sends and how its answer is read are the same either way; the TLS
    /// is `HsmClient::new`'s.
    fn plain_client(origin: &str) -> HsmClient {
        let origin = reqwest::Url::parse(origin).unwrap();
        HsmClient {
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            seal_url: origin.join(TRUSTEE_KEYS_SEAL_PATH).unwrap(),
            open_url: origin.join(TRUSTEE_KEYS_OPEN_PATH).unwrap(),
        }
    }

    fn seal_request() -> TrusteeKeysSeal {
        TrusteeKeysSeal::new(
            "event-1".into(),
            "ceremony-1".into(),
            b"fixture keys",
        )
    }

    fn open_request() -> TrusteeKeysOpen {
        TrusteeKeysOpen {
            file: serde_json::from_value(sealed_file()).unwrap(),
            authorization: MemberAuthorization {
                token: TOKEN.into(),
                member: "member-1".into(),
                election_event_id: "event-1".into(),
                keys_ceremony_id: "ceremony-1".into(),
                purpose: TrusteeKeysPurpose::Check {},
            },
        }
    }

    fn json_body(request: &Request) -> serde_json::Value {
        assert_eq!(request.headers["content-type"], "application/json");
        serde_json::from_slice(&request.body).unwrap()
    }

    #[tokio::test]
    async fn a_seal_and_an_open_post_their_request_to_their_path_and_read_the_answer(
    ) {
        let file = sealed_file().to_string();
        let opened = json!({"keys": KEYS}).to_string();
        let (url, server) =
            serve(vec![(200, file.as_str()), (200, opened.as_str())]);
        let client = plain_client(&url);

        let seal = seal_request();
        let sealed = client.seal(&seal).await.unwrap();
        assert_eq!(serde_json::to_value(&sealed).unwrap(), sealed_file());
        let open = open_request();
        assert_eq!(client.open(&open).await.unwrap().keys, KEYS);

        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].line, "POST /v1/trustee-keys/seal HTTP/1.1");
        assert_eq!(
            json_body(&requests[0]),
            serde_json::to_value(&seal).unwrap()
        );
        assert_eq!(requests[1].line, "POST /v1/trustee-keys/open HTTP/1.1");
        assert_eq!(
            json_body(&requests[1]),
            serde_json::to_value(&open).unwrap()
        );
    }

    #[tokio::test]
    async fn a_refused_or_unreadable_answer_to_a_call_is_its_failure() {
        let used =
            json!({"error": "this sign-in was already used", "code": "conflict"})
                .to_string();
        for (status, body, code) in [
            (409, used.as_str(), TrusteeActionFailure::SignInAgain),
            (503, "", TrusteeActionFailure::HsmUnavailable),
            (200, "not the keys", TrusteeActionFailure::HsmUnavailable),
        ] {
            let (url, server) = serve(vec![(status, body)]);
            let failure =
                failure(plain_client(&url).open(&open_request()).await);
            assert_eq!(failure.code, code, "{status}");
            assert!(
                failure.detail.contains(&status.to_string()),
                "{failure:?}"
            );
            assert!(!failure.detail.contains(TOKEN), "{failure:?}");
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_call_that_gets_no_answer_is_the_service_out_of_reach() {
        // A local port nothing listens on any more.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let client = plain_client(&format!("http://127.0.0.1:{port}"));
        assert_eq!(
            failure(client.seal(&seal_request()).await),
            HsmFailure {
                code: TrusteeActionFailure::HsmUnavailable,
                detail: "The HSM service could not be reached".into(),
            }
        );
    }

    #[tokio::test]
    async fn an_answer_cut_short_is_reported_by_its_status_alone() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" {
                    break;
                }
                let announced = header
                    .split_once(':')
                    .filter(|(name, _)| {
                        name.eq_ignore_ascii_case("content-length")
                    })
                    .map(|(_, value)| value.trim().parse::<usize>().unwrap());
                if let Some(announced) = announced {
                    length = announced;
                }
            }
            let mut request = vec![0; length];
            reader.read_exact(&mut request).unwrap();
            // More is announced than is sent before the connection closes.
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 64\r\nConnection: close\r\n\r\n{{\"keys\": \"").unwrap();
        });
        let failure = failure(plain_client(&url).open(&open_request()).await);
        server.join().unwrap();
        assert_eq!(
            failure,
            HsmFailure {
                code: TrusteeActionFailure::HsmUnavailable,
                detail: "The HSM service answered 200".into(),
            }
        );
    }

    #[test]
    fn a_client_whose_certificate_and_key_cannot_be_used_is_refused_without_quoting_them(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, contents: &str| {
            let path = tmp.path().join(name);
            std::fs::write(&path, contents).unwrap();
            path
        };
        let secret = "FixtureKeyMaterial7f3a";
        let ca = write("ca.pem", &pem_block("CERTIFICATE"));
        let not_pem = write("not-pem", secret);
        let certificate = write("certificate.pem", &pem_block("CERTIFICATE"));
        let key = write("key.pem", &pem_block("PRIVATE KEY"));
        let absent = tmp.path().join("absent");

        for (client_certificate_file, client_key_file, expected) in [
            (
                absent.clone(),
                key.clone(),
                "cannot read the HSM client certificate file",
            ),
            (
                certificate.clone(),
                absent,
                "cannot read the HSM client key file",
            ),
            (
                not_pem.clone(),
                not_pem,
                "the HSM client certificate and key cannot be used",
            ),
            (certificate, key, "building the HSM service's client"),
        ] {
            let settings = HsmSettings {
                url: "https://hsm.site.test".to_string(),
                ca_file: ca.clone(),
                client_certificate_file,
                client_key_file,
            };
            let error = match HsmClient::new(&settings) {
                Ok(_) => panic!("the client was built"),
                Err(err) => format!("{err:#}"),
            };
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(secret), "{error}");
        }
    }
}
