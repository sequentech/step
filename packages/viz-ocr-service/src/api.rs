// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Contract types for `POST /v1/read` (viz-ocr v1 shared contract).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// MRZ fields the caller already has (from Scanovate); any may be missing.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Expect {
    /// Surname.
    pub surname: Option<String>,
    /// Given names.
    pub given_names: Option<String>,
    /// YYMMDD.
    pub date_of_birth: Option<String>,
    /// Document number.
    pub document_number: Option<String>,
}

/// Request body.
#[derive(Debug, Clone, Deserialize)]
pub struct ReadRequest {
    /// e.g. `philippinePassport`.
    #[serde(default)]
    pub document_type: Option<String>,
    /// Base64 JPEG/PNG.
    pub image: String,
    /// Known MRZ fields.
    #[serde(default)]
    pub expect: Option<Expect>,
    /// Requested fields (only `middle_name` in v1).
    #[serde(default)]
    pub fields: Option<Vec<String>>,
}

/// One field result.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FieldOut {
    /// Printed form (keeps Ñ), uppercase NFKC; "" when absent; null when uncertain.
    pub value: Option<String>,
    /// ASCII-folded form.
    pub folded: Option<String>,
    /// true = printed and read; false = clearly none; null = uncertain.
    pub present: Option<bool>,
    /// 0..1.
    pub confidence: f64,
}

/// Calibration distance for one MRZ name.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Distance {
    /// Edit distance between the MRZ name and the printed name (null when not found).
    pub distance: Option<usize>,
}

/// Image facts.
#[derive(Debug, Clone, Serialize, Default)]
pub struct ImageOut {
    /// Cap height of the middle-name letters in native pixels.
    pub cap_height_px: Option<f64>,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// Pipeline identity.
#[derive(Debug, Clone, Serialize)]
pub struct PipelineOut {
    /// `viz-ocr-rs <version>`.
    pub version: String,
    /// sha256 of the effective configuration (and models).
    pub config_sha256: String,
}

/// Response body.
#[derive(Debug, Clone, Serialize)]
pub struct ReadResponse {
    /// A, B or C.
    pub tier: String,
    /// Machine-readable reasons (no PII).
    pub reasons: Vec<String>,
    /// Requested fields.
    pub fields: BTreeMap<String, FieldOut>,
    /// `surname` / `given_names` distances.
    pub calibration: BTreeMap<String, Distance>,
    /// Image facts.
    pub image: ImageOut,
    /// Stage timings; `total` always present.
    pub timings_ms: BTreeMap<String, u64>,
    /// Pipeline identity.
    pub pipeline: PipelineOut,
}

impl FieldOut {
    /// Uncertain (tier C).
    pub fn uncertain() -> Self {
        Self {
            value: None,
            folded: None,
            present: None,
            confidence: 0.0,
        }
    }
}
