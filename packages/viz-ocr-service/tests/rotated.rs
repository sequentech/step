// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Orientation regression on the synthetic frames (tests/fixtures/realframes and the
//! ph_middle_720p fixture they come from), turned a quarter, a half and three quarters in
//! memory, with no EXIF orientation to undo it. A frame at tier A/B upright stays at A/B
//! turned, with the same middle name. A quarter turn used to spend the whole MRZ locate
//! budget at the wrong rotation and end with `mrz_not_found`.

use viz_ocr::api::ReadRequest;

/// Middle name on every frame (the realframes are made from ph_middle_720p).
const MIDDLE: &str = "SANTOS";

/// Clockwise turns applied to each frame.
#[derive(Debug, Clone, Copy)]
enum Turn {
    Quarter,
    Half,
    ThreeQuarters,
}

const TURNS: [Turn; 3] = [Turn::Quarter, Turn::Half, Turn::ThreeQuarters];

fn turned(img: &image::DynamicImage, turn: Turn) -> Vec<u8> {
    let t = match turn {
        Turn::Quarter => img.rotate90(),
        Turn::Half => img.rotate180(),
        Turn::ThreeQuarters => img.rotate270(),
    };
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92)
        .encode_image(&t.into_rgb8())
        .expect("encode");
    jpg
}

fn is_ab(tier: &str) -> bool {
    tier == "A" || tier == "B"
}

#[test]
fn turned_frames_read_as_upright() {
    // Accuracy only: a loaded CI host must not turn this into a timing test.
    std::env::set_var("VIZ_OCR_DEADLINE_MS", "60000");
    viz_ocr::pipeline::init().expect("init");
    let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut frames: Vec<_> = std::fs::read_dir(fixtures.join("realframes"))
        .expect("dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
        .collect();
    frames.sort();
    frames.push(fixtures.join("ph_middle_720p.jpg"));
    let req = ReadRequest {
        document_type: Some("philippinePassport".into()),
        image: String::new(),
        expect: None,
        fields: Some(vec!["middle_name".into()]),
    };
    let mut upright_ab = 0;
    for p in &frames {
        let bytes = std::fs::read(p).expect("read");
        let upright = viz_ocr::pipeline::run(&req, &bytes);
        if !is_ab(&upright.tier) {
            continue;
        }
        upright_ab += 1;
        let img = image::load_from_memory(&bytes).expect("decode");
        for turn in TURNS {
            let r = viz_ocr::pipeline::run(&req, &turned(&img, turn));
            let mid = r.fields.get("middle_name");
            eprintln!(
                "{} {turn:?}: tier {} middle {:?} reasons {:?}",
                p.display(),
                r.tier,
                mid.and_then(|f| f.folded.clone()),
                r.reasons
            );
            assert!(
                is_ab(&r.tier),
                "{} {turn:?}: tier {} {:?}, upright {}",
                p.display(),
                r.tier,
                r.reasons,
                upright.tier
            );
            let m = mid.expect("middle_name field");
            assert_ne!(m.present, Some(false), "{} {turn:?}: absent", p.display());
            if m.present == Some(true) {
                assert_eq!(
                    m.folded.as_deref(),
                    Some(MIDDLE),
                    "{} {turn:?}: wrong middle name at tier {}",
                    p.display(),
                    r.tier
                );
            }
        }
    }
    assert!(upright_ab > 0, "no frame at tier A/B upright");
}
