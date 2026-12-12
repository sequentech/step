// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! head0: the `ballots` checkpoint a voting device commits to in Tracking ID
//! v3 (Vitrine v43 contract, PLAN 3.5). The device sends the checkpoint note;
//! the ballot box keeps its size, root, log-time, the log-time cosignature
//! (checked with the policy's `log-time` key) and the log's own signature
//! over the checkpoint body (checked with the policy's `log` key).

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};

use super::entry::HeadZero;
use super::note::{split_note, Vkey};

/// The profile's default `max-age` of head0, in seconds.
pub const HEAD_MAX_AGE: u64 = 600;
/// How far head0's log time may be ahead of the ballot box's clock, in
/// seconds (the SDK's `HEAD_SKEW`). The entry is then accepted at head0's
/// time, so that the `log-head` rule (head_time <= accepted_at) holds.
pub const HEAD_SKEW: u64 = 60;
/// The longest checkpoint note read as head0: a checkpoint with dozens of
/// witness cosignatures fits; anything longer is not parsed.
pub const MAX_HEAD0_BYTES: usize = 8 * 1024;
/// A log-time (timestamped Ed25519 cosignature) vkey's type byte.
const ALG_COSIGNATURE_V1: u8 = 0x04;
/// A log's own (Ed25519) vkey's type byte.
const ALG_ED25519: u8 = 0x01;
const KEY_HASH_SIZE: usize = 4;

/// The message a log-time cosignature signs.
pub fn cosignature_message(time: u64, origin: &str, size: u64, root: &[u8; 32]) -> String {
    format!(
        "cosignature/v1\ntime {time}\n{origin}\n{size}\n{}\n",
        STANDARD.encode(root)
    )
}

/// The checkpoint body the log's own key signs.
pub fn checkpoint_body(origin: &str, size: u64, root: &[u8; 32]) -> String {
    format!("{origin}\n{size}\n{}\n", STANDARD.encode(root))
}

fn ed25519_key(vkey: &Vkey, alg: u8, what: &str) -> Result<VerifyingKey> {
    ensure!(vkey.alg == alg, "the {what} key has the wrong type");
    let key: [u8; 32] = vkey
        .key
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("a {what} key has 32 bytes"))?;
    VerifyingKey::from_bytes(&key).with_context(|| format!("the {what} key is not an Ed25519 key"))
}

/// Checks head0's log-time cosignature under the policy's `log-time` key and
/// its log signature under the `log` key of the log whose origin is `origin`.
pub fn verify_head0(
    head: &HeadZero,
    origin: &str,
    log_vkey: &Vkey,
    log_time_vkey: &Vkey,
) -> Result<()> {
    let key = ed25519_key(log_time_vkey, ALG_COSIGNATURE_V1, "log-time")?;
    let message = cosignature_message(head.time, origin, head.size, &head.root);
    key.verify_strict(message.as_bytes(), &Signature::from_bytes(&head.sig))
        .map_err(|_| anyhow!("head0's log-time cosignature does not verify"))?;
    let key = ed25519_key(log_vkey, ALG_ED25519, "log")?;
    let body = checkpoint_body(origin, head.size, &head.root);
    key.verify_strict(body.as_bytes(), &Signature::from_bytes(&head.log_sig))
        .map_err(|_| anyhow!("head0's log signature does not verify"))
}

/// The signature bytes after the key ID of the first line signed by `vkey`
/// with `len` bytes of signature data.
fn signature_line<'a>(
    signatures: impl IntoIterator<Item = &'a str>,
    vkey: &Vkey,
    len: usize,
) -> Result<Option<Vec<u8>>> {
    let prefix = format!("{}{} ", super::note::SIGNATURE_PREFIX, vkey.name);
    for line in signatures {
        let Some(sig) = line.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let sig = STANDARD.decode(sig).context("a signature is base64")?;
        if sig.len() == KEY_HASH_SIZE + len && sig[..KEY_HASH_SIZE] == vkey.key_hash {
            return Ok(Some(sig[KEY_HASH_SIZE..].to_vec()));
        }
    }
    Ok(None)
}

