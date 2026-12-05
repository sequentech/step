// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! viz-ocr: reads the printed (VIZ) middle name on Philippine passports.
//!
//! Pipeline: decode → quality (blur, glare) → MRZ locate on a downscaled copy →
//! rectify to the ID-3 page (MRZ similarity) cropped from the full-resolution
//! original → PP-OCR detect + recognise → MRZ read (raw/CLAHE/sharp, check digits,
//! line-1 filler noise) → anchor on the MRZ names (middle name = labelled value or
//! the line under the given names) → re-read from native pixels and vote
//! (raw + CLAHE) → normalise → tier.

pub mod anchor;
pub mod api;
pub mod imgops;
pub mod morph;
pub mod mrz;
pub mod ocr;
pub mod pipeline;
pub mod reread;
pub mod server;
pub mod text;
pub mod tier;
