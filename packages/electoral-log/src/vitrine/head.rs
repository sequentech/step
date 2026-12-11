// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! head0: the `ballots` checkpoint a voting device commits to in Tracking ID
//! v3 (Vitrine v43 contract, PLAN 3.5). The device sends the checkpoint note;
//! the ballot box keeps its size, root, log-time and the log-time
//! cosignature, which a verifier checks with the policy's `log-time` key.

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};

use super::entry::HeadZero;
use super::note::{split_note, Vkey};

/// The profile's default `max-age` of head0, in seconds.
pub const HEAD_MAX_AGE: u64 = 600;
/// A log-time (timestamped Ed25519 cosignature) vkey's type byte.
const ALG_COSIGNATURE_V1: u8 = 0x04;
const KEY_HASH_SIZE: usize = 4;

/// The message a log-time cosignature signs.
pub fn cosignature_message(time: u64, origin: &str, size: u64, root: &[u8; 32]) -> String {
    format!(
        "cosignature/v1\ntime {time}\n{origin}\n{size}\n{}\n",
        STANDARD.encode(root)
    )
}

fn log_time_key(vkey: &Vkey) -> Result<VerifyingKey> {
    ensure!(
        vkey.alg == ALG_COSIGNATURE_V1,
        "the log-time key is not a cosignature/v1 key"
    );
    let key: [u8; 32] = vkey
        .key
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("a log-time key has 32 bytes"))?;
    VerifyingKey::from_bytes(&key).context("the log-time key is not an Ed25519 key")
}

/// Checks head0's log-time cosignature under the policy's `log-time` key of
/// the log whose origin is `origin`.
pub fn verify_head0(head: &HeadZero, origin: &str, log_time_vkey: &Vkey) -> Result<()> {
    let key = log_time_key(log_time_vkey)?;
    let message = cosignature_message(head.time, origin, head.size, &head.root);
    key.verify_strict(message.as_bytes(), &Signature::from_bytes(&head.sig))
        .map_err(|_| anyhow!("head0's log-time cosignature does not verify"))
}

/// Reads head0 from a checkpoint note of the log `origin` and checks its
/// log-time cosignature (the signature line named like the log-time key,
/// with its key ID).
pub fn parse_head0(note: &str, origin: &str, log_time_vkey: &Vkey) -> Result<HeadZero> {
    let (text, signatures) = split_note(note)?;
    let mut lines = text.lines();
    let (Some(first), Some(size), Some(root)) = (lines.next(), lines.next(), lines.next()) else {
        bail!("a checkpoint has an origin, a size and a root");
    };
    ensure!(first == origin, "the checkpoint is not from this log");
    ensure!(
        !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit()) && (size == "0" || !size.starts_with('0')),
        "a checkpoint size is a decimal number"
    );
    let size: u64 = size.parse().context("a checkpoint size fits in 64 bits")?;
    let root: [u8; 32] = STANDARD
        .decode(root)
        .context("a checkpoint root is base64")?
        .try_into()
        .map_err(|_| anyhow!("a checkpoint root has 32 bytes"))?;
    let prefix = format!("{}{} ", super::note::SIGNATURE_PREFIX, log_time_vkey.name);
    let mut cosignature = None;
    for line in signatures {
        let Some(sig) = line.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let sig = STANDARD.decode(sig).context("a signature is base64")?;
        if sig.len() != KEY_HASH_SIZE + 8 + 64 || sig[..KEY_HASH_SIZE] != log_time_vkey.key_hash {
            continue;
        }
        cosignature = Some(sig);
        break;
    }
    let sig = cosignature.ok_or_else(|| anyhow!("the checkpoint has no log-time cosignature"))?;
    let time = u64::from_be_bytes(sig[KEY_HASH_SIZE..KEY_HASH_SIZE + 8].try_into()?);
    let head = HeadZero {
        size,
        root,
        time,
        sig: sig[KEY_HASH_SIZE + 8..].try_into()?,
    };
    verify_head0(&head, origin, log_time_vkey)?;
    Ok(head)
}