/// Reads head0 from a checkpoint note of the log `origin` and checks its
/// log-time cosignature and the log's signature (the signature lines named
/// like each key, with its key ID).
pub fn parse_head0(
    note: &str,
    origin: &str,
    log_vkey: &Vkey,
    log_time_vkey: &Vkey,
) -> Result<HeadZero> {
    ensure!(
        note.len() <= MAX_HEAD0_BYTES,
        "a checkpoint note has at most {MAX_HEAD0_BYTES} bytes"
    );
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
    let signatures: Vec<&str> = signatures.into_iter().collect();
    let sig = signature_line(signatures.iter().copied(), log_time_vkey, 8 + 64)?
        .ok_or_else(|| anyhow!("the checkpoint has no log-time cosignature"))?;
    let log_sig = signature_line(signatures.iter().copied(), log_vkey, 64)?
        .ok_or_else(|| anyhow!("the checkpoint has no signature of the log"))?;
    let head = HeadZero {
        size,
        root,
        time: u64::from_be_bytes(sig[..8].try_into()?),
        sig: sig[8..].try_into()?,
        log_sig: log_sig.as_slice().try_into()?,
    };
    verify_head0(&head, origin, log_vkey, log_time_vkey)?;
    Ok(head)
}

/// When the ballot box accepts a ballot committed to head0 at `now` (its
/// own clock): `now`, or head0's time when the log's clock is ahead by at most
/// `HEAD_SKEW` seconds; `None` when head0 is not fresh. Fresh means what the
/// profile's `log-head` rule checks against the entry's `accepted_at`: at
/// most `max_age` seconds old, or the frozen head of a quiet period that
/// started at `quiet_since` (at or before `head_time + max_age`, and not
/// after the ballot is accepted).
pub fn head_accepted_at(
    head_time: u64,
    now: u64,
    max_age: u64,
    quiet_since: Option<u64>,
) -> Option<u64> {
    if head_time > now.saturating_add(HEAD_SKEW) {
        return None;
    }
    let accepted_at = now.max(head_time);
    let age = accepted_at - head_time;
    let frozen = quiet_since
        .is_some_and(|since| since <= head_time.saturating_add(max_age) && accepted_at >= since);
    (age <= max_age || frozen).then_some(accepted_at)
}

