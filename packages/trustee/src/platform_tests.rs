// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use protocol_board::{BoardName, TrusteeReportKind};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::Instant;

pub(crate) const TOKEN: &str =
    r#"{"access_token":"issued-token","expires_in":300}"#;
const DKG: &str = "dkg_d9792af071b849528aac94bc0fead5f7";
const TALLY: &str = "tally_0f6a3b2c9d8e4f10a1b2c3d4e5f60718_3";
const BOARDS: &str = r#"{"data":{"list_trustee_boards":{"boards":[{"name":"dkg_d9792af071b849528aac94bc0fead5f7","kind":"DKG","parent":null},{"name":"tally_0f6a3b2c9d8e4f10a1b2c3d4e5f60718_3","kind":"TALLY","parent":"dkg_d9792af071b849528aac94bc0fead5f7"}]}}}"#;
const ACCEPTED: &str = r#"{"data":{"report_trustee_board":{"accepted":true}}}"#;

pub(crate) struct Request {
    pub(crate) line: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

/// Own the bound port and use bounded I/O; no backend services are required.
pub(crate) fn platform(
    answers: Vec<(u16, &str)>,
) -> (PlatformClient, JoinHandle<Vec<Request>>) {
    platform_with(answers, |_| {})
}

/// [`platform`], whose server calls `before_answer` with the index of each
/// request it gets, from 0, before it answers that request.
pub(crate) fn platform_with(
    answers: Vec<(u16, &str)>,
    before_answer: impl FnMut(usize) + Send + 'static,
) -> (PlatformClient, JoinHandle<Vec<Request>>) {
    let (url, server) = serve_with(answers, before_answer);
    let client =
        PlatformClient::new(&format!("{url}/v1/graphql"), password_login(url))
            .unwrap();
    (client, server)
}

/// The fixture trustee's password login, to the Keycloak at `url`.
fn password_login(url: String) -> Credentials {
    Credentials {
        keycloak_url: url,
        realm: "tenant-fixture".into(),
        client_id: "api-key-client".into(),
        client_secret: None,
        otp_file: None,
        keycloak_ca_file: None,
        username: "trustee1".into(),
        password: "fixture-password".into(),
    }
}

/// A platform whose client logs in as its client's service account.
fn platform_as_service_account(
    answers: Vec<(u16, &str)>,
) -> (PlatformClient, JoinHandle<Vec<Request>>) {
    let (url, server) = serve(answers);
    let client = PlatformClient::with_login(
        &format!("{url}/v1/graphql"),
        Login::ClientCredentials(ServiceAccount {
            keycloak_url: url,
            realm: "tenant-fixture".into(),
            client_id: "sealed-trustee-client".into(),
            client_secret: "fixture-client-secret".into(),
            keycloak_ca_file: None,
        }),
    )
    .unwrap();
    (client, server)
}

/// A server on a free local port that answers each request it gets with the
/// next of `answers`, and returns the requests: its URL and its thread.
pub(crate) fn serve(
    answers: Vec<(u16, &str)>,
) -> (String, JoinHandle<Vec<Request>>) {
    serve_with(answers, |_| {})
}

/// [`serve`], calling `before_answer` with the index of each request, from 0,
/// before it answers that request.
fn serve_with(
    answers: Vec<(u16, &str)>,
    mut before_answer: impl FnMut(usize) + Send + 'static,
) -> (String, JoinHandle<Vec<Request>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answers: Vec<_> = answers
        .into_iter()
        .map(|(status, body)| (status, body.to_owned()))
        .collect();
    let server = thread::spawn(move || {
        let mut requests = Vec::new();
        for (index, (status, body)) in answers.into_iter().enumerate() {
            let deadline = Instant::now() + Duration::from_secs(5);
            let (mut stream, _) = loop {
                match listener.accept() {
                    Ok(connection) => break connection,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock =>
                    {
                        assert!(
                            Instant::now() < deadline,
                            "Expected HTTP request did not arrive"
                        );
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept failed: {error}"),
                }
            };
            // Darwin can carry O_NONBLOCK onto the accepted socket; only
            // the listener needs a nonblocking accept loop.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = HashMap::new();
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" {
                    break;
                }
                let (name, value) =
                    header.split_once(':').expect("HTTP header");
                headers.insert(name.to_lowercase(), value.trim().to_string());
            }
            let length = headers
                .get("content-length")
                .map(|value| value.parse::<usize>().unwrap())
                .unwrap_or(0);
            let mut request_body = vec![0; length];
            reader.read_exact(&mut request_body).unwrap();
            requests.push(Request {
                line: line.trim_end().to_string(),
                headers,
                body: request_body,
            });
            before_answer(index);
            write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        requests
    });
    (url, server)
}

fn report() -> TrusteeReport {
    TrusteeReport {
        board: BoardName::parse(DKG).unwrap(),
        kind: TrusteeReportKind::HALTED,
        detail: "rewritten board".into(),
    }
}

pub(crate) fn graphql_body(request: &Request) -> Value {
    assert_eq!(request.line, "POST /v1/graphql HTTP/1.1");
    assert_eq!(request.headers["authorization"], "Bearer issued-token");
    assert_eq!(request.headers["x-hasura-role"], "trustee-ceremony");
    assert_eq!(request.headers["content-type"], "application/json");
    serde_json::from_slice(&request.body).unwrap()
}

#[tokio::test]
async fn discovery_and_reports_use_the_browser_graphql_wire_contract() {
    let (mut client, server) =
        platform(vec![(200, TOKEN), (200, BOARDS), (200, ACCEPTED)]);
    assert_eq!(
        client.list().await.unwrap(),
        vec![
            TrusteeBoard::of(DKG, None).unwrap(),
            TrusteeBoard::of(TALLY, Some(DKG)).unwrap(),
        ]
    );
    client.report(&report()).await.unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 3, "Reuse the still-valid trustee token");
    assert_eq!(
        requests[0].line,
        "POST /realms/tenant-fixture/protocol/openid-connect/token HTTP/1.1"
    );
    assert_eq!(
        graphql_body(&requests[1]),
        json!({
            "query": "query ListTrusteeBoards { list_trustee_boards { boards { name kind parent } } }",
            "variables": {},
        })
    );
    assert_eq!(
        graphql_body(&requests[2]),
        json!({
            "query": "mutation ReportTrusteeBoard($report: jsonb!) { report_trustee_board(report: $report) { accepted } }",
            "variables": {"report": {"board": DKG, "kind": "HALTED", "detail": "rewritten board"}},
        })
    );
}

