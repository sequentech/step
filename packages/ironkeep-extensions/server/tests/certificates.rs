// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins with certificates at the program itself, as it runs in an installation.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::expect_used)]

use ik_testkit::Database;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DistinguishedName, DnType, IsCa, KeyPair};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

/// The realm of an election event.
const REALM: &str = "tenant-a-event-one";
/// Where the application is.
const APP: &str = "http://app.test/cb";

/// Who issues certificates.
struct Authority(CertifiedIssuer<'static, KeyPair>);

impl Authority {
    fn new() -> Self {
        let mut params = named("Some CA");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Self(CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap())
    }

    /// A certificate and its key.
    fn issue(&self, params: CertificateParams) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        (params.signed_by(&key, &self.0).unwrap().pem(), key.serialize_pem())
    }
}

fn named(name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    params
}

/// The program with a folder of its own, until the test ends.
struct Running {
    folder: PathBuf,
    address: String,
    _child: Child,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Starts it with [`REALM`], in which people log in with certificates and nothing else.
async fn start(database: &Database, files: &[(&str, &str)], arguments: &[&str], variables: &[(&str, &str)]) -> Running {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("certificates-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("data/import")).unwrap();
    for (name, content) in files {
        fs::write(folder.join(name), content).unwrap();
    }
    fs::write(folder.join("data/import/realm.json"), realm().to_string()).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_sequent-ironkeep"));
    command.args(["start-dev", "--import-realm"]).args(arguments).current_dir(&folder);
    command.env_clear().env("IK_HOME", &folder).env("KC_DB_URL", &database.url);
    command.envs(variables.iter().copied());
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut said = String::new();
    let ready = async {
        while let Some(line) = lines.next_line().await.unwrap() {
            said.push_str(&line);
            said.push('\n');
            if let Some((_, address)) = line.split_once("Listening on: ") {
                return address.split([',', ' ']).next().unwrap().trim_end_matches('.').to_owned();
            }
        }
        panic!("it ended: {said}");
    };
    let address = tokio::time::timeout(Duration::from_secs(30), ready).await.expect("it starts");
    // Nobody else reads what it says, and it must not have to wait for that.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Running { folder, address: address.replace("0.0.0.0", "localhost"), _child: child }
}

fn realm() -> Value {
    let config = json!({
        "x509-cert-auth.mapping-source-selection": "Match SubjectDN using regular expression",
        "x509-cert-auth.regular-expression": "(?:CN=)([^,]*)",
        "x509-cert-auth.mapper-selection": "Username or Email",
        "x509-cert-auth.confirmation-page-disallowed": "true",
    });
    let step = json!({
        "authenticator": "x509-user-resolution", "requirement": "ALTERNATIVE", "priority": 1,
        "authenticatorConfig": "people",
    });
    json!({
        "realm": REALM, "enabled": true, "sslRequired": "none", "browserFlow": "certificates",
        "authenticationFlows": [{
            "alias": "certificates", "providerId": "basic-flow", "topLevel": true, "authenticationExecutions": [step],
        }],
        "authenticatorConfig": [{"alias": "people", "config": config}],
        "clients": [{"clientId": "app", "publicClient": true, "redirectUris": [APP]}],
        "users": [{
            "username": "ada", "enabled": true, "email": "ada@x.test", "firstName": "Ada", "lastName": "Test",
        }],
    })
}

/// Who somebody is for the application after the login, if there is one.
async fn log_in(server: &Running, http: reqwest::ClientBuilder, header: Option<&str>) -> Option<String> {
    let http = http.no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let openid = format!("{}/realms/{REALM}/protocol/openid-connect", server.address);
    let mut address = format!("{openid}/auth?client_id=app&response_type=code&scope=openid&redirect_uri={APP}");
    let mut cookies = BTreeMap::new();
    for _ in 0..8 {
        let known: Vec<_> = cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let mut request = http.get(&address).header("cookie", known.join("; "));
        if let Some(certificate) = header {
            request = request.header("ssl-client-cert", certificate);
        }
        let answer = request.send().await.unwrap();
        for cookie in answer.headers().get_all("set-cookie") {
            let (name, value) = cookie.to_str().unwrap().split(';').next().unwrap().split_once('=').unwrap();
            cookies.insert(name.to_owned(), value.to_owned());
        }
        // A page instead of a way on.
        address = answer.headers().get("location")?.to_str().unwrap().to_owned();
        if !address.starts_with(APP) {
            continue;
        }
        let code = address.split(['?', '&']).find_map(|part| part.strip_prefix("code="))?;
        let form = [("grant_type", "authorization_code"), ("client_id", "app"), ("redirect_uri", APP), ("code", code)];
        let answer = http.post(format!("{openid}/token")).form(&form).send().await.unwrap();
        let tokens: Value = answer.json().await.unwrap();
        let token = tokens["access_token"].as_str().unwrap_or_else(|| panic!("{tokens}"));
        let answer = http.get(format!("{openid}/userinfo")).bearer_auth(token).send().await.unwrap();
        let person: Value = answer.json().await.unwrap();
        return Some(person["preferred_username"].as_str().unwrap().to_owned());
    }
    panic!("it goes round and round: {address}");
}

#[tokio::test]
async fn a_certificate_of_the_connection_logs_people_in() {
    let (database, ours, other) = (Database::new().await, Authority::new(), Authority::new());
    let (certificate, key) = ours.issue(CertificateParams::new(["localhost".to_owned()]).unwrap());
    let files = [("tls.crt", certificate.as_str()), ("tls.key", &key), ("people.pem", &ours.0.pem())];
    let arguments = [
        "--http-enabled=false",
        "--https-port=0",
        "--https-certificate-file=tls.crt",
        "--https-certificate-key-file=tls.key",
        "--https-client-auth=request",
        "--https-trust-store-file=people.pem",
    ];
    let server = start(&database, &files, &arguments, &[]).await;
    assert!(server.address.starts_with("https://"), "{}", server.address);
    let root = reqwest::Certificate::from_pem(ours.0.pem().as_bytes()).unwrap();
    for (shown, person) in [
        (Some(ours.issue(named("ada"))), Some("ada")),
        (Some(ours.issue(named("eve"))), None),
        // Everybody can write any name into a certificate.
        (Some(other.issue(named("ada"))), None),
        (None, None),
    ] {
        let mut http = reqwest::Client::builder().tls_certs_only([root.clone()]);
        if let Some((certificate, key)) = &shown {
            http = http.identity(reqwest::Identity::from_pem(format!("{key}{certificate}").as_bytes()).unwrap());
        }
        assert_eq!(log_in(&server, http, None).await.as_deref(), person, "{}", shown.is_some());
    }
}

/// The server has a proxy in front of it, as in the platform, and asks Harvest for the authorities of the event.
#[tokio::test]
async fn a_certificate_in_the_header_of_the_proxy_logs_people_in() {
    let (database, ours, other) = (Database::new().await, Authority::new(), Authority::new());
    let path = "/election-event/one/certificate-authorities/pem";
    let harvest = harvest(path, ours.0.pem()).await;
    let arguments = [
        "--http-port=0",
        "--spi-x509cert-lookup-provider=nginx",
        "--spi-x509cert-lookup-nginx-ssl-client-cert=ssl-client-cert",
    ];
    let server = start(&database, &[], &arguments, &[("HARVEST_DOMAIN", &harvest)]).await;
    let told = |(pem, _): (String, String)| pem.replace('+', "%2B").replace('\n', "%0A").replace(' ', "%20");
    for (header, person) in [
        (Some(told(ours.issue(named("ada")))), Some("ada")),
        (Some(told(ours.issue(named("eve")))), None),
        (Some(told(other.issue(named("ada")))), None),
        (None, None),
    ] {
        let found = log_in(&server, reqwest::Client::builder(), header.as_deref()).await;
        assert_eq!(found.as_deref(), person, "{header:?}");
    }
}

/// Answers with this text at one path, and gives its address.
async fn harvest(path: &'static str, text: String) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let router = axum::Router::new().route(path, axum::routing::get(async move || text));
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}
