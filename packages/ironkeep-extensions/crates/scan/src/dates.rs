// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Dates in the formats that the rules of realms name, such as `dd/MM/yyyy`.

use crate::BadSettings;
use jiff::civil::Date;
use std::fmt::Write;

/// A format of dates. Only years, months and days as numbers are in documents, so only those are known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Format(Vec<Part>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// Four digits, or two of this century.
    Year {
        is_short: bool,
    },
    /// Two digits, or as many as there are.
    Month {
        is_padded: bool,
    },
    Day {
        is_padded: bool,
    },
    Text(String),
}

impl Format {
    pub fn parse(pattern: &str) -> Result<Self, BadSettings> {
        let bad = || BadSettings::new(format!("the date format {pattern} is not known"));
        let mut parts = Vec::new();
        let mut rest = pattern;
        while let Some(first) = rest.chars().next() {
            let length = rest.chars().take_while(|letter| *letter == first).count();
            let mut taken = length * first.len_utf8();
            match (first, length) {
                ('y' | 'u', 2 | 4) => parts.push(Part::Year { is_short: length == 2 }),
                ('M', 1 | 2) => parts.push(Part::Month { is_padded: length == 2 }),
                ('d', 1 | 2) => parts.push(Part::Day { is_padded: length == 2 }),
                ('\'', _) => {
                    // Two of them stand for one. Otherwise the text goes on to the next.
                    let inside = rest.get(1..).ok_or_else(bad)?;
                    let end = inside.find('\'').ok_or_else(bad)?;
                    parts.push(Part::Text(if end == 0 { "'".to_owned() } else { inside[..end].to_owned() }));
                    taken = end + 2;
                }
                _ if first.is_ascii_alphabetic() || "[]{}#".contains(first) => return Err(bad()),
                _ => parts.push(Part::Text(rest.chars().take(length).collect())),
            }
            rest = rest.get(taken..).unwrap_or_default();
        }
        Ok(Self(parts))
    }

    /// Reads a whole text. A day that the month does not have is no date.
    pub fn read(&self, text: &str) -> Option<Date> {
        let (mut year, mut month, mut day) = (None, None, None);
        let mut rest = text.trim();
        for part in &self.0 {
            let mut number = |least: usize, most: usize| {
                let count = rest.bytes().take(most).take_while(u8::is_ascii_digit).count();
                let (digits, after) = rest.split_at_checked(count).filter(|_| count >= least)?;
                rest = after;
                digits.parse::<i16>().ok()
            };
            match part {
                Part::Year { is_short: true } => year = Some(2000 + number(2, 2)?),
                Part::Year { is_short: false } => year = Some(number(4, 4)?),
                Part::Month { is_padded } => month = Some(number(if *is_padded { 2 } else { 1 }, 2)?),
                Part::Day { is_padded } => day = Some(number(if *is_padded { 2 } else { 1 }, 2)?),
                Part::Text(expected) => rest = rest.strip_prefix(expected.as_str())?,
            }
        }
        if !rest.is_empty() {
            return None;
        }
        Date::new(year?, i8::try_from(month?).ok()?, i8::try_from(day?).ok()?).ok()
    }

    pub fn write(&self, date: Date) -> String {
        let mut text = String::new();
        for part in &self.0 {
            // Writing to a text cannot fail.
            let _ = match part {
                Part::Year { is_short: true } => write!(text, "{:02}", date.year().rem_euclid(100)),
                Part::Year { is_short: false } => write!(text, "{:04}", date.year()),
                Part::Month { is_padded: true } => write!(text, "{:02}", date.month()),
                Part::Month { is_padded: false } => write!(text, "{}", date.month()),
                Part::Day { is_padded: true } => write!(text, "{:02}", date.day()),
                Part::Day { is_padded: false } => write!(text, "{}", date.day()),
                Part::Text(own) => text.write_str(own),
            };
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn dates_are_read_and_written() {
        for (pattern, text) in [
            ("yyyy-MM-dd", "1990-01-05"),
            ("dd/MM/yyyy", "05/01/1990"),
            ("d.M.yyyy", "5.1.1990"),
            ("dd 'de' MM 'de' uuuu", "05 de 01 de 1990"),
            ("yyyyMMdd", "19900105"),
        ] {
            let format = Format::parse(pattern).unwrap();
            assert_eq!(format.read(text), Some(date(1990, 1, 5)), "{pattern}");
            assert_eq!(format.write(date(1990, 1, 5)), text, "{pattern}");
        }
        assert_eq!(Format::parse("yyMMdd").unwrap().read("260926"), Some(date(2026, 9, 26)));
    }

    #[test]
    fn what_is_no_date_is_refused() {
        let format = Format::parse("yyyy-MM-dd").unwrap();
        for text in ["", "garbage", "1990-1-5", "1990-13-01", "1990-02-30", "1990-01-05x", "01990-01-05", "15/01/1990"]
        {
            assert_eq!(format.read(text), None, "{text}");
        }
        for pattern in ["yyyy-MMM-dd", "yyyy-MM-dd HH", "dd 'de", "yyy"] {
            assert!(Format::parse(pattern).is_err(), "{pattern}");
        }
        assert_eq!(Format::parse("yyyy-MM").unwrap().read("1990-01"), None, "a day is missing");
    }
}