/// Whether head0 is fresh for a ballot accepted at `now`: see
/// `head_accepted_at`.
pub fn head_is_fresh(head_time: u64, now: u64, max_age: u64, quiet_since: Option<u64>) -> bool {
    head_accepted_at(head_time, now, max_age, quiet_since).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vitrine::note::key_hash;

    // spike/vectors-v43.json
    const ORIGIN: &str = "example.org/ballots";
    const KEY: &str = "fd1724385aa0c75b64fb78cd602fa1d991fdebf76b13c58ed702eac835e9f618";
    const LOG_KEY: &str = "66be7e332c7a453332bd9d0a7f7db055f5c5ef1a06ada66d98b39fb6810c473a";
    const ROOT: &str = "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd";
    const SIG: &str = "1e41cba010d81d9b0b9134d778e6fdcc74256b42d9535f3988c87d80d42b37e03f261f613ebbbfce611628cc9fd6f1ba3d69ae0a669362ef470566196a6fc60d";
    const LOG_SIG: &str = "71004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101";

    fn vkey_of(alg: u8, key: &str) -> Vkey {
        let key = hex::decode(key).unwrap();
        Vkey {
            name: ORIGIN.into(),
            key_hash: key_hash(ORIGIN, alg, &key),
            alg,
            key,
        }
    }

    fn vkey() -> Vkey {
        vkey_of(ALG_COSIGNATURE_V1, KEY)
    }

    fn log_vkey() -> Vkey {
        vkey_of(ALG_ED25519, LOG_KEY)
    }

    fn note(time: u64, sig: &[u8], log_sig: &[u8]) -> String {
        let root = STANDARD.encode(hex::decode(ROOT).unwrap());
        let mut line = vkey().key_hash.to_vec();
        line.extend_from_slice(&time.to_be_bytes());
        line.extend_from_slice(sig);
        let mut log_line = log_vkey().key_hash.to_vec();
        log_line.extend_from_slice(log_sig);
        format!(
            "{ORIGIN}\n1234\n{root}\n\n\u{2014} {ORIGIN} {}\n\u{2014} other.example/w AAAAAAAAAAAAAAAA\n\u{2014} {ORIGIN} {}\n",
            STANDARD.encode(log_line),
            STANDARD.encode(line)
        )
    }

    fn sigs() -> (Vec<u8>, Vec<u8>) {
        (hex::decode(SIG).unwrap(), hex::decode(LOG_SIG).unwrap())
    }

    #[test]
    fn the_vector_log_key_is_seed_0x0b() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[0x0b; 32]);
        assert_eq!(hex::encode(key.verifying_key().as_bytes()), LOG_KEY);
    }

    #[test]
    fn the_vector_head0_verifies() {
        let (sig, log_sig) = sigs();
        let head = parse_head0(&note(1_793_001_700, &sig, &log_sig), ORIGIN, &log_vkey(), &vkey())
            .unwrap();
        assert_eq!(head.size, 1234);
        assert_eq!(hex::encode(head.root), ROOT);
        assert_eq!(head.time, 1_793_001_700);
        assert_eq!(hex::encode(head.sig), SIG);
        assert_eq!(hex::encode(head.log_sig), LOG_SIG);
        verify_head0(&head, ORIGIN, &log_vkey(), &vkey()).unwrap();
    }

    #[test]
    fn a_changed_head0_is_refused() {
        let (sig, log_sig) = sigs();
        let parse = |note: &str, origin: &str, log: &Vkey, time: &Vkey| {
            parse_head0(note, origin, log, time).is_err()
        };
        assert!(parse(&note(1_793_001_701, &sig, &log_sig), ORIGIN, &log_vkey(), &vkey()));
        assert!(parse(&note(1_793_001_700, &sig, &log_sig), "example.org/other", &log_vkey(), &vkey()));
        let mut bad = sig.clone();
        bad[0] ^= 1;
        assert!(parse(&note(1_793_001_700, &bad, &log_sig), ORIGIN, &log_vkey(), &vkey()));
        let mut bad_log = log_sig.clone();
        bad_log[0] ^= 1;
        assert!(parse(&note(1_793_001_700, &sig, &bad_log), ORIGIN, &log_vkey(), &vkey()));
        let mut other = vkey();
        other.alg = 1;
        assert!(parse(&note(1_793_001_700, &sig, &log_sig), ORIGIN, &log_vkey(), &other));
        // The log-time key is not the log key.
        assert!(parse(&note(1_793_001_700, &sig, &log_sig), ORIGIN, &vkey(), &vkey()));
    }

    #[test]
    fn a_head0_without_the_logs_signature_is_refused() {
        let (sig, _) = sigs();
        let root = STANDARD.encode(hex::decode(ROOT).unwrap());
        let mut line = vkey().key_hash.to_vec();
        line.extend_from_slice(&1_793_001_700u64.to_be_bytes());
        line.extend_from_slice(&sig);
        let note = format!("{ORIGIN}\n1234\n{root}\n\n\u{2014} {ORIGIN} {}\n", STANDARD.encode(line));
        assert!(parse_head0(&note, ORIGIN, &log_vkey(), &vkey()).is_err());
    }

    #[test]
    fn freshness_allows_ten_minutes_or_a_quiet_log() {
        assert!(head_is_fresh(1_000, 1_600, HEAD_MAX_AGE, None));
        assert!(!head_is_fresh(1_000, 1_601, HEAD_MAX_AGE, None));
        assert!(head_is_fresh(1_000, 9_000, HEAD_MAX_AGE, Some(1_600)));
        assert!(!head_is_fresh(1_000, 9_000, HEAD_MAX_AGE, Some(1_601)));
        // A quiet period that hasn't started yet doesn't freeze anything.
        assert!(!head_is_fresh(1_000, 1_700, HEAD_MAX_AGE, Some(1_800)));
        assert!(head_is_fresh(1_000, 1_800, HEAD_MAX_AGE, Some(1_550)));
    }

    #[test]
    fn a_head_up_to_a_minute_ahead_is_accepted_at_its_own_time() {
        assert_eq!(head_accepted_at(1_000, 1_000, HEAD_MAX_AGE, None), Some(1_000));
        assert_eq!(head_accepted_at(1_030, 1_000, HEAD_MAX_AGE, None), Some(1_030));
        assert_eq!(head_accepted_at(1_060, 1_000, HEAD_MAX_AGE, None), Some(1_060));
        assert_eq!(head_accepted_at(1_061, 1_000, HEAD_MAX_AGE, None), None);
        assert_eq!(head_accepted_at(1_000, 1_600, HEAD_MAX_AGE, None), Some(1_600));
        assert!(!head_is_fresh(1_061, 1_000, HEAD_MAX_AGE, Some(0)));
    }

    #[test]
    fn an_oversized_note_is_not_parsed() {
        let (sig, log_sig) = sigs();
        let mut long = note(1_793_001_700, &sig, &log_sig);
        assert!(parse_head0(&long, ORIGIN, &log_vkey(), &vkey()).is_ok());
        while long.len() <= MAX_HEAD0_BYTES {
            long.push_str("\u{2014} other.example/w AAAAAAAAAAAAAAAA\n");
        }
        let err = parse_head0(&long, ORIGIN, &log_vkey(), &vkey()).unwrap_err();
        assert!(err.to_string().contains("at most"), "{err}");
    }
}
