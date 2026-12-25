// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Dates as people type them, and as profiles have them: `YYYY-MM-DD`.

/// Puts the digits of a date into the order of profiles. `order` says in which they are, such as `DDMMYYYY`; what stands
/// between them does not matter. A value with more or fewer digits stays as it is: guessing would find somebody else.
pub fn canonical(value: &str, order: &str) -> String {
    let digits: Vec<char> = value.chars().filter(char::is_ascii_digit).collect();
    let order: Vec<char> =
        order.chars().map(|c| c.to_ascii_uppercase()).filter(|c| matches!(c, 'Y' | 'M' | 'D')).collect();
    if order.is_empty() || digits.len() != order.len() {
        return value.to_owned();
    }
    let part = |letter: char| -> String {
        order.iter().zip(&digits).filter(|(is, _)| **is == letter).map(|(_, digit)| *digit).collect()
    };
    format!("{}-{}-{}", part('Y'), part('M'), part('D'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_find_their_place() {
        let cases = [
            ("1990-05-17", "YYYY-MM-DD", "1990-05-17"),
            ("05171990", "MMDDYYYY", "1990-05-17"),
            ("17051990", "ddmmyyyy", "1990-05-17"),
            ("17/05/1990", "DD.MM.YYYY", "1990-05-17"),
            ("19900517", "YYYYMMDD", "1990-05-17"),
            ("0517", "MMDDYYYY", "0517"),
            ("", "YYYY-MM-DD", ""),
            ("abc", "", "abc"),
        ];
        for (value, order, wanted) in cases {
            assert_eq!(canonical(value, order), wanted, "{value} {order}");
        }
    }
}
