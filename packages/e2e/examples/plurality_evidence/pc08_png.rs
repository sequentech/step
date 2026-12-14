// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

pub fn valid_png(data: &[u8]) -> bool {
    let word = |bytes: &[u8]| u32::from_be_bytes(bytes[..4].try_into().unwrap());
    let Some(mut rest) = data.strip_prefix(MAGIC) else {
        return false;
    };
    let mut first = true;
    let mut seen_data = false;
    while rest.len() >= 12 {
        let len = word(rest) as usize;
        if len > rest.len() - 12 || crc32fast::hash(&rest[4..8 + len]) != word(&rest[8 + len..]) {
            return false;
        }
        match &rest[4..8] {
            b"IHDR" if first && len == 13 => {
                if !(120..=1280).contains(&word(&rest[8..]))
                    || !(180..900).contains(&word(&rest[12..]))
                {
                    return false;
                }
            }
            b"IDAT" if !first && len > 0 => seen_data = true,
            b"IEND" => return len == 0 && seen_data && rest.len() == 12,
            _ => return false,
        }
        first = false;
        rest = &rest[12 + len..];
    }
    false
}
