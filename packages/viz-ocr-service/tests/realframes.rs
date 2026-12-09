// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Regression on realistic synthetic camera frames (tests/fixtures/realframes, made by
//! `examples/realframes.rs` from the synthetic ph_middle_720p fixture: scene, perspective,
//! soft focus, noise, phone sharpening, JPEG). The Python reference rates these A/B.
//! Asserts a tier floor and that no A/B answer carries a wrong middle name.

use viz_ocr::api::ReadRequest;

/// Minimum number of frames at tier A or B (raise it as the port catches up).
const FLOOR_AB: usize = 4;

#[test]
fn realframes_tier_floor() {
    // Accuracy only: a loaded CI host must not turn this into a timing test.
    std::env::set_var("VIZ_OCR_DEADLINE_MS", "60000");
    viz_ocr::pipeline::init().expect("init");
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/realframes");
    let req = ReadRequest {
        document_type: Some("philippinePassport".into()),
        image: String::new(),
        expect: None,
        fields: Some(vec!["middle_name".into()]),
    };
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
        .collect();
    names.sort();
    assert!(!names.is_empty());
    let mut ab = 0;
    for p in &names {
        let r = viz_ocr::pipeline::run(&req, &std::fs::read(p).expect("read"));
        let mid = r.fields.get("middle_name");
        eprintln!(
            "{}: tier {} middle {:?} reasons {:?}",
            p.display(),
            r.tier,
            mid.and_then(|f| f.folded.clone()),
            r.reasons
        );
        if r.tier == "A" || r.tier == "B" {
            ab += 1;
            let m = mid.expect("middle_name field");
            if m.present == Some(true) {
                assert_eq!(
                    m.folded.as_deref(),
                    Some("SANTOS"),
                    "{}: wrong middle name at tier {}",
                    p.display(),
                    r.tier
                );
            }
            assert_ne!(
                m.present,
                Some(false),
                "{}: absent at tier {} but the page has one",
                p.display(),
                r.tier
            );
        }
    }
    assert!(
        ab >= FLOOR_AB,
        "tier A/B on {ab} of {} realistic frames, floor {FLOOR_AB}",
        names.len()
    );
}
