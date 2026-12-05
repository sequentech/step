// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Anonymised run over a captures folder (`<dir>/<id>/input.jpg`, read in place): prints
//! only the capture id, size, tier, middle-name presence, reason tokens and ms. Never
//! prints names, numbers, dates or images. `cargo run --release --example capdiag -- <dir>`

use viz_ocr::api::ReadRequest;

fn main() -> anyhow::Result<()> {
    viz_ocr::pipeline::init()?;
    let dir = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: capdiag <dir>"))?;
    let skip: Vec<String> = std::env::var("CAPDIAG_SKIP")
        .unwrap_or_default()
        .split(',')
        .map(str::to_string)
        .collect();
    // CAPDIAG_IDS=a,b: only these ids (substring match), for short loops.
    let only: Vec<String> = std::env::var("CAPDIAG_IDS")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let mut ids: Vec<_> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let req = ReadRequest {
        document_type: Some("philippinePassport".into()),
        image: String::new(),
        expect: None,
        fields: Some(vec!["middle_name".into()]),
    };
    let mut tally = std::collections::BTreeMap::<String, usize>::new();
    let mut ms = Vec::new();
    for id in ids {
        if skip.contains(&id) || (!only.is_empty() && !only.iter().any(|o| id.contains(o))) {
            continue;
        }
        let Ok(bytes) = std::fs::read(format!("{dir}/{id}/input.jpg")) else {
            continue;
        };
        eprintln!("diag id {id}");
        let r = viz_ocr::pipeline::run(&req, &bytes);
        let present = r.fields.get("middle_name").and_then(|f| f.present);
        let t = r.timings_ms.get("total").copied().unwrap_or(0);
        // Agreement with the stored Python result's middle name (boolean only; '-' when
        // either side has no present value).
        let py: Option<String> = std::fs::read(format!("{dir}/{id}/result.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| {
                (v["fields_detail"]["middle_name"]["present"] == true)
                    .then(|| {
                        v["fields_detail"]["middle_name"]["folded"]
                            .as_str()
                            .map(str::to_string)
                    })
                    .flatten()
            });
        let rs = r
            .fields
            .get("middle_name")
            .filter(|f| f.present == Some(true))
            .and_then(|f| f.folded.clone());
        let py_eq = match (&py, &rs) {
            (Some(a), Some(b)) => {
                if a == b {
                    "T"
                } else {
                    "F"
                }
            }
            _ => "-",
        };
        // Evidence when the Python result has no present value: does the Rust middle name
        // appear (folded, letters only) in a Python VIZ OCR line? Boolean only.
        let fold = |t: &str| -> String {
            t.chars()
                .filter(char::is_ascii_alphabetic)
                .map(|c| c.to_ascii_uppercase())
                .collect()
        };
        let in_py_lines = match &rs {
            Some(b) if !b.is_empty() => std::fs::read(format!("{dir}/{id}/result.json"))
                .ok()
                .and_then(|x| serde_json::from_slice::<serde_json::Value>(&x).ok())
                .and_then(|v| v["lines"].as_array().cloned())
                .map(|ls| {
                    let b = fold(b);
                    if ls
                        .iter()
                        .any(|l| fold(l["text"].as_str().unwrap_or("")).contains(&b))
                    {
                        "T"
                    } else {
                        "F"
                    }
                })
                .unwrap_or("-"),
            _ => "-",
        };
        let laps: Vec<String> = r
            .timings_ms
            .iter()
            .filter(|(k, _)| k.as_str() != "total")
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!(
            "{id} {}x{} tier {} present {:?} {}ms read {}ms {} laps {} py_eq {py_eq} in_py_lines {in_py_lines}",
            r.image.width,
            r.image.height,
            r.tier,
            present,
            t,
            r.timings_ms.get("mrz_read").copied().unwrap_or(0),
            r.reasons.join(","),
            laps.join(",")
        );
        *tally.entry(r.tier).or_default() += 1;
        ms.push(t);
    }
    ms.sort();
    if !ms.is_empty() {
        println!(
            "tiers {tally:?} p50 {}ms p95 {}ms",
            ms[ms.len() / 2],
            ms[(ms.len() * 95 / 100).min(ms.len() - 1)]
        );
    }
    Ok(())
}