#[tokio::test]
async fn discovery_rejects_graphql_errors_even_with_http_success_or_partial_data(
) {
    for answer in [
        r#"{"errors":[{"message":"permission denied"}]}"#,
        r#"{"data":{"list_trustee_boards":{"boards":[]}},"errors":[{"message":"permission denied"}]}"#,
    ] {
        let (mut client, server) = platform(vec![(200, TOKEN), (200, answer)]);
        let error = client.list().await.unwrap_err();
        assert!(
            format!("{error:#}").contains("permission denied"),
            "{error:#}"
        );
        server.join().unwrap();
    }
}

#[tokio::test]
async fn discovery_rejects_missing_data_and_malformed_board_answers() {
    for answer in [
        r#"{}"#,
        r#"{"data":null}"#,
        r#"{"data":{"list_trustee_boards":null}}"#,
        r#"{"data":{"list_trustee_boards":{"boards":[{"name":"foreign","kind":"DKG","parent":null}]}}}"#,
        "not JSON",
    ] {
        let (mut client, server) = platform(vec![(200, TOKEN), (200, answer)]);
        assert!(
            client.list().await.is_err(),
            "Accepted malformed answer: {answer}"
        );
        server.join().unwrap();
    }
}

#[tokio::test]
async fn reporting_requires_explicit_acknowledgement_without_graphql_errors() {
    for answer in [
        r#"{"data":{"report_trustee_board":{"accepted":false}}}"#,
        r#"{"data":{"report_trustee_board":null}}"#,
        r#"{"data":{"report_trustee_board":{}}}"#,
        r#"{"data":null}"#,
        r#"{"errors":[{"message":"report rejected"}]}"#,
        r#"{"data":{"report_trustee_board":{"accepted":true}},"errors":[{"message":"report rejected"}]}"#,
    ] {
        let (mut client, server) = platform(vec![(200, TOKEN), (200, answer)]);
        assert!(
            client.report(&report()).await.is_err(),
            "Settled unacknowledged report: {answer}"
        );
        server.join().unwrap();
    }
}

