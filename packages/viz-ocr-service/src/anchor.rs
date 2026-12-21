// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Anchor VIZ lines to the MRZ names and decide the middle-name line, with guards.
//!
//! * issuing state not PHL           -> not applicable
//! * PHL, label found, valid value    -> present, source label
//! * PHL, label found, nothing under  -> absent (valid: no middle name)
//! * PHL, label found, rejected/ink   -> uncertain (tier C)
//! * PHL, no label, value one row under the given-names line -> present, source template
//! * PHL, otherwise                   -> uncertain (tier C)
//!
//! When MRZ line 1 cannot be split (its `<<` misread), the surname / given-names
//! pair is recovered from the VIZ lines whose letters match the MRZ name field;
//! the result is then never tier A.

use crate::mrz::Mrz;
use crate::text::{fold, key, levenshtein, norm_name, partial_ratio, ratio};
use regex::Regex;
use std::sync::LazyLock;

/// A recognised VIZ line on the canonical page (pixels).
#[derive(Debug, Clone, Default)]
pub struct Line {
    /// Text.
    pub text: String,
    /// Mean char confidence.
    pub conf: f32,
    /// Min char confidence.
    pub min_conf: f32,
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Line {
    fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

/// Anchor parameters (mm on the canonical page).
#[derive(Debug, Clone, serde::Serialize)]
pub struct AnchorParams {
    /// Min fuzzy score for the MRZ name lines.
    pub min_score: f64,
    /// Column tolerance.
    pub column_tol_mm: f32,
    /// Max vertical gap to the next line.
    pub max_gap_mm: f32,
    /// Max gap between a label and its value.
    pub label_value_gap_mm: f32,
    /// Middle-name line relative to the given-names line (dx, dy).
    pub from_given_mm: (f32, f32),
    /// Tolerance (dx, dy).
    pub from_given_tol_mm: (f32, f32),
    /// Lines whose centre is this far down are the MRZ, never a VIZ name.
    pub viz_max_y_mm: f32,
    /// Ink darkness for the empty-field check.
    pub ink_dark_max: u8,
    /// Min glyph height for the empty-field check.
    pub ink_min_glyph_mm: f32,
}

impl Default for AnchorParams {
    fn default() -> Self {
        Self {
            min_score: 60.0,
            column_tol_mm: 5.0,
            max_gap_mm: 12.0,
            label_value_gap_mm: 4.0,
            from_given_mm: (0.0, 7.3),
            from_given_tol_mm: (3.0, 2.0),
            viz_max_y_mm: 68.0,
            ink_dark_max: 110,
            ink_min_glyph_mm: 1.2,
        }
    }
}

/// Page geometry for the anchor.
#[derive(Debug, Clone, Copy)]
pub struct PageGeo {
    /// Canonical px per mm.
    pub ppm: f32,
    /// Padding (px) before the page origin.
    pub pad: f32,
    /// Top of MRZ line 1 in canonical page mm, when known.
    pub mrz_top_mm: Option<f32>,
}

/// Where the middle name came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Non-PHL document.
    NotApplicable,
    /// Value under the middle-name label.
    Label,
    /// Label present, field empty.
    LabelEmpty,
    /// Line one row under the given names (no label read).
    Template,
    /// Undecidable.
    Uncertain,
}

/// Every `Decision::why` code (each becomes the reason `middle_uncertain_<why>`,
/// which must fit the Keycloak client's `[a-z0-9_]{1,40}`).
pub const WHY_CODES: &[&str] = &[
    "not_applicable",
    "label",
    "under_label_not_a_value",
    "label_empty",
    "template_from_given",
    "off_template",
    "no_label_no_candidate",
    "is_label",
    "digits",
    "date",
    "sex_or_short",
    "nationality_word",
    "equals_mrz_name",
    "value_of_other_field",
];

/// Anchor decision.
#[derive(Debug, Clone)]
pub struct Decision {
    /// true / false / None (uncertain).
    pub present: Option<bool>,
    /// Source.
    pub source: Source,
    /// Machine-readable reason code (no PII).
    pub why: &'static str,
    /// The middle-name line (when present).
    pub line: Option<Line>,
    /// Surname line.
    pub surname: Option<Line>,
    /// Given-names line.
    pub given: Option<Line>,
    /// MRZ surname vs printed distance.
    pub surname_distance: Option<usize>,
    /// MRZ given names vs printed distance.
    pub given_distance: Option<usize>,
    /// Name lines recovered from the VIZ (MRZ line 1 unsplit): never tier A.
    pub names_from_viz: bool,
}

static RE_MIDDLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)MIDDLE|PANGGITNA|GITNANG").expect("regex"));
static RE_GIVEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)GIVEN|PANGALAN|\bNOMBRE").expect("regex"));
static RE_SURNAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)SURNAME|APELYIDO|APELLIDO").expect("regex"));
static RE_OTHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)PETSA|DATE|SEX|KASARIAN|NATIONAL|NASYONAL|PLACE|LUGAR|ISSU|AUTHORIT|MAYKAPANGYARIHAN|VALID|BISA|PASSPORT|PASAPORTE|TYPE|CODE|KODIGO|\bURI\b|FECHA|SEXO|NACIONALIDAD|AUTORIDAD|EXPED|CADUC|DOMICIL",
    )
    .expect("regex")
});
static RE_LOWER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z]").expect("regex"));
static RE_ANY_LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)/|NAME").expect("regex"));
static RE_MONTHS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(JAN|FEB|MAR|APR|MAY|JUN|JUL|AUG|SEP|SEPT|OCT|NOV|DEC|ENE|ABR|AGO|DIC)\b")
        .expect("regex")
});

