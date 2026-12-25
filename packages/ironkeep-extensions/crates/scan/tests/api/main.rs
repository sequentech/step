// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! People show their document in a login. The scanner and the services behind it are ours.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::large_futures)]

mod support;

use axum::{Json, Router, routing::post};
use http::StatusCode;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use support::{Browser, Shown, Site, password};
use tokio::sync::Barrier;
use url::Url;

const SECRET: &str = "s3cret";
/// Any Base64 will do as a picture between services that do not look at it.
const PICTURE: &str = "cGljdHVyZQ==";

/// What the services say about pictures.
#[derive(Clone)]
struct Verdicts {
    similarity: f64,
    genuine: f64,
    /// Whoever compares faces meets a test here twice: when it is asked, and before it answers.
    halt: Option<Arc<Barrier>>,
}

const GOOD: Verdicts = Verdicts { similarity: 0.9, genuine: 0.8, halt: None };

type Shared = Arc<Mutex<Verdicts>>;

/// Compares faces and judges documents. Gives its address.
async fn services(verdicts: Shared) -> String {
    let (faces, documents) = (verdicts.clone(), verdicts);
    let compare = move |Json(asked): Json<Value>| async move {
        assert_eq!((&asked["image_1_base64"], &asked["image_2_base64"]), (&json!(PICTURE), &json!(PICTURE)));
        let Verdicts { similarity, halt, .. } = faces.lock().unwrap().clone();
        if let Some(halt) = halt {
            halt.wait().await;
            halt.wait().await;
        }
        let fine = json!({"code": 0});
        Json(json!({
            "success": true, "similarity": similarity, "threshold": 0.5, "image_1_status": fine, "image_2_status": fine,
        }))
    };
    let judge = move |Json(asked): Json<Value>| async move {
        let probability = documents.lock().unwrap().genuine;
        let result = json!({"status_code": "OK", "liveness_probability": probability});
        let of = |check: &Value| json!({"pipeline_name": check["pipeline_name"], "result": result});
        Json(json!({"pipeline_results": asked["pipelines"].as_array().unwrap().iter().map(of).collect::<Vec<_>>()}))
    };
    let router =
        Router::new().route("/facematch11/compare_images", post(compare)).route("/check_liveness", post(judge));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

struct Scene {
    site: Site,
    verdicts: Shared,
}

impl Scene {
    /// A login with a password and then a document. `more` are other settings of the step.
    async fn new(more: Value) -> Self {
        Self::after(password(), more).await
    }

    /// The same with another step before the document.
    async fn after(first: Value, more: Value) -> Self {
        let verdicts = Shared::new(Mutex::new(GOOD));
        let url = services(verdicts.clone()).await;
        // As the forms for administrators have them at first.
        let expiry = json!({"default": [{
            "type": "isBeforeDateValue", "isBeforeDateValue": "now", "process": "ocr", "attributePath": "/date_of_expiry",
            "sourceDateFormat": "yyyy-MM-dd", "errorMsg": "scanovateAttributesError",
        }]});
        let kept = json!({"default": [
            {"UserAttribute": "firstName", "process": "ocr", "attributePath": "/first_name_english", "type": "text"},
            {
                "UserAttribute": "dateOfBirth", "process": "ocr", "attributePath": "/date_of_birth", "type": "date",
                "sourceDateFormat": "yyyy-MM-dd", "storeDateFormat": "yyyy-MM-dd",
            },
        ]});
        let mut settings = json!({
            "attributes-to-validate": expiry.to_string(), "attributes-to-store": kept.to_string(),
            "liveness-url": "https://scanner.test/biometric", "liveness-secret": SECRET, "face-match-url": url,
            "document-liveness-url": url, "holding-photo": "NONE", "liveness-result-wait-seconds": "1",
        });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let rows = json!([first, ["R", "scanovate-authenticator", settings]]);
        Self { site: Site::new(&rows, json!({}), json!({})).await, verdicts }
    }

    async fn begin(&self) -> (Browser<'_>, Shown) {
        let mut browser = self.site.browser();
        let page = browser.start("app").await;
        let shown = browser.answer(&page, &[("username", "ada"), ("password", "pw")]).await;
        (browser, shown)
    }

    /// The scanner asks for a session, and gives its result. With both answers.
    async fn scan(&self, frame: &Frame, message: &Value) -> (StatusCode, StatusCode) {
        let ask = |path: &str| {
            self.site.at(&format!("/realms/r/identity-verification/{}/{path}?secret={SECRET}", frame.service))
        };
        let asked = self.site.http.get(ask("verify")).header("X-Token", &frame.token).header("Case-Id", &frame.case);
        let told = self.site.http.post(ask("callback")).header("X-Token", &frame.token).json(message);
        (asked.send().await.unwrap().status(), told.send().await.unwrap().status())
    }

    /// Both sessions end well.
    async fn show_all(&self, page: &Shown) {
        for (name, message) in [("ocr", document()), ("liveness", person())] {
            let answers = self.scan(&Frame::of(page, name), &message).await;
            assert_eq!(answers, (StatusCode::OK, StatusCode::OK), "{name}");
        }
    }

    async fn stored(&self) -> i64 {
        let sql = "select count(*) from tickets where kind in ('scan-ocr', 'scan-liveness', 'scan-holding')";
        self.site.database.number(sql).await
    }
}

/// A page of the scanner that the camera opens.
struct Frame {
    service: String,
    token: String,
    case: String,
}

impl Frame {
    fn of(shown: &Shown, name: &str) -> Self {
        let url = shown.page["widget"]["data"][name]["url"].as_str().unwrap_or_else(|| panic!("{shown:?}"));
        let url = Url::parse(url).unwrap();
        let get = |name: &str| url.query_pairs().find(|(key, _)| key == name).unwrap().1.into_owned();
        assert_eq!(url.host_str(), Some("scanner.test"));
        let service = url.path().trim_end_matches('/').rsplit('/').next().unwrap().to_owned();
        Self { service, token: get("token"), case: get("case_id") }
    }
}

fn document() -> Value {
    json!({"message_type": "result", "status": "completed", "scan": {"processing_result": {
        "status": "success",
        "images": {"face_image": PICTURE, "input_image": PICTURE},
        "fields": {
            "first_name_english": "ADA", "last_name_english": "LOVELACE", "date_of_birth": "1990-12-10",
            "date_of_expiry": "2049-01-01", "document_type": "P", "document_number": "X1234567",
        },
    }}})
}

fn person() -> Value {
    json!({"message_type": "result", "status": "completed", "scan": {"processing_result": {
        "liveness_check_passed": true, "presentation_attack_check_passed": true, "injection_attack_check_passed": true,
        "image": PICTURE,
    }}})
}

fn page_of(shown: &Shown) -> &str {
    shown.page["kind"].as_str().unwrap_or_else(|| panic!("{shown:?}"))
}

const CAPTURE: &[(&str, &str)] = &[("action", "capture")];
const CONFIRM: &[(&str, &str)] = &[("action", "confirm")];
const RETRY: &[(&str, &str)] = &[("action", "retry")];

#[tokio::test]
async fn a_good_scan_is_confirmed() {
    let scene = Scene::new(json!({})).await;
    let (mut browser, shown) = scene.begin().await;
    assert_eq!(page_of(&shown), "sequent-scan-capture");
    scene.show_all(&shown).await;
    let shown = browser.answer(&shown, CAPTURE).await;
    assert_eq!(page_of(&shown), "sequent-scan-confirmation", "{shown:?}");
    let fields = shown.page["form"]["fields"].as_array().unwrap().iter();
    let fields: Vec<_> =
        fields.map(|field| (field["name"].as_str().unwrap(), field["value"].as_str().unwrap())).collect();
    assert!(fields.contains(&("firstName", "ADA")) && fields.contains(&("dateOfBirth", "1990-12-10")), "{fields:?}");
    // Nothing of the document is left.
    assert_eq!(scene.stored().await, 0);
    assert!(browser.answer(&shown, CONFIRM).await.is_in());
    let events = json!(scene.site.events().await).to_string();
    assert!(events.contains("ScanovateAuthenticator: user verified"), "{events}");
    for private in ["ADA", "LOVELACE", "1990", "X1234567", PICTURE] {
        assert!(!events.contains(private), "{private} is in {events}");
    }
}

#[tokio::test]
async fn failures_are_counted() {
    let scene = Scene::new(json!({"max-attempts": "2"})).await;
    scene.verdicts.lock().unwrap().similarity = 0.6;
    let (mut browser, mut shown) = scene.begin().await;
    let first = shown.page.clone();
    for (left, error) in [(1, "scanovateFaceMismatchError"), (0, "scanovateMaxRetriesError")] {
        scene.show_all(&shown).await;
        shown = browser.answer(&shown, CAPTURE).await;
        let data = &shown.page["data"];
        assert_eq!((page_of(&shown), &data["error"]), ("sequent-scan-error", &json!(error)));
        assert_eq!((&data["attemptsLeft"], &data["canRetry"]), (&json!(left), &json!(left > 0)));
        let events = json!(scene.site.events().await).to_string();
        assert!(events.contains("LOGIN_ERROR scanovate_verification_failed"), "{events}");
        assert_eq!(scene.stored().await, 0);
        if left > 0 {
            shown = browser.answer(&shown, RETRY).await;
            assert_eq!(page_of(&shown), "sequent-scan-capture");
        }
    }
    // An old page brings no new tries, even if everything would be right now.
    *scene.verdicts.lock().unwrap() = GOOD;
    let old = Shown { address: String::new(), page: first };
    let shown = browser.answer(&old, RETRY).await;
    assert_eq!(shown.page["data"]["error"], "scanovateMaxRetriesError", "{shown:?}");
}

#[tokio::test]
async fn cameras_side_by_side_share_the_tries() {
    let scene = Scene::after(json!(["R", "auth-username-form"]), json!({"max-attempts": "1"})).await;
    let mut browser = scene.site.browser();
    let first = browser.start("app").await;
    let mut cameras = Vec::new();
    for _ in 0..4 {
        let camera = browser.answer(&first, &[("username", "ada")]).await;
        scene.show_all(&camera).await;
        cameras.push(camera);
    }
    let error = |shown: &Shown| shown.page["data"]["error"].clone();

    // One of them is still being judged, and all is well, when another one fails.
    let halt = Arc::new(Barrier::new(2));
    scene.verdicts.lock().unwrap().halt = Some(halt.clone());
    let mut other = browser.clone();
    let fails = async {
        halt.wait().await;
        *scene.verdicts.lock().unwrap() = Verdicts { genuine: 0.1, ..GOOD };
        let shown = other.answer(&cameras[1], CAPTURE).await;
        *scene.verdicts.lock().unwrap() = GOOD;
        halt.wait().await;
        shown
    };
    let (late, failed) = tokio::join!(browser.answer(&cameras[0], CAPTURE), fails);
    assert_eq!(error(&failed), "scanovateMaxRetriesError", "{failed:?}");
    assert_eq!(error(&late), "scanovateMaxRetriesError", "{late:?}");

    // Neither those that were opened before count any more, nor does an old page open another one.
    for fields in [CAPTURE, &[]] {
        let shown = browser.answer(&cameras[2], fields).await;
        assert_eq!(error(&shown), "scanovateMaxRetriesError", "{fields:?} {shown:?}");
    }
    let shown = browser.answer(&cameras[3], CONFIRM).await;
    assert_eq!(error(&shown), "scanovateMaxRetriesError", "{shown:?}");
}

#[tokio::test]
async fn copies_of_documents_are_refused() {
    let scene = Scene::new(json!({})).await;
    scene.verdicts.lock().unwrap().genuine = 0.1;
    let (mut browser, shown) = scene.begin().await;
    scene.show_all(&shown).await;
    let shown = browser.answer(&shown, CAPTURE).await;
    assert_eq!(shown.page["data"]["error"], "scanovateDocumentAuthenticationError", "{shown:?}");
}

#[tokio::test]
async fn documents_expire() {
    let scene = Scene::new(json!({})).await;
    let (mut browser, shown) = scene.begin().await;
    let mut old = document();
    old["scan"]["processing_result"]["fields"]["date_of_expiry"] = json!("2020-01-01");
    for (name, message) in [("ocr", old), ("liveness", person())] {
        scene.scan(&Frame::of(&shown, name), &message).await;
    }
    let shown = browser.answer(&shown, CAPTURE).await;
    assert_eq!(shown.page["data"]["error"], "scanovateAttributesError", "{shown:?}");
}

#[tokio::test]
async fn results_count_once() {
    let scene = Scene::new(json!({})).await;
    let (mut browser, shown) = scene.begin().await;
    let frame = Frame::of(&shown, "ocr");
    scene.show_all(&shown).await;
    // Whoever loads the page again has to begin again, and what was sent for the old page counts no more.
    let again = browser.answer(&shown, &[]).await;
    assert_eq!(page_of(&again), "sequent-scan-capture");
    assert_eq!(scene.scan(&frame, &document()).await, (StatusCode::UNAUTHORIZED, StatusCode::UNAUTHORIZED));
    let shown = browser.answer(&again, CAPTURE).await;
    assert_eq!(shown.page["data"]["error"], "scanovateInternalError", "{shown:?}");
}

#[tokio::test]
async fn nobody_passes_without_the_scanner() {
    let scene = Scene::new(json!({})).await;
    let (mut browser, shown) = scene.begin().await;
    let refused = browser.answer(&shown, CONFIRM).await;
    assert_eq!(page_of(&refused), "sequent-scan-capture");
    let refused = browser.answer(&refused, CAPTURE).await;
    assert_eq!(refused.page["data"]["error"], "scanovateInternalError", "{refused:?}");
    // It was not their fault.
    assert_eq!(refused.page["data"]["attemptsLeft"], 3);
}

#[tokio::test]
async fn only_the_scanner_brings_results() {
    let scene = Scene::new(json!({})).await;
    let (_, shown) = scene.begin().await;
    let frame = Frame::of(&shown, "ocr");
    let url = |secret: &str| {
        scene.site.at(&format!("/realms/r/identity-verification/{}/callback?secret={secret}", frame.service))
    };
    let tell = |secret: &str, token: &str, message: Value| {
        scene.site.http.post(url(secret)).header("X-Token", token).json(&message).send()
    };
    let other_case = json!({"message_type": "result", "status": "completed", "onprem_params": {"case_id": "other"}});
    for (secret, token, message, status) in [
        ("wrong", frame.token.as_str(), document(), 401),
        (SECRET, "wrong", document(), 401),
        (SECRET, &frame.token, other_case, 401),
        (SECRET, &frame.token, json!([]), 400),
        (SECRET, &frame.token, json!({"message_type": "news"}), 200),
        (SECRET, &frame.token, document(), 200),
    ] {
        let answer = tell(secret, token, message.clone()).await.unwrap();
        assert_eq!(answer.status(), status, "{secret} {message}");
        assert_eq!(answer.headers()["cache-control"], "no-store");
    }
}

#[tokio::test]
async fn the_token_can_be_in_the_message() {
    let scene = Scene::new(json!({})).await;
    let (mut browser, shown) = scene.begin().await;
    for (name, mut message) in [("ocr", document()), ("liveness", person())] {
        let frame = Frame::of(&shown, name);
        message["onprem_params"] = json!({"case_id": frame.case, "token": frame.token});
        for (secret, status) in [("wrong", 401), (SECRET, 200)] {
            let path = format!("/realms/r/identity-verification/{name}/callback?secret={secret}");
            let told = scene.site.http.post(scene.site.at(&path)).json(&message).send().await.unwrap();
            assert_eq!(told.status(), status, "{name} {secret}");
        }
    }
    let shown = browser.answer(&shown, CAPTURE).await;
    assert_eq!(page_of(&shown), "sequent-scan-confirmation", "{shown:?}");
}

/// The most memory that this process has had, in KiB.
#[cfg(target_os = "linux")]
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:")).unwrap();
    line.trim().trim_end_matches(" kB").parse().unwrap()
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn messages_are_only_taken_apart_for_the_scanner() {
    let scene = Scene::new(json!({})).await;
    let url = scene.site.at("/realms/other/identity-verification/ocr/callback?secret=x");
    let tell = |body: String| scene.site.http.post(&url).body(body).send();
    assert_eq!(tell("{}".to_owned()).await.unwrap().status(), 401);
    // Small parts, each of which would need much more memory than it has letters.
    let parts = vec![r#"{"":0}"#; 4 * 1024 * 1024 / 7].join(",");
    let before = peak();
    for body in [format!("[{parts}]"), format!(r#"{{"onprem_params":{{"token":"wrong"}},"scan":[{parts}]}}"#)] {
        assert_eq!(tell(body).await.unwrap().status(), 401);
    }
    let more = (peak() - before) / 1024;
    assert!(more < 64, "{more} MiB");
}

#[tokio::test]
async fn photos_of_people_have_a_limit() {
    let scene = Scene::new(json!({"holding-photo": "REQUIRED"})).await;
    let (_, shown) = scene.begin().await;
    let holding = &shown.page["widget"]["data"]["holding"];
    let url = Url::parse(&scene.site.url).unwrap().join(holding["url"].as_str().unwrap()).unwrap();
    let token = holding["token"].as_str().unwrap();
    let jpeg = [&[0xff, 0xd8, 0xff, 0xe0][..], &[0; 64]].concat();
    for (token, body, status) in [
        ("wrong", jpeg.clone(), 401),
        (token, Vec::new(), 400),
        (token, b"<svg/>".to_vec(), 415),
        (token, vec![0xff; 8 * 1024 * 1024 + 1], 413),
        (token, jpeg, 200),
    ] {
        let size = body.len();
        let answer = scene.site.http.put(url.clone()).header("X-Capture-Token", token).body(body).send().await.unwrap();
        assert_eq!(answer.status(), status, "{size}");
    }
}
