// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The built-in default ballot_images template (meta#15683): every contest
//! page of every ballot gets a QR target the script finds, and the election
//! name and area print.
#![cfg(all(feature = "reports", feature = "default_features"))]

use sequent_core::services::reports::render_template_text;
use serde_json::{json, Map, Value};

const TEMPLATE: &str = include_str!(
    "../../../.devcontainer/minio/public-assets/ballot_images_user.hbs"
);

fn contest(name: &str) -> Value {
    json!({
        "contest": {"name": name, "election_event_id": "ev", "election_id": "el"},
        "decoded_choices": [], "undervotes": 0, "overvotes": 0,
        "sign_data": "s", "digital_signature": "d"
    })
}

fn render(alias: &str) -> String {
    let ballot = |id: &str| {
        json!({"id": id, "is_blank": false, "is_invalid": false,
               "contest_choices": [contest("Senate"), contest("Mayor")]})
    };
    let mut variables = Map::new();
    variables.insert(
        "data".into(),
        json!({
            "ballot_data": [ballot("b0"), ballot("b1")],
            "election_name": "General Election 2028",
            "election_alias": alias,
            "area": "District Nine",
            "election_annotations": {},
            "election_dates": {},
            "execution_annotations": {}
        }),
    );
    render_template_text(TEMPLATE, variables).unwrap()
}

#[test]
fn every_contest_page_of_every_ballot_has_the_qr_target_the_script_looks_up() {
    let html = render("");
    for ballot in 0..2 {
        for contest in 0..2 {
            let id = format!("id=\"qrcode-{contest}-{ballot}\"");
            assert_eq!(html.matches(&id).count(), 1, "{id} in {html}");
        }
    }
    assert!(html.contains("getElementById(`qrcode-${contest_index}-${index}`)"));
    assert!(html.contains("if (!qrcodeDiv) return;"));
}

#[test]
fn election_name_or_alias_and_area_print_on_every_page() {
    let html = render("");
    assert_eq!(html.matches("General Election 2028").count(), 4);
    assert_eq!(html.matches("District Nine").count(), 4);
    let html = render("GE28");
    assert_eq!(html.matches(">GE28<").count(), 4);
    assert!(!html.contains("General Election 2028"));
}