#[tokio::test]
async fn reporting_retries_after_a_graphql_error_using_the_cached_token() {
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (200, r#"{"errors":[{"message":"try again"}]}"#),
        (200, ACCEPTED),
    ]);
    assert!(client.report(&report()).await.is_err());
    client.report(&report()).await.unwrap();
    let requests = server.join().unwrap();
    assert_eq!(graphql_body(&requests[1]), graphql_body(&requests[2]));
}

#[tokio::test]
async fn unsuccessful_http_responses_remain_errors_for_discovery_and_reporting()
{
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (401, "invalid JWT"),
        (503, "unavailable"),
    ]);
    assert!(
        format!("{:#}", client.list().await.unwrap_err()).contains("HTTP 401")
    );
    assert!(format!("{:#}", client.report(&report()).await.unwrap_err())
        .contains("HTTP 503"));
    server.join().unwrap();
}

#[tokio::test]
async fn updates_fetch_boards_and_actions_together_and_results_need_acknowledgement(
) {
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (
            200,
            r#"{"data":{"trustee_event_updates":{"boards":[],"actions":[]}}}"#,
        ),
        (
            200,
            r#"{"data":{"submit_trustee_action_result":{"accepted":true}}}"#,
        ),
    ]);
    let updates = client.updates().await.unwrap();
    assert!(updates.boards.is_empty());
    assert!(updates.actions.is_empty());
    let result = protocol_board::TrusteeActionResult {
        id: "action".into(),
        request: protocol_board::CustodyRequest {
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            tally_session_id: None,
            trustee_name: "trustee1".into(),
            signing_public_key: "signing".into(),
            share_encryption_public_key: "encryption".into(),
        },
        outcome: protocol_board::TrusteeActionOutcome::Failed {
            detail: "keys unavailable".into(),
            code: None,
        },
    };
    client.action_result(&result).await.unwrap();
    let requests = server.join().unwrap();
    assert_eq!(
        graphql_body(&requests[1])["query"],
        "query TrusteeEventUpdates { trustee_event_updates }"
    );
    assert_eq!(
        graphql_body(&requests[2])["variables"]["result"],
        serde_json::to_value(result).unwrap()
    );
}

#[tokio::test]
async fn updates_fall_back_only_when_the_new_field_is_absent() {
    for absent in [
        r#"{"errors":[{"message":"Cannot query field \"trustee_event_updates\" on type \"query_root\"."}]}"#,
        r#"{"errors":[{"message":"field 'trustee_event_updates' not found in type: 'query_root'","extensions":{"code":"validation-failed"}}]}"#,
    ] {
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, absent),
            (200, r#"{"data":{"list_trustee_boards":{"boards":[]}}}"#),
        ]);
        assert!(client.updates().await.unwrap().actions.is_empty());
        let requests = server.join().unwrap();
        assert!(graphql_body(&requests[2])["query"]
            .as_str()
            .unwrap()
            .contains("ListTrusteeBoards"));
    }
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (200, r#"{"errors":[{"message":"permission denied"}]}"#),
    ]);
    assert!(client.updates().await.is_err());
    assert_eq!(server.join().unwrap().len(), 2);
}

