// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A short name for an application, which a voter can read to the support on the phone.

use ironkeep::ik_crypto::digest;

/// Without letters that look like digits or like each other.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Letters that name an application, five bits each.
const LETTERS: u32 = 8;

/// The reference of an application: two groups of four letters from its id. Others compute the same.
pub fn support_reference(application: &str) -> Option<String> {
    let id = application.trim().to_lowercase();
    if id.is_empty() {
        return None;
    }
    let hash = digest::sha256(format!("application:{id}"));
    // The first 40 bits, as eight digits of 32.
    let number = hash.iter().take(5).fold(0_u64, |number, byte| (number << 8) | u64::from(*byte));
    let letter = |place: u32| {
        let digit = usize::try_from((number >> (5 * (LETTERS - 1 - place))) & 31).unwrap_or_default();
        ALPHABET.get(digit).copied().map_or('0', char::from)
    };
    let (first, second) = (0..LETTERS / 2, LETTERS / 2..LETTERS);
    Some(first.map(letter).chain(['-']).chain(second.map(letter)).collect())
}

#[cfg(test)]
mod tests {
    use super::support_reference;

    const APPLICATION: &str = "7f0c2a9e-1b3d-4c5e-8f60-123456789abc";

    #[test]
    fn an_application_always_has_the_same_reference() {
        // Others compute it too: this one must never change.
        assert_eq!(support_reference(APPLICATION).as_deref(), Some("65SR-MSSD"));
        assert_eq!(support_reference(&format!(" {} ", APPLICATION.to_uppercase())).as_deref(), Some("65SR-MSSD"));
        assert_ne!(support_reference("7f0c2a9e-1b3d-4c5e-8f60-123456789abd"), support_reference(APPLICATION));
    }

    #[test]
    fn there_is_no_reference_without_an_application() {
        assert_eq!((support_reference(""), support_reference(" ")), (None, None));
    }
}
