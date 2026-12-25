// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The carriers that the option `spi-email-sender--provider` chooses instead of the mail server of a realm.

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use ik_testkit::{TestApp, TestMail, set_options};
use ironkeep::{
    ik_core::{Realm, mail::MailError},
    ik_crypto::{Secret, encoding::from_b64},
};
use sequent_messaging::{
    Code, CodeTo, Courier, NotSent, Post, State,
    aws::{credentials::Credentials, sign},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    process::Command,
    sync::{Arc, Mutex},
};
use url::Url;

const PROVIDER: &str = "spi-email-sender--provider";

async fn realm(app: &TestApp, name: &str, mails: Value) -> Arc<Realm> {
    let texts = json!({"en": {
        "messageOtp.sendCode.email.subject": "Your code",
        "messageOtp.sendCode.email.htmlBody": "<p>Yours is <b>{1}</b></p>",
        "messageOtp.sendCode.email.textBody": "Yours is {1}",
    }});
    app.create(json!({"realm": name, "enabled": true, "smtpServer": mails, "localizationTexts": texts})).await;
    app.load(name).await
}

/// Sends the code 123456 to `voter@example.org`.
async fn send(app: &TestApp, realm: &Realm) -> Result<State, NotSent> {
    let texts = realm.texts_for("en");
    let to = CodeTo::Courier { courier: Courier::Email, email: Some("voter@example.org"), number: None };
    let code = Code { id: "1", secret: "123456", is_link: false, seconds: 300, until: 0 };
    let outcome = Post::new(app, realm, &texts).send_code(None, None, to, code).await?;
    assert_eq!(outcome.sent.iter().map(|sent| sent.to.as_str()).collect::<Vec<_>>(), ["vo••••••••@example.org"]);
    Ok(outcome.state)
}

#[tokio::test]
async fn the_carrier_of_developers_takes_every_code_and_brings_none() {
    ironkeep::install(vec![sequent_messaging::EXTENSION]);
    set_options(&[(PROVIDER, "dummy")]);
    let mut mails = TestMail::start().await;
    let app = TestApp::new().await;
    // It needs no server, but still somebody whom the mails are from.
    for (name, settings) in [("served", mails.settings()), ("bare", json!({"from": "office@example.org"}))] {
        let realm = realm(&app, name, settings).await;
        assert_eq!(send(&app, &realm).await.unwrap(), State::Accepted, "{name}");
    }
    let nameless = realm(&app, "nameless", json!({"host": "mail.example.org"})).await;
    assert!(matches!(send(&app, &nameless).await, Err(NotSent::Mail(MailError::NoServer))));
    assert!(mails.take().is_none());
}

/// Where the test finds the place for its stand-in of AWS.
const PLACE: &str = "TEST_PLACE";
const KEYS: [(&str, &str); 3] =
    [("AWS_REGION", "eu-west-1"), ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"), ("AWS_SECRET_ACCESS_KEY", "not/a+secret")];

/// The keys and the address of AWS are in the environment, which a process has to have from its beginning: the test itself is
/// in another one.
#[test]
fn mails_go_through_ses() {
    let place = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let test = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "carriers::ses_gets_signed_requests_with_whole_mails", "--ignored", "--nocapture"])
        .env(PLACE, &place)
        .env("AWS_ENDPOINT_URL_SES", format!("http://{place}"))
        .env_remove("AWS_SESSION_TOKEN")
        .envs(KEYS)
        .output()
        .unwrap();
    let text = [test.stdout, test.stderr].map(|text| String::from_utf8_lossy(&text).into_owned()).concat();
    assert!(test.status.success() && text.contains("1 passed"), "{text}");
}

type Requests = Arc<Mutex<Vec<(HeaderMap, Bytes)>>>;

/// Answers like SES, with a status that the test can change, and keeps what it was asked.
async fn ses(status: Arc<Mutex<StatusCode>>) -> Requests {
    let requests = Requests::default();
    let kept = requests.clone();
    let answer = async move |headers: HeaderMap, body: Bytes| {
        kept.lock().unwrap().push((headers, body));
        // Like the real one, it repeats the address in an error.
        (*status.lock().unwrap(), "<Response>voter@example.org</Response>")
    };
    let listener = tokio::net::TcpListener::bind(std::env::var(PLACE).unwrap()).await.unwrap();
    tokio::spawn(async move { axum::serve(listener, Router::new().route("/", post(answer))).await });
    requests
}

#[tokio::test]
#[ignore = "mails_go_through_ses starts it"]
async fn ses_gets_signed_requests_with_whole_mails() {
    ironkeep::install(vec![sequent_messaging::EXTENSION]);
    set_options(&[(PROVIDER, "aws-ses")]);
    let status = Arc::new(Mutex::new(StatusCode::OK));
    let requests = ses(status.clone()).await;
    let app = TestApp::new().await;
    let settings = json!({
        "from": "office@example.org", "fromDisplayName": "The Office", "replyTo": "help@example.org",
        "replyToDisplayName": "Help",
    });
    let realm = realm(&app, "acme", settings).await;
    assert_eq!(send(&app, &realm).await.unwrap(), State::Accepted);

    let (headers, body) = requests.lock().unwrap().remove(0);
    let header = |name: &str| headers[name].to_str().unwrap();
    let [(_, region), (_, access_key), (_, secret_key)] = KEYS;
    let credentials = Credentials {
        access_key: access_key.to_owned(),
        secret_key: Secret::new(secret_key),
        session: None,
        until: None,
    };
    // What was signed is what arrives.
    let url = Url::parse(&format!("http://{}/", header("host"))).unwrap();
    let scope = sign::Scope { region, service: "ses", seconds: app.clock.now() };
    let signed = sign::sign(&credentials, &scope, "POST", &url, &[("content-type", header("content-type"))], &body);
    assert!(signed.iter().any(|(name, _)| *name == "authorization"));
    for (name, value) in signed {
        assert_eq!(header(name), value, "{name}");
    }
    let form: BTreeMap<String, String> = url::form_urlencoded::parse(&body).into_owned().collect();
    let envelope = ["Action", "Source", "Destinations.member.1"].map(|name| form[name].as_str());
    assert_eq!(envelope, ["SendRawEmail", "office@example.org", "voter@example.org"]);
    let mail = String::from_utf8(from_b64(&form["RawMessage.Data"]).unwrap()).unwrap();
    for part in [
        "From: \"The Office\" <office@example.org>\r\n",
        "Reply-To: Help <help@example.org>\r\n",
        "To: voter@example.org\r\n",
        "Subject: Your code\r\n",
        "Yours is 123456",
        "<strong>123456</strong>",
    ] {
        assert!(mail.contains(part), "{part}\n{mail}");
    }

    // Nobody may believe that a code is on its way if it is not, and errors name nobody.
    for (code, is_temporary) in [(StatusCode::BAD_REQUEST, false), (StatusCode::SERVICE_UNAVAILABLE, true)] {
        *status.lock().unwrap() = code;
        let Err(NotSent::Mail(error)) = send(&app, &realm).await else { panic!("{code}: it was sent") };
        assert!(error.is_temporary() == is_temporary && !error.to_string().contains("example.org"), "{error}");
    }
}