#[tokio::test]
async fn action_results_require_explicit_acknowledgement_and_are_retried() {
    let result = protocol_board::TrusteeActionResult {
        id: "action".into(),
        request: protocol_board::CustodyRequest {
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            tally_session_id: None,
            trustee_name: "trustee1".into(),
            signing_public_key: "signing".into(),
            share_encryption_public_key: "encryption".into(),
        },
        outcome: protocol_board::TrusteeActionOutcome::Failed {
            detail: "keys unavailable".into(),
            code: None,
        },
    };
    for rejected in [
        r#"{"data":{"submit_trustee_action_result":{"accepted":false}}}"#,
        r#"{"data":{"submit_trustee_action_result":null}}"#,
        r#"{"data":{"submit_trustee_action_result":{"accepted":true}},"errors":[{"message":"try again"}]}"#,
    ] {
        let (mut client, server) = platform(vec![
            (200, TOKEN),
            (200, rejected),
            (
                200,
                r#"{"data":{"submit_trustee_action_result":{"accepted":true}}}"#,
            ),
        ]);
        assert!(client.action_result(&result).await.is_err());
        client.action_result(&result).await.unwrap();
        let requests = server.join().unwrap();
        assert_eq!(graphql_body(&requests[1]), graphql_body(&requests[2]));
    }
}

fn bearer(token: &str) -> Vec<(String, String)> {
    vec![("Authorization".to_owned(), format!("Bearer {token}"))]
}

#[tokio::test]
async fn board_headers_carry_the_platform_token_and_share_its_login() {
    use protocol_board::trustee_sessions::RequestHeaders;

    let (mut client, server) = platform(vec![(200, TOKEN), (200, BOARDS)]);
    let headers = client.board_headers();
    assert_eq!(headers.headers().await.unwrap(), bearer("issued-token"));
    client.list().await.unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2, "One login serves the board and platform");
    graphql_body(&requests[1]);
}

