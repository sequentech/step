// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Secrets of people that the platform has sealed into an attribute, as `seqenc:v1:…`. We only compare them with what
//! somebody types. The platform makes the values, so the format is the one that it has.
//!
//! Each value has a key of its own for the tenant, the event, the person and the attribute: one that was copied to
//! somebody else does not open there.

use ironkeep::{
    ik_core::Realm,
    ik_crypto::{Secret, chacha, digest, encoding},
};
use zeroize::Zeroizing;

const PREFIX: &str = "seqenc:v1:";
/// Characters of a value, with the prefix.
const LONGEST: usize = 255;
/// Values of one attribute.
const MOST: usize = 100;
/// Bytes of a secret.
const MAX_SECRET: usize = 150;
const TAG: usize = 16;
const NONCE: usize = 12;
/// Of the size that stands before the sealed bytes.
const SIZE: usize = 4;
const LABEL: &[u8] = b"sequent-voter-secret-attribute-v1";

/// The key of the platform from which those of the values come.
pub struct Master(Zeroizing<Vec<u8>>);

impl Master {
    /// Reads 32 bytes in hexadecimal digits.
    pub fn read(text: &str) -> Option<Self> {
        let bytes = Zeroizing::new(encoding::from_hex(text).filter(|_| text.len() == 64)?);
        Some(Self(bytes))
    }

    /// The one of this program: the variable `MASTER_SECRET`.
    pub fn of_program() -> Option<Self> {
        Self::read(&Zeroizing::new(std::env::var("MASTER_SECRET").ok()?))
    }
}

/// The tenant and the event of a realm for one event: `tenant-{id}-event-{id}`.
pub fn event_of(realm: &Realm) -> Option<(&str, &str)> {
    event_in(&realm.name)
}

fn event_in(name: &str) -> Option<(&str, &str)> {
    let (tenant, event) = name.strip_prefix("tenant-")?.split_once("-event-")?;
    (!tenant.trim().is_empty() && !event.trim().is_empty()).then_some((tenant, event))
}

/// Whose value it is.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub tenant: &'a str,
    pub event: &'a str,
    pub user: &'a str,
    pub attribute: &'a str,
}

/// Whether `given` is one of the secrets in `values`. All of them are looked at, whatever the first ones say. One that does
/// not open is reason enough to say no: nobody but the platform should have written there.
pub fn is_one_of(master: &Master, scope: Scope<'_>, values: &[String], given: &Secret) -> bool {
    let typed = given.expose().as_bytes();
    let key = key_of(master, scope);
    let wanted = digest::sha256(typed);
    let (mut found, mut is_sound) = (false, true);
    for value in values.iter().take(MOST) {
        match open(&key, value) {
            Some(secret) => found |= digest::ct_eq(&digest::sha256(secret.as_slice()), &wanted),
            None => is_sound = false,
        }
    }
    found && is_sound && values.len() <= MOST && !given.expose().trim().is_empty() && typed.len() <= MAX_SECRET
}

/// HKDF with SHA-256 (RFC 5869), for one block.
fn key_of(master: &Master, scope: Scope<'_>) -> Zeroizing<[u8; 32]> {
    let Scope { tenant, event, user, attribute } = scope;
    let root = Zeroizing::new(digest::hmac_sha256(LABEL, &master.0));
    let info = format!("tenant={tenant};event={event};user={user};attribute={attribute}\u{1}");
    Zeroizing::new(digest::hmac_sha256(root.as_slice(), info.as_bytes()))
}

fn open(key: &[u8; 32], value: &str) -> Option<Zeroizing<Vec<u8>>> {
    let text = value.strip_prefix(PREFIX).filter(|_| value.len() <= LONGEST)?;
    let bytes = encoding::from_b64url(text)?;
    // One value has one form: neither padding nor bits that say nothing.
    if encoding::b64url(&bytes) != text {
        return None;
    }
    let (size, rest) = bytes.split_first_chunk::<SIZE>()?;
    let size = usize::try_from(u32::from_le_bytes(*size)).ok()?;
    if !(TAG..=TAG + MAX_SECRET).contains(&size) || rest.len() != size + NONCE {
        return None;
    }
    let (sealed, nonce) = rest.split_last_chunk::<NONCE>()?;
    chacha::open(key, *nonce, b"", sealed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

    use super::*;
    use std::collections::BTreeMap;

    /// The example that the platform and the module for Keycloak are tested with too.
    fn example() -> BTreeMap<String, String> {
        serde_json::from_str(include_str!("testdata/voter-secret-v1.json")).unwrap()
    }

    fn opens(v: &BTreeMap<String, String>, given: &str, values: &[&str]) -> bool {
        let values: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        let scope = Scope { tenant: &v["tenant"], event: &v["event"], user: &v["user"], attribute: &v["attribute"] };
        is_one_of(&Master::read(&v["master"]).unwrap(), scope, &values, &Secret::new(given))
    }

    #[test]
    fn the_example_of_the_platform_opens() {
        let v = example();
        let (good, other, plain) = (v["envelope"].as_str(), v["alternate_envelope"].as_str(), v["plaintext"].as_str());
        assert!(opens(&v, plain, &[good]));
        assert!(opens(&v, plain, &[good, good]));
        assert!(opens(&v, plain, &[other, good]));
        assert!(opens(&v, "different", &[good, other]));
        assert!(!opens(&v, plain, &[]));
        assert!(!opens(&v, plain, &[good; MOST + 1]));
        for wrong in ["", " ", "abç 0123", "Abc 0123", "Abç 0123 ", &"x".repeat(MAX_SECRET + 1)] {
            assert!(!opens(&v, wrong, &[good]), "{wrong}");
        }
    }

    #[test]
    fn a_value_belongs_to_one_place() {
        for part in ["master", "tenant", "event", "user", "attribute"] {
            let mut v = example();
            v.insert(part.to_owned(), if part == "master" { "00".repeat(32) } else { "different".to_owned() });
            assert!(!opens(&v, &v["plaintext"], &[&v["envelope"]]), "{part}");
        }
    }

    #[test]
    fn whatever_is_damaged_does_not_count() {
        let v = example();
        let (good, plain) = (v["envelope"].as_str(), v["plaintext"].as_str());
        let bad = [
            plain.to_owned(),
            good.replacen("v1", "v2", 1),
            format!("{good}="),
            format!("{good}AAAA"),
            format!("{PREFIX}AAAA"),
            format!("{}_{}", &good[..25], &good[26..]),
            format!("{PREFIX}{}", "a".repeat(256)),
        ];
        for bad in &bad {
            assert!(!opens(&v, plain, &[bad]), "{bad}");
            assert!(!opens(&v, plain, &[good, bad]), "{bad}");
        }
    }

    #[test]
    fn keys_and_names_are_read_strictly() {
        assert!(Master::read(&"ab".repeat(32)).is_some());
        for wrong in ["", "ab", &"zz".repeat(32), &"ab".repeat(33)] {
            assert!(Master::read(wrong).is_none(), "{wrong}");
        }
        assert_eq!(event_in("tenant-a-b-event-c-d"), Some(("a-b", "c-d")));
        for wrong in ["master", "tenant-a", "tenant--event-b", "tenant-a-event-", "x-a-event-b"] {
            assert_eq!(event_in(wrong), None, "{wrong}");
        }
    }
}
