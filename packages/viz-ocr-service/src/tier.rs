// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Tier rules (contract):
//!
//! * A: MRZ surname and given names equal the printed names (distance 0), check
//!   digits OK and DOB / document number equal to `expect`, two reads agree, min
//!   char confidence >= 0.90, letters >= 14 px, no glare. Also A for a confident
//!   "no middle name" (empty field under the label) under the same conditions.
//! * B: calibration distance <= 1 or confidence >= 0.75.
//! * C: anything else (uncertain, not applicable, errors).
//!
//! Caps to B: Ñ restored from a tilde mark, word spacing inferred from geometry,
//! name lines recovered from the VIZ (MRZ line 1 unsplit), MRZ names disagreeing
//! with `expect`.

/// Everything the tier depends on.
#[derive(Debug, Clone, Default)]
pub struct TierInput {
    /// Middle name present (Some(true)), absent (Some(false)) or uncertain.
    pub present: Option<bool>,
    /// Value non-empty (for present = true).
    pub has_value: bool,
    /// Surname distance.
    pub surname_distance: Option<usize>,
    /// Given names distance.
    pub given_distance: Option<usize>,
    /// All four MRZ check digits verify.
    pub checks_ok: bool,
    /// DOB / document number agree with `expect` (true when not provided).
    pub expect_ok: bool,
    /// MRZ names agree with `expect` names (true when not provided).
    pub expect_names_ok: bool,
    /// At least two of the reads agree.
    pub reads_agree: bool,
    /// Field confidence.
    pub conf: f64,
    /// Min character confidence of the winning reads.
    pub min_char_conf: f64,
    /// Native cap height of the middle-name letters (None when absent).
    pub cap_height_px: Option<f64>,
    /// Glare on/next to the field, or over the page.
    pub glare: bool,
    /// Ñ restored from a tilde mark.
    pub enye_restored: bool,
    /// Word spacing inferred from geometry.
    pub spacing_inferred: bool,
    /// Name lines recovered from the VIZ.
    pub names_from_viz: bool,
}

/// Thresholds.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TierParams {
    /// A: min confidence.
    pub a_conf: f64,
    /// A: min char confidence.
    pub a_char_conf: f64,
    /// A: min cap height (native px).
    pub a_cap_px: f64,
    /// B: min confidence.
    pub b_conf: f64,
    /// B: max calibration distance.
    pub b_distance: usize,
}

impl Default for TierParams {
    fn default() -> Self {
        Self {
            a_conf: 0.90,
            a_char_conf: 0.90,
            a_cap_px: 14.0,
            b_conf: 0.75,
            b_distance: 1,
        }
    }
}

/// Decide the tier; pushes reason codes (no PII).
pub fn decide(t: &TierInput, p: &TierParams, reasons: &mut Vec<String>) -> char {
    let dmax = match (t.surname_distance, t.given_distance) {
        (Some(a), Some(b)) => Some(a.max(b)),
        _ => None,
    };
    let names_exact = dmax == Some(0) && !t.names_from_viz;
    let common_a = names_exact && t.checks_ok && t.expect_ok && t.expect_names_ok && !t.glare;
    let mut tier = match t.present {
        None => 'C',
        Some(false) => {
            if common_a {
                'A'
            } else if t.checks_ok || dmax.is_some_and(|d| d <= p.b_distance) {
                'B'
            } else {
                'C'
            }
        }
        Some(true) if !t.has_value => 'C',
        Some(true) => {
            let big = t.cap_height_px.is_some_and(|c| c >= p.a_cap_px);
            if common_a
                && t.reads_agree
                && t.conf >= p.a_conf
                && t.min_char_conf >= p.a_char_conf
                && big
            {
                'A'
            } else if dmax.is_some_and(|d| d <= p.b_distance) || t.conf >= p.b_conf {
                'B'
            } else {
                'C'
            }
        }
    };
    if tier == 'A' && (t.enye_restored || t.spacing_inferred) {
        tier = 'B';
    }
    if tier != 'A' && t.present.is_some() {
        if dmax.is_none() {
            reasons.push("calibration_lines_not_found".into());
        } else if dmax != Some(0) {
            reasons.push("calibration_distance".into());
        }
        if t.names_from_viz {
            reasons.push("names_from_viz".into());
        }
        if !t.checks_ok {
            reasons.push("mrz_check_digits".into());
        }
        if !t.expect_ok || !t.expect_names_ok {
            reasons.push("expect_mismatch".into());
        }
        if t.glare {
            reasons.push("glare".into());
        }
        if t.present == Some(true) {
            if !t.reads_agree {
                reasons.push("reads_disagree".into());
            }
            if t.conf < p.a_conf || t.min_char_conf < p.a_char_conf {
                reasons.push("low_confidence".into());
            }
            if t.cap_height_px.is_none_or(|c| c < p.a_cap_px) {
                reasons.push("small_letters".into());
            }
            if t.enye_restored {
                reasons.push("enye_restored".into());
            }
            if t.spacing_inferred {
                reasons.push("spacing_inferred".into());
            }
        }
    }
    tier
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> TierInput {
        TierInput {
            present: Some(true),
            has_value: true,
            surname_distance: Some(0),
            given_distance: Some(0),
            checks_ok: true,
            expect_ok: true,
            expect_names_ok: true,
            reads_agree: true,
            conf: 0.97,
            min_char_conf: 0.95,
            cap_height_px: Some(20.0),
            ..Default::default()
        }
    }

    fn tier(t: &TierInput) -> char {
        decide(t, &TierParams::default(), &mut Vec::new())
    }

    #[test]
    fn a_and_caps() {
        assert_eq!(tier(&good()), 'A');
        for f in [
            |t: &mut TierInput| t.enye_restored = true,
            |t: &mut TierInput| t.spacing_inferred = true,
            |t: &mut TierInput| t.names_from_viz = true,
            |t: &mut TierInput| t.glare = true,
            |t: &mut TierInput| t.reads_agree = false,
            |t: &mut TierInput| t.min_char_conf = 0.89,
            |t: &mut TierInput| t.cap_height_px = Some(13.0),
            |t: &mut TierInput| t.expect_ok = false,
            |t: &mut TierInput| t.expect_names_ok = false,
            |t: &mut TierInput| t.surname_distance = Some(1),
            |t: &mut TierInput| t.checks_ok = false,
        ] {
            let mut t = good();
            f(&mut t);
            assert_eq!(tier(&t), 'B', "{t:?}");
        }
    }

    #[test]
    fn b_and_c() {
        let mut t = good();
        t.surname_distance = Some(3);
        t.conf = 0.6;
        assert_eq!(tier(&t), 'C');
        t.conf = 0.8;
        assert_eq!(tier(&t), 'B');
        t.present = None;
        assert_eq!(tier(&t), 'C');
        let mut t = good();
        t.has_value = false;
        assert_eq!(tier(&t), 'C');
    }

    #[test]
    fn absent_middle() {
        let mut t = good();
        t.present = Some(false);
        t.has_value = false;
        t.cap_height_px = None;
        assert_eq!(tier(&t), 'A');
        t.checks_ok = false;
        t.surname_distance = Some(4);
        assert_eq!(tier(&t), 'C');
    }
}
