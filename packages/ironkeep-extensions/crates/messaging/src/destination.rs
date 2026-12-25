// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Addresses and numbers: which ones are fine, and what of them can be shown and logged.

use crate::channel::Channel;
use ironkeep::ik_core::profile;

/// Characters of a mail address.
pub const LONGEST_MAIL: usize = 255;
/// Of the part before the `@`, as the standard has it.
const LONGEST_LOCAL: usize = 64;
const DOTS: &str = "•••";

/// The country codes and those of services without a country. None is the beginning of another one, so the first that
/// fits is the code. The rest of the platform has the same list.
const CALLING_CODES: &str = "\
    1 7 20 27 30 31 32 33 34 36 39 40 41 43 44 45 46 47 48 49 51 52 53 54 55 56 57 58 60 61 62 63 64 65 66 \
    81 82 84 86 90 91 92 93 94 95 98 211 212 213 216 218 220 221 222 223 224 225 226 227 228 229 230 231 \
    232 233 234 235 236 237 238 239 240 241 242 243 244 245 246 247 248 249 250 251 252 253 254 255 256 257 \
    258 260 261 262 263 264 265 266 267 268 269 290 291 297 298 299 350 351 352 353 354 355 356 357 358 359 \
    370 371 372 373 374 375 376 377 378 379 380 381 382 383 385 386 387 389 420 421 423 500 501 502 503 504 \
    505 506 507 508 509 590 591 592 593 594 595 596 597 598 599 670 672 673 674 675 676 677 678 679 680 681 \
    682 683 685 686 687 688 689 690 691 692 850 852 853 855 856 880 886 960 961 962 963 964 965 966 967 968 \
    970 971 972 973 974 975 976 977 992 993 994 995 996 998 800 808 870 878 881 882 883 888 979 \
    ";

/// Whether this is a phone number as the platform stores them: `+`, and 7 to 15 digits of which the first is not 0.
pub fn is_number(text: &str) -> bool {
    let Some(digits) = text.strip_prefix('+') else { return false };
    (7..=15).contains(&digits.len()) && !digits.starts_with('0') && are_digits(digits)
}

/// A number without what people write between its digits. The platform stores and compares numbers like this: one phone
/// is one contact, however somebody writes it.
pub fn normalize_number(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '(' | ')' | '.')).collect()
}

/// A mail address as the platform stores them, in lower case. None if it is not one.
pub fn normalize_mail(text: &str) -> Option<String> {
    let mail = text.trim().to_lowercase();
    let is_short = mail.chars().count() <= LONGEST_MAIL;
    (is_short && has_parts(&mail) && profile::is_email(&mail, LONGEST_LOCAL)).then_some(mail)
}

fn has_parts(mail: &str) -> bool {
    let Some((local, domain)) = mail.split_once('@') else { return false };
    !local.is_empty() && !mail.contains(char::is_whitespace) && domain.contains('.') && !domain.starts_with('.')
}

/// What of a destination may be seen by somebody who should know it, and by people who read the logs.
pub fn mask(channel: Channel, destination: &str) -> String {
    if destination.trim().is_empty() {
        return String::new();
    }
    let masked = match channel {
        Channel::Email => mask_mail(destination),
        Channel::Sms | Channel::Whatsapp | Channel::Viber => mask_number(destination),
        Channel::Messenger => mask_id(destination),
    };
    masked.unwrap_or_else(|| DOTS.to_owned())
}

/// The same for a page. An id of Messenger tells people nothing, so nothing is shown.
pub fn display(channel: Channel, destination: &str) -> String {
    if channel == Channel::Messenger { String::new() } else { mask(channel, destination) }
}

fn mask_mail(mail: &str) -> Option<String> {
    let mail = mail.trim().to_lowercase();
    let (local, domain) = mail.split_once('@').filter(|_| has_parts(&mail))?;
    // Never all of it.
    let shown = local.chars().count().saturating_sub(1).min(2);
    let start: String = local.chars().take(shown).collect();
    Some(format!("{start}••••••••@{domain}"))
}

fn mask_number(number: &str) -> Option<String> {
    let compact = normalize_number(number);
    let digits = compact.strip_prefix('+')?;
    if !(8..=15).contains(&digits.len()) || !are_digits(digits) {
        return None;
    }
    let code = calling_code(digits)?;
    let national = digits.strip_prefix(code)?;
    Some(format!("+{code} {DOTS} {DOTS} {}", last_three(national)))
}

fn mask_id(id: &str) -> Option<String> {
    let id = id.trim();
    are_digits(id).then(|| format!("{DOTS} {}", last_three(id)))
}

/// The country code that a number without its `+` begins with.
pub fn calling_code(digits: &str) -> Option<&str> {
    let is_code = |start: &&str| CALLING_CODES.split_ascii_whitespace().any(|code| code == *start);
    (1..=3).filter_map(|length| digits.get(..length)).find(is_code)
}

fn last_three(digits: &str) -> &str {
    digits.get(digits.len().saturating_sub(3)..).unwrap_or_default()
}

fn are_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_show_a_little() {
        let cases = [
            (Channel::Whatsapp, "+966512345567", "+966 ••• ••• 567"),
            (Channel::Sms, "+34 600-111 (222)", "+34 ••• ••• 222"),
            (Channel::Viber, "600111222", "•••"),
            (Channel::Sms, "+1234567", "•••"),
            (Channel::Sms, "+999123456789", "•••"),
            (Channel::Sms, "+34600a11222", "•••"),
            (Channel::Email, "Maria@Example.org", "ma••••••••@example.org"),
            (Channel::Email, "ab@example.org", "a••••••••@example.org"),
            (Channel::Email, "a@example.org", "••••••••@example.org"),
            (Channel::Email, "ññññ@example.org", "ññ••••••••@example.org"),
            (Channel::Email, "nobody", "•••"),
            (Channel::Email, "a@.org", "•••"),
            (Channel::Messenger, "1234567890", "••• 890"),
            (Channel::Messenger, "12", "••• 12"),
            (Channel::Messenger, "page", "•••"),
            (Channel::Sms, "  ", ""),
        ];
        for (channel, destination, expected) in cases {
            assert_eq!(mask(channel, destination), expected, "{channel} {destination}");
        }
        assert_eq!(display(Channel::Messenger, "1234567890"), "");
    }

    #[test]
    fn numbers_and_addresses_are_checked() {
        for good in ["+34600111222", "+1234567", "+123456789012345"] {
            assert!(is_number(good), "{good}");
        }
        for bad in ["34600111222", "+0600111222", "+123456", "+1234567890123456", "+34 600111222", "+34600111222\n", ""]
        {
            assert!(!is_number(bad), "{bad:?}");
        }
        let long = format!("{}@example.org", "a".repeat(250));
        let cases = [
            (" Voter@Example.ORG ", Some("voter@example.org")),
            ("voter@localhost", None),
            ("voter@.org", None),
            ("@example.org", None),
            ("two words@example.org", None),
            ("a@b@example.org", None),
            (long.as_str(), None),
        ];
        for (text, expected) in cases {
            assert_eq!(normalize_mail(text).as_deref(), expected, "{text}");
        }
    }

    #[test]
    fn no_calling_code_begins_another() {
        let codes: Vec<_> = CALLING_CODES.split_ascii_whitespace().collect();
        assert!(codes.len() > 200);
        for code in &codes {
            assert_eq!(calling_code(&format!("{code}5555")), Some(*code));
        }
    }
}