const NATIONALITY_WORDS: &[&str] = &[
    "FILIPINO",
    "FILIPINA",
    "PILIPINO",
    "PILIPINA",
    "PHILIPPINE",
    "PHILIPPINES",
    "PILIPINAS",
    "ESPANOLA",
    "ESPANOL",
    "SPANISH",
    "SPAIN",
    "ESPANA",
    "AMERICAN",
    "UNITED STATES",
    "BRITISH",
    "BRITISH CITIZEN",
    "CANADIAN",
    "AUSTRALIAN",
    "JAPANESE",
    "CHINESE",
    "KOREAN",
    "INDIAN",
    "GERMAN",
    "DEUTSCH",
    "FRENCH",
    "FRANCAISE",
    "FRANCAIS",
    "ITALIAN",
    "ITALIANA",
    "PORTUGUESE",
    "PORTUGUESA",
    "MEXICAN",
    "MEXICANA",
    "INDONESIAN",
    "MALAYSIAN",
    "SINGAPOREAN",
    "THAI",
    "VIETNAMESE",
    "SAUDI",
    "EMIRATI",
    "DUTCH",
    "NEDERLANDSE",
    "SWISS",
    "IRISH",
    "NEW ZEALANDER",
    "TAIWANESE",
    "ARGENTINA",
    "ARGENTINE",
    "COLOMBIANA",
    "COLOMBIAN",
    "PERUANA",
    "VENEZOLANA",
    "CHILENA",
    "CUBANA",
    "BRASILEIRA",
    "BRAZILIAN",
];
const SEX_WORDS: &[&str] = &[
    "M", "F", "X", "MALE", "FEMALE", "LALAKI", "BABAE", "M F", "F M",
];

/// Label kind of a text line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    /// Middle name label.
    Middle,
    /// Given names label.
    Given,
    /// Surname label.
    Surname,
    /// Any other field label.
    Other,
}

/// Classify a label (middle first: it also says APELYIDO).
pub fn label_kind(text: &str) -> Option<LabelKind> {
    if RE_MIDDLE.is_match(text) {
        Some(LabelKind::Middle)
    } else if RE_GIVEN.is_match(text) {
        Some(LabelKind::Given)
    } else if RE_SURNAME.is_match(text) {
        Some(LabelKind::Surname)
    } else if RE_OTHER.is_match(text) {
        Some(LabelKind::Other)
    } else {
        None
    }
}

