// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! ICAO 9303 TD3 (2 x 44) helpers: check digits, building and parsing.

/// TD3 line length.
pub const TD3_LEN: usize = 44;

fn to_digit(c: char) -> char {
    match c {
        'O' | 'Q' | 'D' | 'U' => '0',
        'I' | 'L' => '1',
        'Z' => '2',
        'S' => '5',
        'G' => '6',
        'B' => '8',
        'T' => '7',
        _ => c,
    }
}

fn to_alpha(c: char) -> char {
    match c {
        '0' => 'O',
        '1' => 'I',
        '2' => 'Z',
        '5' => 'S',
        '6' => 'G',
        '8' => 'B',
        '7' => 'T',
        _ => c,
    }
}

fn fix(s: &str, digits: bool) -> String {
    s.chars()
        .map(|c| if digits { to_digit(c) } else { to_alpha(c) })
        .collect()
}

fn char_value(c: char) -> u32 {
    match c {
        '0'..='9' => c as u32 - '0' as u32,
        'A'..='Z' => c as u32 - 'A' as u32 + 10,
        _ => 0,
    }
}

/// ICAO 9303 check digit (weights 7, 3, 1).
pub fn check_digit(s: &str) -> char {
    const W: [u32; 3] = [7, 3, 1];
    let sum: u32 = s
        .chars()
        .enumerate()
        .map(|(i, c)| char_value(c) * W[i % 3])
        .sum();
    char::from_digit(sum % 10, 10).unwrap_or('0')
}

/// Map an OCR string onto the MRZ charset A-Z 0-9 <.
pub fn clean(text: &str) -> String {
    let up = text.to_uppercase();
    let mut out = String::with_capacity(up.len());
    for c in up.chars() {
        match c {
            '«' => out.push_str("<<"),
            '‹' | '〈' | 'く' | '(' | '{' | '[' => out.push('<'),
            'A'..='Z' | '0'..='9' | '<' => out.push(c),
            _ => {}
        }
    }
    out
}

fn pad44(s: &str) -> String {
    let mut t: String = s.chars().take(TD3_LEN).collect();
    while t.chars().count() < TD3_LEN {
        t.push('<');
    }
    t
}

/// Check-digit results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checks {
    /// Document number.
    pub document_number: bool,
    /// Date of birth.
    pub date_of_birth: bool,
    /// Expiry.
    pub expiry: bool,
    /// Composite.
    pub composite: bool,
}

