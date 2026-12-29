// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A private key skips the malware scan, so nothing but one may pass for it:
//! the whole file has to be PEM text or a single PKCS#12 structure.

use super::CheckError;
use sequent_core::types::hasura::core::UploadRefusal;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_BYTES: u64 = 64 * 1024;
const PEM_BEGIN: &str = "-----BEGIN ";
const PEM_PRIVATE_KEY: &str = "PRIVATE KEY-----";
const PEM_MIME_TYPE: &str = "application/x-pem-file";
const PKCS12_MIME_TYPE: &str = "application/x-pkcs12";
const DER_SEQUENCE: u8 = 0x30;
/// `INTEGER 3`, the version every PKCS#12 file starts with.
const PKCS12_VERSION: [u8; 3] = [0x02, 0x01, 0x03];

pub(super) fn check(path: &Path) -> Result<&'static str, CheckError> {
    let mut content = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut content))
        .map_err(|error| CheckError::Unavailable(error.into()))?;
    if content.len() as u64 > MAX_BYTES {
        return Err(CheckError::Refused(UploadRefusal::TooLarge));
    }
    if is_pem_key(&content) {
        Ok(PEM_MIME_TYPE)
    } else if is_pkcs12(&content) {
        Ok(PKCS12_MIME_TYPE)
    } else {
        Err(CheckError::Refused(UploadRefusal::WrongType))
    }
}

fn is_pem_key(content: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(content) else {
        return false;
    };
    text.contains(PEM_BEGIN)
        && text.contains(PEM_PRIVATE_KEY)
        && text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
}

/// Reads the outer DER header, which has to span exactly the whole file.
fn is_pkcs12(content: &[u8]) -> bool {
    let [DER_SEQUENCE, first, rest @ ..] = content else {
        return false;
    };
    let (length, body) = match *first {
        short @ 0..=0x7f => (usize::from(short), rest),
        // Indefinite length, ended by two zero bytes.
        0x80 => match rest.strip_suffix(&[0, 0]) {
            Some(body) => (body.len(), body),
            None => return false,
        },
        long @ 0x81..=0x83 => {
            let (length, body) = rest.split_at_checked(usize::from(long & 0x7f)).unzip();
            let (Some(length), Some(body)) = (length, body) else {
                return false;
            };
            let length = length
                .iter()
                .fold(0, |total, byte| total << 8 | usize::from(*byte));
            (length, body)
        }
        _ => return false,
    };
    body.len() == length && body.starts_with(&PKCS12_VERSION)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use openssl::ec::{EcGroup, EcKey};
    use openssl::nid::Nid;
    use openssl::pkcs12::Pkcs12;
    use openssl::pkey::{PKey, Private};

    fn key() -> PKey<Private> {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
    }

    pub(crate) fn pem_key() -> String {
        String::from_utf8(key().private_key_to_pem_pkcs8().unwrap()).unwrap()
    }

    fn refused(content: &[u8]) -> bool {
        !is_pem_key(content) && !is_pkcs12(content)
    }

    #[test]
    fn only_a_private_key_passes_for_one() {
        assert!(is_pem_key(pem_key().as_bytes()));
        let pkcs12 = Pkcs12::builder()
            .pkey(&key())
            .build2("password")
            .unwrap()
            .to_der()
            .unwrap();
        assert!(is_pkcs12(&pkcs12));

        let mut appended = pkcs12.clone();
        appended.extend(b"MZ and more");
        let mut binary_tail = pem_key().into_bytes();
        binary_tail.extend(b"\0\x01MZ");
        for other in [
            &appended[..],
            &pkcs12[..pkcs12.len() - 1],
            &binary_tail,
            b"username\nana\n",
            b"\x7fELF\x02\x01\x01",
            b"\x30",
            b"\x30\x82\x01",
            b"",
        ] {
            assert!(refused(other));
        }
    }
}
