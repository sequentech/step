// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Realistic-frame harness (synthetic only): puts a synthetic PH passport fixture into a
//! camera-like scene (background, perspective, 40-90% width, portrait/landscape, soft focus,
//! sensor noise, phone sharpening, JPEG) at real device sizes, runs the pipeline and prints
//! tier, reasons, middle name and total time per frame, then a tier table.
//! `cargo run --release --example realframes -- [out_dir]`

use image::{Rgb, RgbImage};
use imageproc::geometric_transformations::{warp_into, Interpolation, Projection};
use std::collections::BTreeMap;
use viz_ocr::api::ReadRequest;

const SIZES: [(u32, u32); 7] = [
    (720, 1280),
    (1080, 1920),
    (1280, 720),
    (1936, 2592),
    (2160, 3264),
    (3840, 2160),
    (2032, 1524),
];

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// One realistic frame. `frac` = passport width / frame width; `soft` = blur sigma at
/// 1000 px passport width; `q` = JPEG quality.
pub fn frame(
    src: &RgbImage,
    (fw, fh): (u32, u32),
    frac: f32,
    soft: f32,
    q: u8,
    seed: u64,
) -> Vec<u8> {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut bg = RgbImage::from_fn(fw, fh, |x, y| {
        let v = 90.0 + 50.0 * ((x as f32 / 97.0).sin() * (y as f32 / 131.0).cos());
        Rgb([v as u8, (v * 0.9) as u8, (v * 0.8) as u8])
    });
    let pw = fw as f32 * frac;
    let ph = pw * src.height() as f32 / src.width() as f32;
    let ph = ph.min(fh as f32 * 0.95);
    let pw = ph * src.width() as f32 / src.height() as f32;
    let (cx, cy) = (
        fw as f32 / 2.0 + (r.f() - 0.5) * 0.1 * fw as f32,
        fh as f32 / 2.0 + (r.f() - 0.5) * 0.1 * fh as f32,
    );
    let j = |s: f32, r: &mut Rng| (r.f() - 0.5) * s;
    let k = 0.06 * pw;
    let dst = [
        (cx - pw / 2.0 + j(k, &mut r), cy - ph / 2.0 + j(k, &mut r)),
        (cx + pw / 2.0 + j(k, &mut r), cy - ph / 2.0 + j(k, &mut r)),
        (cx + pw / 2.0 + j(k, &mut r), cy + ph / 2.0 + j(k, &mut r)),
        (cx - pw / 2.0 + j(k, &mut r), cy + ph / 2.0 + j(k, &mut r)),
    ];
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let p = Projection::from_control_points([(0.0, 0.0), (sw, 0.0), (sw, sh), (0.0, sh)], dst)
        .expect("projection");
    let mut warped = RgbImage::new(fw, fh);
    warp_into(
        src,
        &p,
        Interpolation::Bilinear,
        Rgb([0, 0, 0]),
        &mut warped,
    );
    // Composite with a mask warped the same way.
    let mask = image::GrayImage::from_pixel(src.width(), src.height(), image::Luma([255]));
    let mut wm = image::GrayImage::new(fw, fh);
    warp_into(
        &mask,
        &p,
        Interpolation::Bilinear,
        image::Luma([0]),
        &mut wm,
    );
    for (x, y, px) in bg.enumerate_pixels_mut() {
        let a = wm.get_pixel(x, y)[0] as f32 / 255.0;
        let w = warped.get_pixel(x, y);
        for c in 0..3 {
            px[c] = (px[c] as f32 * (1.0 - a) + w[c] as f32 * a) as u8;
        }
    }
    // Soft focus scaled with the passport size, sensor noise, phone sharpening.
    let sigma = (soft * pw / 1000.0).max(0.4);
    let blurred = imageproc::filter::gaussian_blur_f32(&bg, sigma);
    let sharp_src = imageproc::filter::gaussian_blur_f32(&blurred, sigma * 2.0);
    let mut out = blurred.clone();
    for (x, y, px) in out.enumerate_pixels_mut() {
        let b = blurred.get_pixel(x, y);
        let s = sharp_src.get_pixel(x, y);
        let n = (r.f() - 0.5) * 18.0;
        for c in 0..3 {
            let v = b[c] as f32 + 0.8 * (b[c] as f32 - s[c] as f32) + n;
            px[c] = v.clamp(0.0, 255.0) as u8;
        }
    }
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q)
        .encode_image(&out)
        .expect("jpeg");
    buf
}

/// The harness set: every device size x passport width x softness.
pub fn frames(src: &RgbImage) -> Vec<(String, Vec<u8>)> {
    let mut v = Vec::new();
    let mut seed = 1u64;
    for &sz in &SIZES {
        for &frac in &[0.45f32, 0.7, 0.9] {
            for &soft in &[1.0f32, 2.2] {
                seed += 1;
                v.push((
                    format!("{}x{}_w{:.0}_s{:.1}", sz.0, sz.1, frac * 100.0, soft),
                    frame(src, sz, frac, soft, 72, seed),
                ));
            }
        }
    }
    v
}

fn main() -> anyhow::Result<()> {
    viz_ocr::pipeline::init()?;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let src = image::open(dir.join("ph_middle_720p.jpg"))?.into_rgb8();
    let out = std::env::args().nth(1);
    let req = ReadRequest {
        document_type: Some("philippinePassport".into()),
        image: String::new(),
        expect: None,
        fields: Some(vec!["middle_name".into()]),
    };
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut times: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut wrong = 0;
    // Frames from `out_dir` when it already holds them (same frames for the Python side),
    // else generated (and written there when given).
    let mut set: Vec<(String, Vec<u8>)> = Vec::new();
    if let Some(o) = &out {
        let mut names: Vec<_> = std::fs::read_dir(o)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
            .collect();
        names.sort();
        for p in names {
            set.push((
                p.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                std::fs::read(&p)?,
            ));
        }
    }
    if set.is_empty() {
        set = frames(&src);
        if let Some(o) = &out {
            for (name, jpg) in &set {
                std::fs::write(format!("{o}/{name}.jpg"), jpg)?;
            }
        }
    }
    if std::env::var("REALFRAMES_GEN_ONLY").is_ok() {
        return Ok(());
    }
    for (name, jpg) in set {
        let r = viz_ocr::pipeline::run(&req, &jpg);
        let mid = r
            .fields
            .get("middle_name")
            .and_then(|f| f.folded.clone())
            .unwrap_or_default();
        if r.tier == "A" && mid != "SANTOS" {
            wrong += 1;
        }
        let t = r.timings_ms.get("total").copied().unwrap_or(0);
        println!(
            "{name:28} tier {} middle {:10} {:5}ms {:?} {:?}",
            r.tier, mid, t, r.reasons, r.timings_ms
        );
        *tally.entry(r.tier.clone()).or_default() += 1;
        times
            .entry(name.split('_').next().unwrap_or("").to_string())
            .or_default()
            .push(t);
    }
    println!("tiers {tally:?}  tier-A wrong middle {wrong}");
    for (k, mut v) in times {
        v.sort();
        println!(
            "{k:10} p50 {}ms p95 {}ms",
            v[v.len() / 2],
            v[(v.len() * 95 / 100).min(v.len() - 1)]
        );
    }
    Ok(())
}