#[tokio::test]
async fn board_headers_renew_a_due_token_or_log_in_again() {
    use protocol_board::trustee_sessions::RequestHeaders;

    const DUE: &str = r#"{"access_token":"due-token","expires_in":0,"refresh_token":"refresh-1"}"#;
    const RENEWED: &str = r#"{"access_token":"renewed-token","expires_in":0,"refresh_token":"refresh-2"}"#;
    let (client, server) = platform(vec![
        (200, DUE),
        (200, RENEWED),
        (400, r#"{"error":"invalid_grant"}"#),
        (200, TOKEN),
    ]);
    let headers = client.board_headers();
    assert_eq!(headers.headers().await.unwrap(), bearer("due-token"));
    assert_eq!(headers.headers().await.unwrap(), bearer("renewed-token"));
    assert_eq!(headers.headers().await.unwrap(), bearer("issued-token"));
    let grants: Vec<String> = server
        .join()
        .unwrap()
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect();
    assert!(grants[0].contains("grant_type=password"), "{grants:?}");
    assert!(grants[1].contains("grant_type=refresh_token"), "{grants:?}");
    assert!(grants[1].contains("refresh_token=refresh-1"), "{grants:?}");
    assert!(grants[2].contains("refresh_token=refresh-2"), "{grants:?}");
    assert!(grants[3].contains("grant_type=password"), "{grants:?}");
}

/// The form fields of a token request, by name.
fn form_fields(request: &Request) -> HashMap<String, String> {
    assert_eq!(
        request.line,
        "POST /realms/tenant-fixture/protocol/openid-connect/token HTTP/1.1"
    );
    String::from_utf8_lossy(&request.body)
        .split('&')
        .filter_map(|field| field.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[tokio::test]
async fn a_service_account_logs_in_with_the_client_credentials_grant_alone() {
    let (mut client, server) =
        platform_as_service_account(vec![(200, TOKEN), (200, BOARDS)]);
    client.list().await.unwrap();
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);

    let mut names: Vec<_> = form_fields(&requests[0]).into_keys().collect();
    names.sort_unstable();
    assert_eq!(names, ["client_id", "client_secret", "grant_type"]);
    let fields = form_fields(&requests[0]);
    assert_eq!(fields["grant_type"], "client_credentials");
    assert_eq!(fields["client_id"], "sealed-trustee-client");
    assert_eq!(fields["client_secret"], "fixture-client-secret");
    graphql_body(&requests[1]);
}

/// A due token is replaced by a new grant, even when Keycloak sent a
/// refresh token with it.
#[tokio::test]
async fn a_service_account_renews_its_token_with_a_new_grant() {
    use protocol_board::trustee_sessions::RequestHeaders;

    const DUE: &str = r#"{"access_token":"due-token","expires_in":0,"refresh_token":"refresh-1"}"#;
    let (client, server) =
        platform_as_service_account(vec![(200, DUE), (200, TOKEN)]);
    let headers = client.board_headers();
    assert_eq!(headers.headers().await.unwrap(), bearer("due-token"));
    assert_eq!(headers.headers().await.unwrap(), bearer("issued-token"));
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let fields = form_fields(request);
        assert_eq!(fields["grant_type"], "client_credentials");
        assert!(!fields.contains_key("refresh_token"), "{fields:?}");
    }
}

/// A certificate's PEM block whose contents cannot be decoded.
pub(crate) const DAMAGED_PEM: &str =
    "-----BEGIN CERTIFICATE-----\n%%%%\n-----END CERTIFICATE-----\n";

/// A PEM block that says it is a `label` and holds no such thing.
pub(crate) fn pem_block(label: &str) -> String {
    format!(
        "-----BEGIN {label}-----\nbm90IHdoYXQgdGhlIGxhYmVsIHNheXM=\n-----END {label}-----\n"
    )
}

/// A service account given a Keycloak CA logs in through a client that
/// trusts only that CA, so a file that can't be used refuses the client.
#[test]
fn a_service_account_with_a_keycloak_ca_file_needs_a_usable_one() {
    let tmp = tempfile::tempdir().unwrap();
    let no_certificates = tmp.path().join("no-certificates.pem");
    std::fs::write(&no_certificates, "no certificates here\n").unwrap();
    let not_a_certificate = tmp.path().join("not-a-certificate.pem");
    std::fs::write(&not_a_certificate, pem_block("CERTIFICATE")).unwrap();
    let damaged = tmp.path().join("damaged.pem");
    std::fs::write(&damaged, DAMAGED_PEM).unwrap();

    for (ca_file, expected) in [
        (
            tmp.path().join("absent.pem"),
            "cannot read the Keycloak CA certificate file",
        ),
        (no_certificates, "the Keycloak CA file has no certificates"),
        (damaged, "loading the Keycloak CA certificates"),
        (
            not_a_certificate,
            "building the service account's Keycloak client",
        ),
    ] {
        let client = PlatformClient::with_login(
            "https://portal.fixture.invalid/v1/graphql",
            Login::ClientCredentials(ServiceAccount {
                keycloak_url: "https://id.fixture.invalid".into(),
                realm: "tenant-fixture".into(),
                client_id: "sealed-trustee-client".into(),
                client_secret: "fixture-client-secret".into(),
                keycloak_ca_file: Some(ca_file),
            }),
        );
        let error = match client {
            Ok(_) => panic!("the client was built"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("fixture-client-secret"), "{error}");
    }
}

/// A refused grant says which client could not log in, and nothing of what
/// it sent.
#[tokio::test]
async fn a_service_account_whose_grant_is_refused_is_named_without_its_secret()
{
    let (mut client, server) = platform_as_service_account(vec![(
        401,
        r#"{"error":"unauthorized_client"}"#,
    )]);
    let error = format!("{:#}", client.list().await.unwrap_err());
    assert!(
        error.contains(
            "logging in to realm tenant-fixture as client sealed-trustee-client"
        ),
        "{error}"
    );
    assert!(error.contains("HTTP 401"), "{error}");
    assert!(!error.contains("fixture-client-secret"), "{error}");
    assert_eq!(server.join().unwrap().len(), 1);
}

/// A password login that is refused, answered with no token or not answered
/// says which realm and user could not log in, and nothing of the password
/// or of Keycloak's answer.
#[tokio::test]
async fn a_failed_password_login_names_its_realm_and_user_without_what_it_sent_or_got(
) {
    const NAMED: &str = "logging in to realm tenant-fixture as trustee1";
    for (answer, expected) in [
        (
            (
                401,
                r#"{"error":"invalid_grant","error_description":"Invalid user credentials"}"#,
            ),
            "Keycloak token request returned HTTP 401",
        ),
        (
            (200, "<html>down for maintenance</html>"),
            "Keycloak returned an invalid token response",
        ),
    ] {
        let (mut client, server) = platform(vec![answer]);
        let error = format!("{:#}", client.list().await.unwrap_err());
        assert!(error.contains(&format!("{NAMED}: {expected}")), "{error}");
        assert!(!error.contains("fixture-password"), "{error}");
        assert!(!error.contains(answer.1), "{error}");
        assert_eq!(server.join().unwrap().len(), 1);
    }

    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let mut client =
        PlatformClient::new(&format!("{url}/v1/graphql"), password_login(url))
            .unwrap();
    let error = format!("{:#}", client.list().await.unwrap_err());
    assert!(
        error.contains(&format!("{NAMED}: Keycloak token request failed")),
        "{error}"
    );
}

fn registration_answer(status: &str) -> String {
    json!({"data": {"register_trustee_keys": {"status": status}}}).to_string()
}

#[tokio::test]
async fn a_registration_sends_both_public_keys_as_sealed_and_reads_its_answer()
{
    let keys = protocol_board::TrusteeSecrets::generate()
        .public_keys()
        .unwrap();
    for (status, expected) in [
        ("REGISTERED", Registration::Registered),
        ("TRUSTEE_KEYS_IN_USE", Registration::InUse),
        (
            "TRUSTEE_CUSTODY_CONFLICT",
            Registration::Refused("TRUSTEE_CUSTODY_CONFLICT".into()),
        ),
    ] {
        let answer = registration_answer(status);
        let (mut client, server) = platform(vec![(200, TOKEN), (200, &answer)]);
        assert_eq!(client.register_keys(&keys).await.unwrap(), expected);
        let requests = server.join().unwrap();
        let body = graphql_body(&requests[1]);
        assert!(body["query"]
            .as_str()
            .unwrap()
            .starts_with("mutation RegisterTrusteeKeys"));
        assert_eq!(
            body["variables"]["registration"],
            json!({
                "signing_public_key": keys.signing_public_key,
                "share_encryption_public_key": keys.share_encryption_public_key,
                "keys_custody": "HSM_SEALED",
            })
        );
    }

    // No answer is an error, not a registration.
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (200, r#"{"data":{"register_trustee_keys":null}}"#),
    ]);
    assert!(client.register_keys(&keys).await.is_err());
    server.join().unwrap();
}

#[tokio::test]
async fn sealed_updates_read_the_sealed_boards_and_never_fall_back_to_the_board_list(
) {
    let (mut client, server) = platform(vec![
        (200, TOKEN),
        (
            200,
            r#"{"data":{"trustee_event_updates":{"boards":[],"actions":[],"sealed_boards":[]}}}"#,
        ),
        (
            200,
            r#"{"data":{"trustee_event_updates":{"boards":[],"actions":[]}}}"#,
        ),
    ]);
    assert_eq!(
        client.sealed_updates().await.unwrap().sealed_boards,
        Some(Vec::new())
    );
    assert_eq!(client.sealed_updates().await.unwrap().sealed_boards, None);
    server.join().unwrap();

    let absent = r#"{"errors":[{"message":"Cannot query field \"trustee_event_updates\" on type \"query_root\"."}]}"#;
    let (mut client, server) = platform(vec![(200, TOKEN), (200, absent)]);
    assert!(client.sealed_updates().await.is_err());
    assert_eq!(server.join().unwrap().len(), 2);
}
