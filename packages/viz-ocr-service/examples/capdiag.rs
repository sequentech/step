// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Anonymised run over a captures folder (`<dir>/<id>/input.jpg`, read in place): prints
//! only the capture id, size, tier, middle-name presence, reason tokens, ms and a digest
//! of the answer. Never prints names, numbers, dates or images.
//! `cargo run --release --example capdiag -- <dir>`
//! `CAPDIAG_ROTATE=90|180|270` turns each capture clockwise (in memory) before the run, to
//! check that the orientation search gives the same answer as on the capture as taken.
//! `CAPDIAG_ENCODE=stored|jpeg95|png` says how each capture reaches the run, see [`Encode`].
//! `CAPDIAG_TIME=service|untimed` keeps the service's budgets and deadline, or lifts them,
//! see [`Time`].

use image::{ImageDecoder, ImageEncoder};
use viz_ocr::api::ReadRequest;

/// Turns accepted by `CAPDIAG_ROTATE` (degrees clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    None,
    Cw90,
    Half,
    Cw270,
}

impl std::str::FromStr for Turn {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s {
            "" | "0" => Ok(Self::None),
            "90" => Ok(Self::Cw90),
            "180" => Ok(Self::Half),
            "270" => Ok(Self::Cw270),
            _ => anyhow::bail!("CAPDIAG_ROTATE must be 0, 90, 180 or 270"),
        }
    }
}

/// How each capture reaches the run (`CAPDIAG_ENCODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encode {
    /// As stored; a turned capture is written as a JPEG at quality 95.
    Stored,
    /// Every capture, turned or not, written as a JPEG at quality 95: the capture as taken
    /// with the same encoding loss as a turned one.
    Jpeg95,
    /// Every capture written as a PNG, so a turn loses nothing.
    Png,
}

impl std::str::FromStr for Encode {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s {
            "" | "stored" => Ok(Self::Stored),
            "jpeg95" => Ok(Self::Jpeg95),
            "png" => Ok(Self::Png),
            _ => anyhow::bail!("CAPDIAG_ENCODE must be stored, jpeg95 or png"),
        }
    }
}

/// Time limits of each read (`CAPDIAG_TIME`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Time {
    /// The service's stage budgets and deadline.
    Service,
    /// No budget or deadline cuts a read short: equal pixels give equal answers, whatever
    /// the load on the host.
    Untimed,
}

impl std::str::FromStr for Time {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s {
            "" | "service" => Ok(Self::Service),
            "untimed" => Ok(Self::Untimed),
            _ => anyhow::bail!("CAPDIAG_TIME must be service or untimed"),
        }
    }
}

impl Time {
    fn config(self) -> viz_ocr::pipeline::Config {
        let cfg = viz_ocr::pipeline::Config::default();
        match self {
            Self::Service => cfg,
            Self::Untimed => viz_ocr::pipeline::Config {
                deadline_ms: 600_000,
                mrz_read_budget_ms: 600_000,
                mrz_locate_budget_ms: 600_000,
                ..cfg
            },
        }
    }
}

/// The capture turned as asked (EXIF orientation applied first) and encoded as asked.
fn turned(bytes: Vec<u8>, turn: Turn, encode: Encode) -> anyhow::Result<Vec<u8>> {
    if turn == Turn::None && encode == Encode::Stored {
        return Ok(bytes);
    }
    let mut dec = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = dec.orientation()?;
    let mut img = image::DynamicImage::from_decoder(dec)?;
    img.apply_orientation(orientation);
    let img = match turn {
        Turn::Cw90 => img.rotate90(),
        Turn::Half => img.rotate180(),
        Turn::Cw270 => img.rotate270(),
        Turn::None => img,
    };
    let img = img.into_rgb8();
    let mut out = Vec::new();
    match encode {
        Encode::Png => image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        )
        .write_image(
            &img,
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )?,
        Encode::Stored | Encode::Jpeg95 => {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&img)?
        }
    }
    Ok(out)
}

/// Edit distance from `pat` to the closest substring of `text` (Sellers).
fn substring_distance(pat: &[char], text: &str) -> usize {
    let mut prev: Vec<usize> = (0..=pat.len()).collect();
    let mut best = pat.len();
    for c in text.chars() {
        let mut cur = vec![0; pat.len() + 1];
        for i in 1..=pat.len() {
            let sub = prev[i - 1] + usize::from(pat[i - 1] != c);
            cur[i] = sub.min(prev[i] + 1).min(cur[i - 1] + 1);
        }
        best = best.min(cur[pat.len()]);
        prev = cur;
    }
    best
}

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
    let turn: Turn = std::env::var("CAPDIAG_ROTATE")
        .unwrap_or_default()
        .parse()?;
    let encode: Encode = std::env::var("CAPDIAG_ENCODE")
        .unwrap_or_default()
        .parse()?;
    let cfg = std::env::var("CAPDIAG_TIME")
        .unwrap_or_default()
        .parse::<Time>()?
        .config();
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
        let bytes = turned(bytes, turn, encode)?;
        eprintln!("diag id {id}");
        let r = viz_ocr::pipeline::run_with(cfg.clone(), &req, &bytes);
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
        let py_lines: Option<Vec<String>> = std::fs::read(format!("{dir}/{id}/result.json"))
            .ok()
            .and_then(|x| serde_json::from_slice::<serde_json::Value>(&x).ok())
            .and_then(|v| v["lines"].as_array().cloned())
            .map(|ls| {
                ls.iter()
                    .map(|l| fold(l["text"].as_str().unwrap_or("")))
                    .collect()
            });
        let in_py_lines = match (&rs, &py_lines) {
            (Some(b), Some(ls)) if !b.is_empty() => {
                let b = fold(b);
                if ls.iter().any(|l| l.contains(&b)) {
                    "T"
                } else {
                    "F"
                }
            }
            _ => "-",
        };
        // How far the Rust middle name is from the closest stretch of a Python VIZ OCR
        // line (edits, letters only): a number only.
        let py_dist = match (&rs, &py_lines) {
            (Some(b), Some(ls)) if !b.is_empty() => {
                let b: Vec<char> = fold(b).chars().collect();
                ls.iter()
                    .map(|l| substring_distance(&b, l))
                    .min()
                    .map_or("-".to_string(), |d| format!("{d}/{}", b.len()))
            }
            _ => "-".to_string(),
        };
        // Digest of the answer without its timings and the pipeline identity: equal digests
        // mean equal answers, also between builds, and nothing of the answer is printed.
        let ans = {
            use sha2::Digest;
            let mut v = serde_json::to_value(&r)?;
            if let Some(o) = v.as_object_mut() {
                o.remove("timings_ms");
                o.remove("pipeline");
            }
            let d = sha2::Sha256::digest(v.to_string().as_bytes());
            d.iter()
                .take(6)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let laps: Vec<String> = r
            .timings_ms
            .iter()
            .filter(|(k, _)| k.as_str() != "total")
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!(
            "{id} {}x{} tier {} present {:?} {}ms read {}ms {} laps {} py_eq {py_eq} in_py_lines {in_py_lines} py_dist {py_dist} ans {ans}",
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