/// Label-like text (lower case, a slash, NAME, or a known label word).
pub fn is_label(text: &str) -> bool {
    RE_LOWER.is_match(text) || RE_ANY_LABEL.is_match(text) || label_kind(text).is_some()
}

/// Value-like text (upper-case letters, >= 2 letters, no digits, not a label).
pub fn is_value(text: &str) -> bool {
    let t = norm_name(text);
    !t.is_empty()
        && !is_label(text)
        && t.chars().filter(|c| c.is_alphabetic()).count() >= 2
        && !text.chars().any(|c| c.is_ascii_digit())
}

/// True/False from the MRZ issuing state and nationality (up to one OCR slip in
/// each); None when the MRZ was not read.
pub fn is_phl(mrz: &Mrz) -> Option<bool> {
    let st = mrz.issuing_state.replace('<', "");
    let nat = mrz.nationality.replace('<', "");
    if mrz.raw_lines.is_empty() || st.is_empty() {
        return None;
    }
    if st == "PHL" {
        return Some(true);
    }
    if levenshtein(&st, "PHL") <= 1 && levenshtein(&nat, "PHL") <= 1 {
        return Some(true);
    }
    // Never call a passport non-PH on an unverified read: with every check digit failing
    // the codes are as unreliable as the rest, so the PH rules apply as when the MRZ is
    // not read (Python reference round 3, anchor.is_phl).
    if mrz.checks.count() == 0 {
        return None;
    }
    // Line 2 says PHL but line 1 is misaligned ('<' or digits where the issuing state
    // belongs): trust line 2.
    // ... or line 1 does not start 'P<' (Python reference round 4).
    let raw_st = &mrz.issuing_state;
    let l1_ok = mrz.raw_lines.first().is_some_and(|l| l.starts_with("P<"));
    let st_ok = raw_st.len() == 3 && raw_st.chars().all(|c| c.is_ascii_uppercase());
    if nat == "PHL" && !(st_ok && l1_ok) {
        return Some(true);
    }
    Some(false)
}

fn iso3_nationality(code: &str) -> &'static [&'static str] {
    match code {
        "PHL" => &["FILIPINO", "FILIPINA", "PILIPINO", "PHILIPPINE"],
        "ESP" => &["ESPANOLA", "ESPANOL", "SPANISH"],
        "USA" => &["AMERICAN", "UNITED STATES"],
        "GBR" => &["BRITISH", "BRITISH CITIZEN"],
        "D" | "DEU" => &["GERMAN", "DEUTSCH"],
        _ => &[],
    }
}

/// Edit distance on folded letters, spaces ignored.
pub fn name_distance(ocr_text: &str, mrz_name: &str) -> usize {
    levenshtein(&key(ocr_text), &mrz_name.replace(' ', ""))
}

/// The anchor stage.
pub struct Anchor<'a> {
    /// Parameters.
    pub p: &'a AnchorParams,
    /// Page geometry.
    pub geo: PageGeo,
}

