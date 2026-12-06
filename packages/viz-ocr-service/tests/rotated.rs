// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Orientation regression on the synthetic frames (tests/fixtures/realframes and the
//! ph_middle_720p fixture they come from), turned a quarter, a half and three quarters in
//! memory, with no EXIF orientation to undo it. A frame at tier A/B upright stays at A/B
//! turned, with the same middle name. A quarter turn used to spend the whole MRZ locate
//! budget at the wrong rotation and end with `mrz_not_found`.
//!
//! Upside down, a frame reads exactly as upright: the frame turns back and the MRZ search
//! starts again (`VIZ_OCR_UPSIDE_DOWN=search_again`), so with lossless PNG frames and no
//! time limits every answer matches the upright one, also on a frame larger than the
//! working copy. With `keep_band` the band found upside down is used and no second search
//! runs.

use viz_ocr::api::{ReadRequest, ReadResponse};
use viz_ocr::pipeline::{Config, UpsideDown};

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
    let cfg = || Config {
        deadline_ms: 60_000,
        ..Config::default()
    };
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
    let req = passport_request();
    let mut upright_ab = 0;
    for p in &frames {
        let bytes = std::fs::read(p).expect("read");
        let upright = viz_ocr::pipeline::run_with(cfg(), &req, &bytes);
        if !is_ab(&upright.tier) {
            continue;
        }
        upright_ab += 1;
        let img = image::load_from_memory(&bytes).expect("decode");
        for turn in TURNS {
            let r = viz_ocr::pipeline::run_with(cfg(), &req, &turned(&img, turn));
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

/// Lap present only when the frame turned upright was searched again.
const RELOCATE_LAP: &str = "mrz_relocate";

/// Fixtures with a Philippine MRZ, small enough for a few untimed reads each.
const UPSIDE_DOWN_FIXTURES: [&str; 3] = [
    "ph_middle_720p.jpg",
    "ph_enye_720p.jpg",
    "ph_empty_middle_720p.jpg",
];

fn passport_request() -> ReadRequest {
    ReadRequest {
        document_type: Some("philippinePassport".into()),
        image: String::new(),
        expect: None,
        fields: Some(vec!["middle_name".into()]),
    }
}

/// No stage budget or deadline cuts a read short, so equal pixels give equal answers.
fn untimed(upside_down: UpsideDown) -> Config {
    Config {
        deadline_ms: 600_000,
        mrz_read_budget_ms: 600_000,
        mrz_locate_budget_ms: 600_000,
        upside_down,
        ..Config::default()
    }
}

fn png(img: &image::DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode");
    out
}

/// The response without its timings.
fn answer(r: &ReadResponse) -> serde_json::Value {
    let mut v = serde_json::to_value(r).expect("json");
    v.as_object_mut().expect("object").remove("timings_ms");
    v
}

/// Scale of the frame made larger than the working copy (1280 px), so that the working
/// copy is a downscale, which groups pixels from the top left corner.
const LARGER: f32 = 1.55;

fn load(p: &std::path::Path) -> image::DynamicImage {
    image::load_from_memory(&std::fs::read(p).expect("read")).expect("decode")
}

/// The frames by name: the realframes, the fixtures, and the first fixture made larger.
fn upside_down_frames() -> Vec<(String, image::DynamicImage)> {
    let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut paths: Vec<_> = std::fs::read_dir(fixtures.join("realframes"))
        .expect("dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
        .collect();
    paths.sort();
    paths.extend(UPSIDE_DOWN_FIXTURES.iter().map(|f| fixtures.join(f)));
    let mut frames: Vec<_> = paths
        .iter()
        .map(|p| (p.display().to_string(), load(p)))
        .collect();
    let small = load(&fixtures.join(UPSIDE_DOWN_FIXTURES[0]));
    let (w, h) = (
        (small.width() as f32 * LARGER).round() as u32,
        (small.height() as f32 * LARGER).round() as u32,
    );
    frames.push((
        format!("{} x{LARGER}", UPSIDE_DOWN_FIXTURES[0]),
        small.resize_exact(w, h, image::imageops::FilterType::Triangle),
    ));
    frames
}

#[test]
fn upside_down_reads_exactly_as_upright() {
    viz_ocr::pipeline::init().expect("init");
    let req = passport_request();
    let mut relocated = 0;
    for (name, img) in upside_down_frames() {
        let upright =
            viz_ocr::pipeline::run_with(untimed(UpsideDown::SearchAgain), &req, &png(&img));
        let turned = viz_ocr::pipeline::run_with(
            untimed(UpsideDown::SearchAgain),
            &req,
            &png(&img.rotate180()),
        );
        eprintln!(
            "{name}: upright tier {} {:?}, upside down tier {} {:?}",
            upright.tier, upright.reasons, turned.tier, turned.reasons
        );
        assert!(
            !upright.timings_ms.contains_key(RELOCATE_LAP),
            "{name}: upright frame searched again"
        );
        if upright.reasons.iter().any(|r| r == "mrz_not_found") {
            continue;
        }
        assert!(
            turned.timings_ms.contains_key(RELOCATE_LAP),
            "{name}: upside-down frame not searched again"
        );
        relocated += 1;
        assert_eq!(answer(&turned), answer(&upright), "{name}");
    }
    assert!(relocated > 0, "no frame with an MRZ");
}

#[test]
fn keep_band_reads_upside_down_without_a_second_search() {
    viz_ocr::pipeline::init().expect("init");
    let req = passport_request();
    let img = load(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(UPSIDE_DOWN_FIXTURES[0]),
    );
    let r =
        viz_ocr::pipeline::run_with(untimed(UpsideDown::KeepBand), &req, &png(&img.rotate180()));
    eprintln!("keep_band: tier {} {:?}", r.tier, r.reasons);
    assert!(!r.timings_ms.contains_key(RELOCATE_LAP));
    assert!(is_ab(&r.tier), "tier {} {:?}", r.tier, r.reasons);
    let m = r.fields.get("middle_name").expect("middle_name field");
    assert_eq!(m.folded.as_deref(), Some(MIDDLE));
}
