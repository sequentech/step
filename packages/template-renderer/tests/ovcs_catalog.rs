// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! The OVCS catalog section: report types added after release/10.0.
use sequent_template_renderer::{assets, execute};
use serde_json::{json, Value};

fn section() -> Value {
    let catalog = execute(json!({"op": "catalog"}));
    assert_eq!(catalog["reports"].as_array().unwrap().len(), 28);
    let sections = catalog["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 1);
    sections[0].clone()
}

#[test]
fn ovcs_section_has_enrollment_status_configuration_report_and_vvpat() {
    let section = section();
    assert_eq!(section["id"], "ovcs");
    assert_eq!(section["release"], "ovcs");
    let reports = section["reports"].as_array().unwrap();
    let ids: Vec<_> = reports.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["enrollment_status", "configuration_report", "vvpat"]);
    for report in reports {
        assert_eq!(report["release"], "ovcs");
        assert_eq!(report["exportTarget"], "database");
        assert_eq!(
            report["templateType"],
            report["id"].as_str().unwrap().to_uppercase()
        );
    }
    let enrollment = &reports[0];
    assert!(enrollment["description"]
        .as_str()
        .unwrap()
        .contains("PQRI D.2"));
    assert!(enrollment["description"]
        .as_str()
        .unwrap()
        .contains("BB1 Validation Matrix"));
    let names: Vec<_> = enrollment["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["One Post", "All Posts"]);
    let configuration = &reports[1];
    assert!(configuration["description"]
        .as_str()
        .unwrap()
        .contains("Annex A D.1 3.3"));
    assert!(configuration["description"]
        .as_str()
        .unwrap()
        .contains("TOR 2.5.2.1"));
    let vvpat = &reports[2];
    let description = vvpat["description"].as_str().unwrap();
    assert!(description.contains("Annex A D.5 5.2"));
    assert!(description.contains("TOR 6.6.2"));
    let names: Vec<_> = vvpat["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["One Post", "All Posts", "Per country"]);
    // Condensed A4.
    assert_eq!(vvpat["configuration"]["pdf_options"]["paper_width"], 8.27);
    assert_eq!(vvpat["configuration"]["pdf_options"]["paper_height"], 11.69);
    assert_eq!(vvpat["sourceExact"], true);
}

#[test]
fn ovcs_samples_render() {
    for report in section()["reports"].as_array().unwrap() {
        for scenario in report["scenarios"].as_array().unwrap() {
            let result = execute(json!({
                "reportType": report["id"], "source": report["source"], "data": scenario["data"]
            }));
            let html = result["html"]
                .as_str()
                .unwrap_or_else(|| panic!("{} / {}: {result}", report["id"], scenario["name"]));
            let html = assets::detach(html).unwrap().0;
            let errors: Vec<_> = result["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["severity"] == "error")
                .collect();
            assert!(errors.is_empty(), "{}: {errors:?}", report["id"]);
            if report["id"] == "enrollment_status" {
                for text in [
                    "APPROVED",
                    "MANUAL VERIFICATION",
                    "DISAPPROVED",
                    "no-matching-voter",
                ] {
                    assert!(
                        html.contains(text),
                        "{} / {}: {text}",
                        report["id"],
                        scenario["name"]
                    );
                }
                assert_eq!(
                    html.contains("(All Posts)"),
                    scenario["name"] == "All Posts"
                );
            } else if report["id"] == "vvpat" {
                // One slip per ballot, in ballot order, no tracker or voter.
                let ballots = scenario["data"]["data"]["ballot_data"].as_array().unwrap();
                assert_eq!(
                    html.matches("class=\"vvpat-record\"").count(),
                    ballots.len()
                );
                let at: Vec<usize> = ballots
                    .iter()
                    .map(|b| {
                        html.find(&format!("data-ballot-id=\"{}\"", b["id"].as_str().unwrap()))
                            .unwrap()
                    })
                    .collect();
                assert!(at.windows(2).all(|w| w[0] < w[1]));
                assert!(html.contains("VOTER VERIFIED PAPER AUDIT TRAIL"));
                assert!(html.contains("SAMPLE, ALEX"));
                assert!(html.contains("ABSTENTION"));
                assert!(html.contains("NO VOTE"));
                assert!(html.contains("NULL BALLOT"));
                assert!(!html.to_lowercase().contains("tracker"));
            } else {
                assert!(html.contains("EMS-OV Configuration Report"));
                assert!(html.contains("event.zip"));
            }
        }
    }
}

#[test]
fn v10_export_emits_ovcs_database_rows() {
    for report in section()["reports"].as_array().unwrap() {
        let id = report["id"].as_str().unwrap();
        let output = execute(json!({
            "op":"export_v10", "reportType":id, "source":report["source"],
            "template":report["configuration"], "languages":["en"],
            "channels":{"document":true,"email":false,"sms":false},
            "metadata":{"alias":id,"tenant_id":"e978b418-b4ce-4e80-8d76-3c6d7bc78bca","type":id.to_uppercase(),"communication_method":"DOCUMENT","labels":"{}","annotations":"{}"},
        }));
        let csv = output["csv"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: {output}"));
        let rows = execute(json!({"op":"import_v10","csv":csv}))["rows"].clone();
        assert_eq!(rows.as_array().unwrap().len(), 1, "{id}");
        assert_eq!(rows[0]["metadata"]["type"], id.to_uppercase());
        assert_eq!(rows[0]["reportType"], id);
        let loop_over = if id == "vvpat" {
            "{{#each ballot_data}}"
        } else {
            "{{#each rows}}"
        };
        assert!(rows[0]["template"]["document"]
            .as_str()
            .unwrap()
            .contains(loop_over));
    }
}