impl Anchor<'_> {
    fn mm(&self, v: f32) -> f32 {
        v * self.geo.ppm
    }

    /// Lines above the MRZ (the page OCR also reads the MRZ itself).
    pub fn viz(&self, lines: &[Line]) -> Vec<Line> {
        let mut ymax = self.p.viz_max_y_mm;
        if let Some(t) = self.geo.mrz_top_mm {
            ymax = ymax.min(t - 1.0);
        }
        lines
            .iter()
            .filter(|l| (l.cy() - self.geo.pad) / self.geo.ppm < ymax)
            .cloned()
            .collect()
    }

    fn best<'l>(&self, lines: &'l [Line], target: &str) -> Option<&'l Line> {
        let mut best: Option<(&Line, f64)> = None;
        for l in lines {
            if !is_value(&l.text) {
                continue;
            }
            let sc = ratio(&fold(&norm_name(&l.text)), target);
            if best.is_none_or(|b| sc > b.1) {
                best = Some((l, sc));
            }
        }
        best.filter(|b| b.1 >= self.p.min_score).map(|b| b.0)
    }

    fn below<'l>(
        &self,
        lines: &'l [Line],
        r: &Line,
        need_value: bool,
        max_gap_mm: f32,
    ) -> Option<&'l Line> {
        let gap = self.mm(max_gap_mm);
        let mut out: Option<&Line> = None;
        for l in lines {
            if std::ptr::eq(l, r) || (l.x == r.x && l.y == r.y && l.text == r.text) {
                continue;
            }
            if l.y <= r.y + 0.5 * r.h || l.y - (r.y + r.h) > gap {
                continue;
            }
            if (l.x - r.x).abs() > self.mm(self.p.column_tol_mm) {
                continue;
            }
            if need_value && !is_value(&l.text) {
                continue;
            }
            if out.is_none_or(|o| l.y < o.y) {
                out = Some(l);
            }
        }
        out
    }

    fn owned(&self, lines: &[Line]) -> Vec<usize> {
        let mut owned = Vec::new();
        for l in lines {
            match label_kind(&l.text) {
                None | Some(LabelKind::Middle) => continue,
                _ => {}
            }
            if let Some(v) = self.below(lines, l, false, self.p.label_value_gap_mm) {
                if label_kind(&v.text).is_none() {
                    if let Some(i) = lines.iter().position(|q| std::ptr::eq(q, v)) {
                        owned.push(i);
                    }
                }
            }
        }
        owned
    }

    fn reject_reason(
        &self,
        lines: &[Line],
        ln: &Line,
        mrz: &Mrz,
        owned: &[usize],
        check_nat: bool,
    ) -> Option<&'static str> {
        let t = &ln.text;
        let f = fold(&norm_name(t));
        if label_kind(t).is_some() || is_label(t) {
            return Some("is_label");
        }
        if t.chars().any(|c| c.is_ascii_digit()) {
            return Some("digits");
        }
        if RE_MONTHS.is_match(&f) {
            return Some("date");
        }
        if SEX_WORDS.contains(&f.as_str()) || f.replace(' ', "").chars().count() < 2 {
            return Some("sex_or_short");
        }
        if check_nat
            && (NATIONALITY_WORDS.contains(&f.as_str())
                || iso3_nationality(&mrz.nationality).contains(&f.as_str())
                || f == mrz.nationality
                || f == mrz.issuing_state)
        {
            return Some("nationality_word");
        }
        let fk = f.replace(' ', "");
        for name in [&mrz.surname, &mrz.given_names] {
            if !name.is_empty() && fk == name.replace(' ', "") {
                return Some("equals_mrz_name");
            }
        }
        if let Some(i) = lines.iter().position(|q| std::ptr::eq(q, ln)) {
            if owned.contains(&i) {
                return Some("value_of_other_field");
            }
        }
        None
    }

    fn at_template(&self, ln: &Line, given: &Line) -> bool {
        let dx = (ln.x - given.x) / self.geo.ppm;
        let dy = (ln.cy() - given.cy()) / self.geo.ppm;
        (dx - self.p.from_given_mm.0).abs() <= self.p.from_given_tol_mm.0
            && (dy - self.p.from_given_mm.1).abs() <= self.p.from_given_tol_mm.1
    }

    fn name_pair<'l>(&self, lines: &'l [Line], mrz: &Mrz) -> Option<(&'l Line, &'l Line)> {
        let l1 = mrz.raw_lines.first()?;
        let field: String = l1
            .chars()
            .skip(5)
            .filter(char::is_ascii_uppercase)
            .collect();
        if field.chars().count() < 4 {
            return None;
        }
        let mut best: Option<(&Line, &Line, f64)> = None;
        for a in lines {
            if !is_value(&a.text) {
                continue;
            }
            let fa = key(&a.text);
            let n = fa.chars().count();
            if n < 2 {
                continue;
            }
            let head: String = field.chars().take(n).collect();
            if ratio(&fa, &head) < 80.0 {
                continue;
            }
            let Some(b) = self.below(lines, a, true, self.p.max_gap_mm) else {
                continue;
            };
            let sc = partial_ratio(&format!("{fa}{}", key(&b.text)), &field);
            if best.is_none_or(|x| sc > x.2) {
                best = Some((a, b, sc));
            }
        }
        best.filter(|b| b.2 >= self.p.min_score + 25.0)
            .map(|b| (b.0, b.1))
    }

    /// Run the anchor. `ink_under(label)` counts glyph-like dark components
    /// between the label and the next row (the empty-field check).
    pub fn run(
        &self,
        all_lines: &[Line],
        mrz: &Mrz,
        ink_under: &dyn Fn(&Line, &[Line]) -> usize,
    ) -> Decision {
        let lines = self.viz(all_lines);
        let mut d = Decision {
            present: None,
            source: Source::Uncertain,
            why: "",
            line: None,
            surname: None,
            given: None,
            surname_distance: None,
            given_distance: None,
            names_from_viz: false,
        };
        let sur = if mrz.surname.is_empty() {
            None
        } else {
            self.best(&lines, &mrz.surname)
        };
        let giv = if mrz.given_names.is_empty() {
            None
        } else {
            self.best(&lines, &mrz.given_names)
        };
        d.surname_distance = sur.map(|l| name_distance(&l.text, &mrz.surname));
        d.given_distance = giv.map(|l| name_distance(&l.text, &mrz.given_names));
        d.surname = sur.cloned();
        d.given = giv.cloned();

        match is_phl(mrz) {
            Some(false) => {
                d.source = Source::NotApplicable;
                d.why = "not_applicable";
                return d;
            }
            None => {} // MRZ not read: PHL rules applied
            Some(true) => {}
        }
        let owned = self.owned(&lines);
        if let Some(label) = lines
            .iter()
            .find(|l| label_kind(&l.text) == Some(LabelKind::Middle))
        {
            if let Some(cand) = self.below(&lines, label, false, self.p.label_value_gap_mm) {
                if label_kind(&cand.text).is_none() {
                    match self.reject_reason(&lines, cand, mrz, &owned, false) {
                        None => {
                            d.present = Some(true);
                            d.source = Source::Label;
                            d.why = "label";
                            d.line = Some(cand.clone());
                            return d;
                        }
                        Some(_) => {}
                    }
                }
            }
            if ink_under(label, &lines) >= 2 {
                d.why = "under_label_not_a_value";
                return d;
            }
            d.present = Some(false);
            d.source = Source::LabelEmpty;
            d.why = "label_empty";
            return d;
        }
        let mut giv_line = giv;
        if giv_line.is_none() {
            if let Some((a, b)) = self.name_pair(&lines, mrz) {
                giv_line = Some(b);
                d.names_from_viz = true;
                if d.surname.is_none() {
                    d.surname = Some(a.clone());
                }
                d.given = Some(b.clone());
            }
        }
        if let Some(g) = giv_line {
            if let Some(cand) = self.below(&lines, g, true, self.p.max_gap_mm) {
                let why = self.reject_reason(&lines, cand, mrz, &owned, true);
                if why.is_none() && self.at_template(cand, g) {
                    d.present = Some(true);
                    d.source = Source::Template;
                    d.why = "template_from_given";
                    d.line = Some(cand.clone());
                    return d;
                }
                d.why = why.unwrap_or("off_template");
                return d;
            }
        }
        d.why = "no_label_no_candidate";
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mrz::{build_td3, parse_td3};

    const PPM: f32 = 10.0;

    fn ln(text: &str, x_mm: f32, y_mm: f32) -> Line {
        Line {
            text: text.into(),
            conf: 0.99,
            min_conf: 0.95,
            x: x_mm * PPM,
            y: y_mm * PPM,
            w: 30.0 * PPM,
            h: 3.5 * PPM,
        }
    }

    fn mrz(sur: &str, giv: &str, st: &str) -> Mrz {
        let (l1, l2) = build_td3(sur, giv, "P1234567A", st, "900115", "M", "320620", st, "");
        parse_td3(&l1, &l2)
    }

    fn anchor(p: &AnchorParams) -> Anchor<'_> {
        Anchor {
            p,
            geo: PageGeo {
                ppm: PPM,
                pad: 0.0,
                mrz_top_mm: Some(72.0),
            },
        }
    }

    fn page(dx: f32, labels: bool, middle: Option<&str>) -> Vec<Line> {
        let mut v = Vec::new();
        let mut row = |label: &str, value: &str, y: f32| {
            if labels {
                v.push(ln(label, 38.0 + dx, y));
            }
            if !value.is_empty() {
                v.push(ln(value, 38.0 + dx, y + 2.4));
            }
        };
        row("Surname / Apelyido", "DELA CRUZ", 19.5);
        row("Given names / Mga Pangalan", "JUAN", 27.0);
        match middle {
            Some(m) => row("Middle name / Panggitnang Apelyido", m, 34.5),
            None => row("Nationality / Nasyonalidad", "FILIPINO", 34.5),
        }
        row("Date of birth / Petsa ng Kapanganakan", "15 JAN 1990", 42.0);
        row("Sex / Kasarian", "M", 49.5);
        v.push(ln(
            "P<PHLDELA<CRUZ<<JUAN<<<<<<<<<<<<<<<<<<<<<<<<",
            6.6,
            73.0,
        ));
        v
    }

    fn none(_: &Line, _: &[Line]) -> usize {
        0
    }

    #[test]
    fn label_value() {
        let p = AnchorParams::default();
        let d = anchor(&p).run(
            &page(0.0, true, Some("SANTOS")),
            &mrz("DELA CRUZ", "JUAN", "PHL"),
            &none,
        );
        assert_eq!(d.present, Some(true));
        assert_eq!(d.source, Source::Label);
        assert_eq!(d.line.unwrap().text, "SANTOS");
        assert_eq!((d.surname_distance, d.given_distance), (Some(0), Some(0)));
    }

    #[test]
    fn label_empty_is_absent() {
        let p = AnchorParams::default();
        let d = anchor(&p).run(
            &page(0.0, true, Some("")),
            &mrz("DELA CRUZ", "JUAN", "PHL"),
            &none,
        );
        assert_eq!(d.present, Some(false));
        assert_eq!(d.source, Source::LabelEmpty);
        // ink under the label but no readable value: uncertain
        let d = anchor(&p).run(
            &page(0.0, true, Some("")),
            &mrz("DELA CRUZ", "JUAN", "PHL"),
            &|_, _| 5,
        );
        assert_eq!(d.present, None);
    }

    #[test]
    fn nationality_word_under_label_is_a_name() {
        let p = AnchorParams::default();
        let d = anchor(&p).run(
            &page(0.0, true, Some("ESPAÑOL")),
            &mrz("DELA CRUZ", "JUAN", "PHL"),
            &none,
        );
        assert_eq!(d.present, Some(true));
    }

    #[test]
    fn non_phl_not_applicable() {
        let p = AnchorParams::default();
        let d = anchor(&p).run(
            &page(0.0, true, Some("SANTOS")),
            &mrz("DELA CRUZ", "JUAN", "ESP"),
            &none,
        );
        assert_eq!(d.source, Source::NotApplicable);
        assert_eq!(d.present, None);
    }

    #[test]
    fn non_phl_with_all_checks_failing_is_not_trusted() {
        let p = AnchorParams::default();
        let mut m = mrz("DELA CRUZ", "JUAN", "ESP");
        m.checks = Default::default();
        let d = anchor(&p).run(&page(0.0, true, Some("SANTOS")), &m, &none);
        assert_ne!(d.source, Source::NotApplicable);
    }

    #[test]
    fn no_label_keystone_shift_found_relative_to_given() {
        let p = AnchorParams::default();
        for dx in [0.0, 8.0, 10.0] {
            let d = anchor(&p).run(
                &page(dx, false, Some("SANTOS")),
                &mrz("DELA CRUZ", "JUAN", "PHL"),
                &none,
            );
            assert_eq!(d.present, Some(true), "dx {dx}");
            assert_eq!(d.source, Source::Template);
            assert_eq!(d.line.unwrap().text, "SANTOS");
        }
    }

    #[test]
    fn no_label_never_invents() {
        let p = AnchorParams::default();
        let m = mrz("DELA CRUZ", "JUAN", "PHL");
        // empty middle row and no labels: the next line is the date -> uncertain
        let d = anchor(&p).run(&page(0.0, false, Some("")), &m, &none);
        assert_eq!(d.present, None, "{:?}", d.why);
        // no middle row: nationality right under the given names -> rejected
        let d = anchor(&p).run(&page(8.0, false, None), &m, &none);
        assert_eq!(d.present, None);
        assert_eq!(d.why, "nationality_word");
    }

    #[test]
    fn unsplit_mrz_line1_recovers_names_from_viz() {
        let p = AnchorParams::default();
        let (_, l2) = build_td3(
            "DELA CRUZ",
            "JUAN",
            "P1234567A",
            "PHL",
            "900115",
            "M",
            "320620",
            "PHL",
            "",
        );
        for l1 in [
            "P<PHLDELA<CRUZK<JUAN<<<<<<<<<<<<<<<<<<<<<<<<",
            "P<PHLDELA<CRUZ<CJUAN<<<<<<<<<<<<<<<<<<<<<<<<",
        ] {
            let m = parse_td3(l1, &l2);
            assert!(m.names_unsplit);
            for dx in [0.0, 8.0] {
                let d = anchor(&p).run(&page(dx, false, Some("SANTOS")), &m, &none);
                assert_eq!(d.present, Some(true), "{l1} dx {dx} {}", d.why);
                assert!(d.names_from_viz);
                assert_eq!(d.line.unwrap().text, "SANTOS");
            }
            let d = anchor(&p).run(&page(0.0, false, None), &m, &none);
            assert_eq!(d.present, None);
        }
    }

    #[test]
    fn is_phl_one_slip_per_code() {
        let mut m = mrz("DELA CRUZ", "JUAN", "PHL");
        for (st, nat, want) in [
            ("PHI", "9HL", true),
            ("PHL", "PHL", true),
            ("ESP", "ESP", false),
            ("PHI", "ESP", false),
            ("ESP", "PHL", false),
            ("PH1", "9H1", false),
        ] {
            m.issuing_state = st.into();
            m.nationality = nat.into();
            assert_eq!(is_phl(&m), Some(want), "{st} {nat}");
        }
        assert_eq!(is_phl(&Mrz::default()), None);
    }

    #[test]
    fn mrz_lines_are_not_viz_candidates() {
        let p = AnchorParams::default();
        let a = anchor(&p);
        let v = a.viz(&[
            ln("SANTOS", 38.0, 37.0),
            ln("P<PHLDELA<CRUZ<<JUAN<<<<", 6.6, 76.0),
        ]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].text, "SANTOS");
    }

    #[test]
    fn guards() {
        assert!(is_label("Middle name / Panggitnang Apelyido"));
        assert!(!is_value("15 JAN 1990"));
        assert!(is_value("DE LEON"));
        assert_eq!(label_kind("Surname / Apelyido"), Some(LabelKind::Surname));
        assert_eq!(
            label_kind("Middle name / Panggitnang Apelyido"),
            Some(LabelKind::Middle)
        );
    }
}