/// Whether head0 is fresh for a ballot accepted at `accepted_at`: at most
/// `max_age` seconds old (and not from the future), or the log is frozen in a
/// quiet period that started at or before `head_time + max_age`.
pub fn head_is_fresh(
    head_time: u64,
    accepted_at: u64,
    max_age: u64,
    quiet_since: Option<u64>,
) -> bool {
    if head_time > accepted_at {
        return false;
    }
    accepted_at - head_time <= max_age
        || quiet_since.is_some_and(|since| since <= head_time.saturating_add(max_age))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vitrine::note::key_hash;

    // spike/vectors-v43.json
    const ORIGIN: &str = "example.org/ballots";
    const KEY: &str = "fd1724385aa0c75b64fb78cd602fa1d991fdebf76b13c58ed702eac835e9f618";
    const ROOT: &str = "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd";
    const SIG: &str = "1e41cba010d81d9b0b9134d778e6fdcc74256b42d9535f3988c87d80d42b37e03f261f613ebbbfce611628cc9fd6f1ba3d69ae0a669362ef470566196a6fc60d";

    fn vkey() -> Vkey {
        let key = hex::decode(KEY).unwrap();
        Vkey {
            name: ORIGIN.into(),
            key_hash: key_hash(ORIGIN, ALG_COSIGNATURE_V1, &key),
            alg: ALG_COSIGNATURE_V1,
            key,
        }
    }

    fn note(time: u64, sig: &[u8]) -> String {
        let root = STANDARD.encode(hex::decode(ROOT).unwrap());
        let mut line = vkey().key_hash.to_vec();
        line.extend_from_slice(&time.to_be_bytes());
        line.extend_from_slice(sig);
        format!(
            "{ORIGIN}\n1234\n{root}\n\n\u{2014} other.example/w AAAAAAAAAAAAAAAA\n\u{2014} {ORIGIN} {}\n",
            STANDARD.encode(line)
        )
    }

    #[test]
    fn the_vector_head0_verifies() {
        let sig = hex::decode(SIG).unwrap();
        let head = parse_head0(&note(1_793_001_700, &sig), ORIGIN, &vkey()).unwrap();
        assert_eq!(head.size, 1234);
        assert_eq!(hex::encode(head.root), ROOT);
        assert_eq!(head.time, 1_793_001_700);
        assert_eq!(hex::encode(head.sig), SIG);
        verify_head0(&head, ORIGIN, &vkey()).unwrap();
    }

    #[test]
    fn a_changed_head0_is_refused() {
        let sig = hex::decode(SIG).unwrap();
        assert!(parse_head0(&note(1_793_001_701, &sig), ORIGIN, &vkey()).is_err());
        assert!(parse_head0(&note(1_793_001_700, &sig), "example.org/other", &vkey()).is_err());
        let mut bad = sig.clone();
        bad[0] ^= 1;
        assert!(parse_head0(&note(1_793_001_700, &bad), ORIGIN, &vkey()).is_err());
        let mut other = vkey();
        other.alg = 1;
        assert!(parse_head0(&note(1_793_001_700, &sig), ORIGIN, &other).is_err());
    }

    #[test]
    fn freshness_allows_ten_minutes_or_a_quiet_log() {
        assert!(head_is_fresh(1_000, 1_600, HEAD_MAX_AGE, None));
        assert!(!head_is_fresh(1_000, 1_601, HEAD_MAX_AGE, None));
        assert!(!head_is_fresh(1_001, 1_000, HEAD_MAX_AGE, None));
        assert!(head_is_fresh(1_000, 9_000, HEAD_MAX_AGE, Some(1_600)));
        assert!(!head_is_fresh(1_000, 9_000, HEAD_MAX_AGE, Some(1_601)));
    }
}
