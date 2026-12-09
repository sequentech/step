// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Latency on the synthetic fixtures (one worker, `VIZ_OCR_THREADS` intra-op
//! threads, default 2): `cargo run --release --example bench -- [rounds]`.

use viz_ocr::api::ReadRequest;

fn main() -> anyhow::Result<()> {
    let rounds: usize = std::env::args()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    viz_ocr::pipeline::init()?;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut all = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jpg"))
        .collect();
    names.sort();
    for p in &names {
        let bytes = std::fs::read(p)?;
        let req = ReadRequest {
            document_type: Some("philippinePassport".into()),
            image: String::new(),
            expect: None,
            fields: None,
        };
        let mut ts = Vec::new();
        for _ in 0..rounds {
            let r = viz_ocr::pipeline::run(&req, &bytes);
            ts.push(r.timings_ms["total"]);
        }
        ts.sort_unstable();
        let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("?");
        eprintln!(
            "{name:32} p50 {:5} ms  min {:5} ms",
            ts[ts.len() / 2],
            ts[0]
        );
        all.extend(ts);
    }
    all.sort_unstable();
    eprintln!(
        "ALL p50 {} ms  p90 {} ms  n={}",
        all[all.len() / 2],
        all[all.len() * 9 / 10],
        all.len()
    );
    Ok(())
}
