// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Developer probe: detector boxes and timings on one synthetic image.
//! `cargo run --release --example probe -- tests/fixtures/ph_middle_720p.jpg`

use std::time::Instant;
use viz_ocr::ocr::{DetParams, Engine};

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: probe <image>"))?;
    let img = image::open(&path)?.into_rgb8();
    let mut eng = Engine::load(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models"),
        2,
    )?;
    for _ in 0..2 {
        let t = Instant::now();
        let boxes = eng.detect(
            &img,
            DetParams {
                min_side: 640,
                max_side: 1280,
                ..DetParams::default()
            },
        )?;
        eprintln!("det {} boxes in {:?}", boxes.len(), t.elapsed());
        for b in boxes.iter().take(40) {
            let (x, y, w, h) = b.aabb();
            let crop = image::imageops::crop_imm(
                &img,
                x.max(0.0) as u32,
                y.max(0.0) as u32,
                w as u32,
                h as u32,
            )
            .to_image();
            let t = Instant::now();
            let r = eng.recognise(&crop)?;
            eprintln!(
                "  box c=({:.0},{:.0}) w={:.0} h={:.0} a={:.1} s={:.2} -> {:?} {:.2} ({:?})",
                b.cx,
                b.cy,
                b.w,
                b.h,
                b.angle,
                b.score,
                r.text,
                r.conf,
                t.elapsed()
            );
        }
    }
    Ok(())
}
