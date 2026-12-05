// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Pipeline runner (skeleton: always tier C until the OCR stages land).

use crate::api::{Distance, FieldOut, ImageOut, PipelineOut, ReadRequest, ReadResponse};
use std::collections::BTreeMap;

/// Version string reported in responses.
pub const VERSION: &str = concat!("viz-ocr-rs ", env!("CARGO_PKG_VERSION"));

/// Run on decoded request bytes. Never panics on bad images: tier C.
pub fn run(_req: &ReadRequest, _bytes: &[u8]) -> ReadResponse {
    let mut fields = BTreeMap::new();
    fields.insert("middle_name".to_string(), FieldOut::uncertain());
    let mut calibration = BTreeMap::new();
    calibration.insert("surname".into(), Distance { distance: None });
    calibration.insert("given_names".into(), Distance { distance: None });
    let mut timings = BTreeMap::new();
    timings.insert("total".into(), 0);
    ReadResponse {
        tier: "C".into(),
        reasons: vec!["not_implemented".into()],
        fields,
        calibration,
        image: ImageOut::default(),
        timings_ms: timings,
        pipeline: PipelineOut { version: VERSION.into(), config_sha256: String::new() },
    }
}

/// Load models (no-op in the skeleton).
///
/// # Errors
/// When the models cannot be loaded.
pub fn init() -> anyhow::Result<()> {
    Ok(())
}

/// A tier-C response with one reason.
pub fn run_failed(req: &ReadRequest, reason: &str) -> ReadResponse {
    let mut r = run(req, &[]);
    r.reasons = vec![reason.to_string()];
    r
}
