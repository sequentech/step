// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! End-to-end: POST /v1/read on the synthetic fixtures (tests/fixtures, made with
//! the Python synth.py; no real data).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;
use viz_ocr::server::{router, AppState};

fn app() -> axum::Router {
    viz_ocr::pipeline::init().expect("models (run scripts/fetch-models.sh models)");
    router(AppState {
        gate: Arc::new(tokio::sync::Semaphore::new(1)),
    })
}

fn truth() -> Value {
    serde_json::from_str(include_str!("fixtures/truth.json")).expect("truth")
}

async fn post(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    let req = Request::post("/v1/read")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("req");
    let resp = app.clone().oneshot(req).await.expect("resp");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn read_fixture(app: &axum::Router, name: &str) -> Value {
    let t = &truth()[name];
    let img = std::fs::read(format!(
        "{}/tests/fixtures/{name}.jpg",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let body = json!({
        "document_type": "philippinePassport",
        "image": base64::engine::general_purpose::STANDARD.encode(img),
        "expect": {"surname": t["surname"], "given_names": t["given_names"],
                   "date_of_birth": t["date_of_birth"], "document_number": t["document_number"]},
        "fields": ["middle_name"],
    });
    let (st, v) = post(app, body).await;
    assert_eq!(st, StatusCode::OK, "{name}");
    eprintln!(
        "{name}: tier {} middle {} reasons {} total {}ms",
        v["tier"], v["fields"]["middle_name"], v["reasons"], v["timings_ms"]["total"]
    );
    v
}

fn fold(s: &str) -> String {
    s.replace('Ñ', "N")
}

/// Never confidently wrong: a value at tier A or B must be the printed one (folded).
fn never_wrong(name: &str, v: &Value) {
    let t = &truth()[name];
    let mid = &v["fields"]["middle_name"];
    let tier = v["tier"].as_str().unwrap_or("C");
    if tier == "A" || tier == "B" {
        if mid["present"] == json!(true) {
            assert_eq!(
                mid["folded"].as_str().map(fold),
                Some(fold(t["middle_name"].as_str().unwrap_or(""))),
                "{name}: wrong value at tier {tier}"
            );
        }
        if mid["present"] == json!(false) {
            assert_eq!(
                t["middle_name"],
                json!(""),
                "{name}: absent at tier {tier} but the page has one"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn e2e_fixtures() {
    let app = app();
    let names = [
        "ph_middle_720p",
        "ph_empty_middle_720p",
        "esp_720p",
        "ph_enye_720p",
        "ph_glare_720p",
        "ph_middle_4k",
        "ph_nolabel_shift_720p",
        "ph_nolabel_sepK_720p",
        "ph_nolabel_sepC_720p",
        "ph_nolabel_empty_720p",
        "ph_nolabel_norow_shift_720p",
        "ph_no_middle_row_720p",
    ];
    let mut res = std::collections::BTreeMap::new();
    for n in names {
        let v = read_fixture(&app, n).await;
        never_wrong(n, &v);
        res.insert(n, v);
    }
    let mid = |n: &str| res[n]["fields"]["middle_name"].clone();
    // with a middle name
    assert_eq!(mid("ph_middle_720p")["present"], json!(true));
    assert_eq!(mid("ph_middle_720p")["value"], json!("SANTOS"));
    assert_ne!(res["ph_middle_720p"]["tier"], json!("C"));
    assert_eq!(mid("ph_middle_4k")["value"], json!("DE LEON"));
    // without
    assert_eq!(mid("ph_empty_middle_720p")["present"], json!(false));
    assert_eq!(mid("ph_empty_middle_720p")["value"], json!(""));
    // ESP: not applicable
    assert_eq!(res["esp_720p"]["tier"], json!("C"));
    assert_eq!(mid("esp_720p")["present"], Value::Null);
    assert!(res["esp_720p"]["reasons"]
        .as_array()
        .is_some_and(|r| r.contains(&json!("not_applicable"))));
    // Ñ: never tier A from a restored tilde; folded form right
    assert_eq!(mid("ph_enye_720p")["folded"], json!("PENALOSA"));
    assert_ne!(res["ph_enye_720p"]["tier"], json!("A"));
    // keystone shift without labels: still found
    assert_eq!(mid("ph_nolabel_shift_720p")["value"], json!("SANTOS"));
    // unsplit MRZ line 1: found, never A
    for n in ["ph_nolabel_sepK_720p", "ph_nolabel_sepC_720p"] {
        assert_eq!(mid(n)["value"], json!("SANTOS"), "{n}");
        assert_ne!(res[n]["tier"], json!("A"), "{n}");
    }
    // never invent: tier C, no value
    for n in [
        "ph_nolabel_empty_720p",
        "ph_nolabel_norow_shift_720p",
        "ph_no_middle_row_720p",
    ] {
        assert_eq!(res[n]["tier"], json!("C"), "{n}");
        assert_ne!(mid(n)["present"], json!(true), "{n}");
    }
}

#[tokio::test]
async fn bad_requests() {
    let app = app();
    let req = Request::post("/v1/read")
        .header("content-type", "application/json")
        .body(Body::from("{nope"))
        .expect("req");
    assert_eq!(
        app.clone().oneshot(req).await.expect("r").status(),
        StatusCode::BAD_REQUEST
    );
    let (st, _) = post(&app, json!({"image": "***not base64***"})).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    // decodable base64, not an image: 200 / tier C
    let (st, v) = post(
        &app,
        json!({"document_type": "philippinePassport", "image": "aGVsbG8="}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["tier"], json!("C"));
    assert_eq!(v["fields"]["middle_name"]["present"], Value::Null);
    // non-PHL document type
    let (st, v) = post(
        &app,
        json!({"document_type": "spanishPassport", "image": "aGVsbG8="}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(v["reasons"]
        .as_array()
        .is_some_and(|r| r.contains(&json!("not_applicable"))));
    let req = Request::get("/healthz").body(Body::empty()).expect("req");
    assert_eq!(
        app.clone().oneshot(req).await.expect("r").status(),
        StatusCode::OK
    );
}