impl Checks {
    /// Number of passing checks.
    pub fn count(&self) -> usize {
        [
            self.document_number,
            self.date_of_birth,
            self.expiry,
            self.composite,
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }
    /// All four pass.
    pub fn all(&self) -> bool {
        self.count() == 4
    }
}

/// A parsed TD3 MRZ.
#[derive(Debug, Clone, Default)]
pub struct Mrz {
    /// Both lines after cleaning/repair (empty when not read).
    pub raw_lines: Vec<String>,
    /// Issuing state (3 letters).
    pub issuing_state: String,
    /// Surname (spaces between parts).
    pub surname: String,
    /// Given names.
    pub given_names: String,
    /// True when line 1 could not be split into surname and given names (the `<<`
    /// after the surname misread, e.g. as `K<` or `<C`).
    pub names_unsplit: bool,
    /// Document number without filler.
    pub document_number: String,
    /// Nationality.
    pub nationality: String,
    /// YYMMDD.
    pub date_of_birth: String,
    /// Sex.
    pub sex: String,
    /// YYMMDD.
    pub expiry: String,
    /// Check digits.
    pub checks: Checks,
}

/// ICAO 9303: an empty personal-number field is all `<` with check digit `<` or 0.
/// When the check digit says empty but the field has characters that do not verify
/// against it, they are filler misread (which would break the composite).
pub fn repair_personal(pers: &str, pers_cd: char) -> (String, char) {
    let cd = if pers_cd == 'O' { '0' } else { pers_cd };
    if (cd == '<' || cd == '0')
        && pers.chars().any(|c| c != '<')
        && (cd == '<' || check_digit(pers) != '0')
    {
        return ("<".repeat(14), cd);
    }
    (pers.to_string(), cd)
}

fn split_names(name_part: &str) -> (String, String, bool) {
    if let Some(i) = name_part.find("<<") {
        let sur = &name_part[..i];
        let rest = &name_part[i + 2..];
        // Given names use single '<'; the next '<<' starts the filler (noise after it).
        let given = rest.find("<<").map_or(rest, |j| &rest[..j]);
        (sur.to_string(), given.to_string(), given.is_empty())
    } else {
        (name_part.to_string(), String::new(), true)
    }
}

fn spaced(s: &str) -> String {
    s.replace('<', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Re-anchor a misaligned line 1 on its issuing state (Python reference
/// `mrz.realign_line1`). A dropped leading 'P', or noise read before it at the page edge,
/// shifts the line: when line 1 does not show 'P<' + the line-2 nationality but that code
/// sits within its first 8 characters, the start is rebuilt as 'P<' + code; a line starting
/// '<' + 3 letters gets its 'P' back. Aligned lines are untouched.
pub fn realign_line1(l1: &str, nationality: &str) -> String {
    let c: Vec<char> = clean(l1).chars().collect();
    let code3 =
        nationality.chars().count() == 3 && nationality.chars().all(|ch| ch.is_ascii_uppercase());
    if code3 {
        let st: String = c.iter().skip(2).take(3).collect();
        if st != nationality {
            let head: String = c.iter().take(8).collect();
            if let Some(k) = head.find(nationality) {
                // `head` is ASCII after clean(), so the byte index is the char index.
                if k != 2 {
                    let rest: String = c[k..].iter().collect();
                    return format!("P<{rest}");
                }
            }
        }
    }
    let starts_lt_code =
        c.len() >= 4 && c[0] == '<' && c[1..4].iter().all(char::is_ascii_uppercase);
    if starts_lt_code && (c.len() < TD3_LEN || c.last() == Some(&'<')) {
        let rest: String = c.iter().take(TD3_LEN - 1).collect();
        return format!("P{rest}");
    }
    c.into_iter().collect()
}

/// Parse both TD3 lines with positional repair.
/// Re-anchor a misaligned line 1 on its issuing state (Python reference
/// `mrz.realign_line1`). A dropped leading 'P', or noise read before it at the page edge,
/// shifts the line: when line 1 does not show 'P<' + the line-2 nationality but that code
/// sits within its first 8 characters, the start is rebuilt as 'P<' + code; a line starting
/// '<' + 3 letters gets its 'P' back. Aligned lines are untouched.
pub fn realign_line1(l1: &str, nationality: &str) -> String {
    let c: Vec<char> = clean(l1).chars().collect();
    let code3 =
        nationality.chars().count() == 3 && nationality.chars().all(|ch| ch.is_ascii_uppercase());
    if code3 {
        let st: String = c.iter().skip(2).take(3).collect();
        if st != nationality {
            let head: String = c.iter().take(8).collect();
            if let Some(k) = head.find(nationality) {
                // `head` is ASCII after clean(), so the byte index is the char index.
                if k != 2 {
                    let rest: String = c[k..].iter().collect();
                    return format!("P<{rest}");
                }
            }
        }
    }
    let starts_lt_code =
        c.len() >= 4 && c[0] == '<' && c[1..4].iter().all(char::is_ascii_uppercase);
    if starts_lt_code && (c.len() < TD3_LEN || c.last() == Some(&'<')) {
        let rest: String = c.iter().take(TD3_LEN - 1).collect();
        return format!("P{rest}");
    }
    c.into_iter().collect()
}

pub fn parse_td3(l1: &str, l2: &str) -> Mrz {
    let l2 = pad44(&clean(l2));
    let c2: Vec<char> = l2.chars().collect();
    let sub = |a: usize, b: usize| -> String { c2[a..b].iter().collect() };
    let l1 = pad44(&realign_line1(l1, &fix(&sub(10, 13), false)));
    let doc = sub(0, 9);
    let doc_cd = fix(&sub(9, 10), true);
    let nat = fix(&sub(10, 13), false);
    let dob = fix(&sub(13, 19), true);
    let dob_cd = fix(&sub(19, 20), true);
    let sex = sub(20, 21).replace('H', "M");
    let exp = fix(&sub(21, 27), true);
    let exp_cd = fix(&sub(27, 28), true);
    let (pers, pers_cd) = repair_personal(&sub(28, 42), c2[42]);
    let comp_cd = fix(&sub(43, 44), true);
    let l2r = format!("{doc}{doc_cd}{nat}{dob}{dob_cd}{sex}{exp}{exp_cd}{pers}{pers_cd}{comp_cd}");
    let (sur, given, unsplit) = split_names(&l1[5..]);
    let comp = format!("{}{}{}", &l2r[0..10], &l2r[13..20], &l2r[21..43]);
    let first = |s: &str| s.chars().next().unwrap_or(' ');
    let checks = Checks {
        document_number: check_digit(&doc) == first(&doc_cd),
        date_of_birth: check_digit(&dob) == first(&dob_cd),
        expiry: check_digit(&exp) == first(&exp_cd),
        composite: check_digit(&comp) == first(&comp_cd),
    };
    Mrz {
        issuing_state: fix(&l1[2..5], false),
        surname: spaced(&fix(&sur, false)),
        given_names: spaced(&fix(&given, false)),
        names_unsplit: unsplit,
        document_number: doc.replace('<', ""),
        nationality: nat,
        date_of_birth: dob,
        sex,
        expiry: exp,
        checks,
        raw_lines: vec![l1, l2r],
    }
}

/// Implausibility of an MRZ line 1 (it has no check digits). A `<` misread as a
/// letter leaves letters in the filler after the given names, or runs of 3+ equal
/// letters; digits never belong in line 1's name field.
/// Line 1 can hold a name: at least three letters in the name field (after `P<SSS`).
/// On soft frames the filler template can swallow the letters (`P<<<<...`); such a read
/// must not win over one that has the name.
pub fn line1_plausible(l1: &str) -> bool {
    pad44(&clean(l1))
        .chars()
        .skip(5)
        .filter(char::is_ascii_uppercase)
        .count()
        >= 3
}

/// Letters this line-1 read lost compared with another clean (noise 0) read: its name
/// letters are a strict subsequence of theirs (the whole-line recogniser drops letters
/// next to '<', which can make the filler start early and look clean). Python `_dropped`.
pub fn dropped(l1: &str, others: &[String]) -> usize {
    let letters = |t: &str| -> Vec<char> {
        clean(t)
            .chars()
            .skip(5)
            .filter(char::is_ascii_uppercase)
            .collect()
    };
    let a = letters(l1);
    let mut worst = 0;
    for o in others {
        if line1_noise(o) > 0 {
            continue;
        }
        let b = letters(o);
        if b.len() > a.len() {
            let mut it = b.iter();
            if a.iter().all(|ch| it.any(|x| x == ch)) {
                worst = worst.max(b.len() - a.len());
            }
        }
    }
    worst
}

/// Line 1 shows 'P<' + the line-2 nationality as its issuing state (after re-anchoring).
/// A line whose leading letters were dropped ('<HDEA<R<<N...') is re-anchored to 'P<' by
/// `realign_line1` and looks clean, but its "issuing state" is name letters: it must not
/// stop the read early nor win the line-1 choice over a read with the real header.
pub fn line1_header_ok(l1: &str, nationality: &str) -> bool {
    let s = realign_line1(l1, nationality);
    s.starts_with("P<") && s.get(2..5) == Some(nationality)
}

pub fn line1_noise(l1: &str) -> usize {
    let s = pad44(&realign_line1(l1, ""));
    let name: Vec<char> = s.chars().skip(5).collect();
    let mut runs = 0;
    let mut i = 0;
    while i < name.len() {
        let mut j = i;
        while j < name.len() && name[j] == name[i] {
            j += 1;
        }
        if name[i] != '<' && j - i >= 3 {
            runs += j - i;
        }
        i = j;
    }
    let digits = name.iter().filter(|c| c.is_ascii_digit()).count();
    // Header: 'P', a type character, a 3-letter state starting with a letter.
    let head: Vec<char> = s.chars().take(5).collect();
    let mut header = 0;
    if head.first() != Some(&'P') {
        header += 5;
    }
    if !head.get(2).is_some_and(char::is_ascii_uppercase) {
        header += 5;
    }
    if head.iter().skip(2).any(char::is_ascii_digit) {
        header += 2;
    }
    let runs = runs + header;
    let ns: String = name.iter().collect();
    let Some(k) = ns.find("<<") else {
        return runs + digits + ns.len();
    };
    let rest = &ns[k + 2..];
    let given_len = rest.find("<<").unwrap_or(rest.len());
    let filler = &rest[given_len..];
    runs + digits + filler.chars().filter(|c| *c != '<').count()
}

/// Build both TD3 lines with correct check digits (dates YYMMDD). Test helper.
#[allow(clippy::too_many_arguments)]
pub fn build_td3(
    surname: &str,
    given_names: &str,
    document_number: &str,
    nationality: &str,
    date_of_birth: &str,
    sex: &str,
    expiry: &str,
    issuing: &str,
    personal: &str,
) -> (String, String) {
    let nf = |s: &str| s.to_uppercase().replace(['-', ' '], "<").replace('\'', "");
    let l1 = pad44(&format!("P<{issuing}{}<<{}", nf(surname), nf(given_names)));
    let doc = pad44(document_number)[..9].to_string();
    let pers = pad44(personal)[..14].to_string();
    let pers_cd = if personal.is_empty() {
        '<'
    } else {
        check_digit(&pers)
    };
    let body = format!(
        "{doc}{}{nationality}{date_of_birth}{}{sex}{expiry}{}{pers}{pers_cd}",
        check_digit(&doc),
        check_digit(date_of_birth),
        check_digit(expiry)
    );
    let comp = format!("{}{}{}", &body[0..10], &body[13..20], &body[21..43]);
    let l2 = format!("{body}{}", check_digit(&comp));
    (l1, l2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (String, String) {
        build_td3(
            "DELA CRUZ",
            "JUAN",
            "P1234567A",
            "PHL",
            "900101",
            "M",
            "300101",
            "PHL",
            "",
        )
    }

    #[test]
    fn check_digits_icao_example() {
        // ICAO 9303 part 4 specimen
        assert_eq!(check_digit("L898902C3"), '6');
        assert_eq!(check_digit("740812"), '2');
        assert_eq!(check_digit("120415"), '9');
    }

    #[test]
    fn parse_roundtrip() {
        let (l1, l2) = sample();
        let m = parse_td3(&l1, &l2);
        assert!(m.checks.all(), "{m:?}");
        assert_eq!(m.surname, "DELA CRUZ");
        assert_eq!(m.given_names, "JUAN");
        assert_eq!(m.issuing_state, "PHL");
        assert_eq!(m.document_number, "P1234567A");
        assert_eq!(m.date_of_birth, "900101");
        assert!(!m.names_unsplit);
    }

    #[test]
    fn header_must_match_nationality() {
        assert!(line1_header_ok(
            "P<PHLDELA<CRUZ<<JUAN<<<<<<<<<<<<<<<<<<<<<<<<",
            "PHL"
        ));
        assert!(line1_header_ok(
            "<PHLDELA<CRUZ<<JUAN<<<<<<<<<<<<<<<<<<<<<<<<",
            "PHL"
        ));
        assert!(!line1_header_ok(
            "<HDEA<R<<N<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<",
            "PHL"
        ));
        assert!(!line1_header_ok(
            "P<HREES<<D<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<",
            "PHL"
        ));
    }

    #[test]
    fn dropped_letters_lose_to_full_read() {
        let full = "P<PHLDELA<CRUZ<<JUAN<CARLOS<<<<<<<<<<<<<<<<<".to_string();
        let lost = "P<PHLDELA<CRUZ<<JUAN<CAR<<<<<<<<<<<<<<<<<<<<".to_string();
        let all = [full.clone(), lost.clone()];
        assert_eq!(dropped(&lost, &all), 3);
        assert_eq!(dropped(&full, &all), 0);
    }

    #[test]
    fn given_names_stop_at_next_double_filler() {
        let (_, l2) = sample();
        let l1 = "P<PHLDELA<CRUZ<<JUAN<CARLOS<<<<<<KK<<<<K<<<<";
        let m = parse_td3(l1, &l2);
        assert_eq!(m.given_names, "JUAN CARLOS");
        assert!(line1_noise(l1) >= 3);
        assert_eq!(
            line1_noise("P<PHLDELA<CRUZ<<JUAN<CARLOS<<<<<<<<<<<<<<<<<"),
            0
        );
    }

    #[test]
    fn line1_noise_penalises_digits_and_runs() {
        assert!(line1_noise("P<PHLDELA<CRUZ<<JUAN<<<<<<<<<<<<<<<<<<<<<<<<") == 0);
        assert!(line1_noise("P<PHLDELA<CRU2<<JUAN<<<<<<<<<<<<<<<<<<<<<<<<") >= 1);
        assert!(line1_noise("P<PHLDELA<CRUZ<<JUANKKK<<<<<<<<<<<<<<<<<<<<<") >= 3);
        // a broken header (no 'P', digit in the state) stays noisy; '<' + 3 letters is
        // now a dropped 'P' and is realigned first (Python reference realign_line1)
        assert!(line1_noise("1H8A<R<<N<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<") >= 5);
    }

    #[test]
    fn unsplit_names_flagged() {
        let (_, l2) = sample();
        let m = parse_td3("P<PHLDELA<CRUZK<JUAN<<<<<<<<<<<<<<<<<<<<<<<<", &l2);
        assert!(m.given_names.is_empty() && m.names_unsplit);
        let m = parse_td3("P<PHLDELA<CRUZ<CJUAN<<<<<<<<<<<<<<<<<<<<<<<<", &l2);
        // '<C' leaves '<<' only in the filler: surname swallows everything
        assert!(m.given_names.is_empty() && m.names_unsplit);
    }

    #[test]
    fn positional_repair() {
        let (l1, l2) = sample();
        // O for 0 in the DOB, I for 1 in the nationality slot stays alpha
        let bad: String = l2.replacen("900101", "9OO1O1", 1);
        let m = parse_td3(&l1, &bad);
        assert_eq!(m.date_of_birth, "900101");
        assert!(m.checks.all());
    }

    #[test]
    fn personal_number_filler_repair() {
        let (l1, l2) = sample();
        // filler misread as letters/digits; check digit '<' says empty
        let mut c: Vec<char> = l2.chars().collect();
        c[30] = 'K';
        c[35] = '4';
        let bad: String = c.iter().collect();
        let m = parse_td3(&l1, &bad);
        assert!(m.checks.composite, "{:?}", m.raw_lines);
        // check digit 0 that does not verify: repaired too
        assert_eq!(repair_personal("<<B<<<<<<<<<<<", '0').0, "<".repeat(14));
        assert_eq!(repair_personal("<<K<<<<<<<<<<<", 'O').1, '0');
        // a real personal number with a verifying check digit is kept
        let pers = "AB1234567<<<<<";
        let cd = check_digit(pers);
        assert_eq!(repair_personal(pers, cd).0, pers);
    }

    #[test]
    fn line1_plausible_needs_name_letters() {
        assert!(line1_plausible(
            "P<PHLDELA<CRUZ<<JUAN<<<<<<<<<<<<<<<<<<<<<<<"
        ));
        assert!(!line1_plausible(
            "P<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<"
        ));
        assert!(!line1_plausible(
            "P<PHL<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<<A"
        ));
    }

    #[test]
    fn realign_line1_on_nationality() {
        // noise before the code, dropped 'P', aligned line untouched
        assert_eq!(
            &realign_line1("X<KPHLDELA<CRUZ<<JUAN", "PHL")[..9],
            "P<PHLDELA"
        );
        assert_eq!(
            &realign_line1("<PHLDELA<CRUZ<<JUAN<<", "PHL")[..9],
            "P<PHLDELA"
        );
        assert_eq!(
            realign_line1("P<PHLDELA<CRUZ<<JUAN", "PHL"),
            "P<PHLDELA<CRUZ<<JUAN"
        );
        // a real non-PH line with no nearby PHL is left alone
        assert_eq!(realign_line1("P<ESPGARCIA<<ANA", "ESP"), "P<ESPGARCIA<<ANA");
        assert_eq!(realign_line1("P<ESPGARCIA<<ANA", "PHL"), "P<ESPGARCIA<<ANA");
    }
}
