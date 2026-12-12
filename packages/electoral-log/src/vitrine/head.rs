// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! head0: the `ballots` checkpoint a voting device commits to in Tracking ID
//! v3. In Vitrine format v2 (decision F12) the `received` entry carries only
//! head0's size, root and log-time; the device sends the checkpoint note,
//! the ballot box checks the log's own dated `0x06` cosignature on it (whose
//! timestamp is the log-time), answers with the note reduced to that line,
//! and the device keeps it with its receipt as signed split-view evidence.

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};

use super::entry::HeadZero;
use super::mldsa::{self, COSIG_CTX, SIG_LEN};
use super::note::{split_note, KeyKind, Vkey};
#[cfg(test)]
use super::note::SIGNATURE_PREFIX;

/// The profile's default `max-age` of head0, in seconds.
pub const HEAD_MAX_AGE: u64 = 600;
/// How far head0's log time may be ahead of the ballot box's clock, in
/// seconds (the SDK's `HEAD_SKEW`). The entry is then accepted at head0's
/// time, so that the `log-head` rule (head_time <= accepted_at) holds.
pub const HEAD_SKEW: u64 = 60;
/// The longest checkpoint note read as head0: Vitrine's `MAX_CHECKPOINT_NOTE`
/// (59,907 bytes, derived from the log's line and the policy's at most 16
/// witnesses with the longest names; Vitrine a1befe3), so that the ballot box
/// reads every checkpoint a Vitrine client or service accepts, and no larger
/// one (format v1's limit was 8 KiB).
pub const MAX_HEAD0_BYTES: usize = 59_907;
/// The `subtree/v1` label of C2SP tlog-cosignature v1.1.0.
const SUBTREE_LABEL: &[u8; 12] = b"subtree/v1\n\0";
/// A `0x06` line: timestamp (8) and signature, after the key ID.
const COSIG_LINE: usize = 8 + SIG_LEN;

/// The `subtree/v1` message a `0x06` checkpoint cosignature signs
/// (start 0, end = the checkpoint's size).
pub fn cosignature_message(
    cosigner: &str,
    time: u64,
    origin: &str,
    size: u64,
    root: &[u8; 32],
) -> Result<Vec<u8>> {
    ensure!(
        !cosigner.is_empty() && cosigner.len() <= 255 && !origin.is_empty() && origin.len() <= 255,
        "names have 1 to 255 bytes"
    );
    let mut m = SUBTREE_LABEL.to_vec();
    m.push(cosigner.len() as u8);
    m.extend_from_slice(cosigner.as_bytes());
    m.extend_from_slice(&time.to_be_bytes());
    m.push(origin.len() as u8);
    m.extend_from_slice(origin.as_bytes());
    m.extend_from_slice(&0u64.to_be_bytes());
    m.extend_from_slice(&size.to_be_bytes());
    m.extend_from_slice(root);
    Ok(m)
}

/// The checkpoint body: origin, size and base64 root.
pub fn checkpoint_body(origin: &str, size: u64, root: &[u8; 32]) -> String {
    format!("{origin}\n{size}\n{}\n", STANDARD.encode(root))
}

/// Reads head0 from a checkpoint note of the log `origin` whose policy key
/// is `log_vkey` (`0x06`, named by the origin), checks the log's own dated
/// cosignature, and returns head0 with the note reduced to the checkpoint
/// and that one line: what the ballot box answers and the device keeps.
pub fn parse_head0(note: &str, origin: &str, log_vkey: &Vkey) -> Result<(HeadZero, String)> {
    ensure!(
        note.len() <= MAX_HEAD0_BYTES,
        "a checkpoint note has at most {MAX_HEAD0_BYTES} bytes"
    );
    ensure!(
        log_vkey.kind == KeyKind::Cosignature,
        "the log key is a 0x06 key"
    );
    ensure!(log_vkey.name == origin, "the log key is named by the log's origin");
    let (text, signatures) = split_note(note)?;
    let mut lines = text.lines();
    let (Some(first), Some(size), Some(root), None) =
        (lines.next(), lines.next(), lines.next(), lines.next())
    else {
        bail!("a checkpoint is an origin, a size and a root, with no extension lines");
    };
    ensure!(first == origin, "the checkpoint is not from this log");
    ensure!(
        !size.is_empty()
            && size.bytes().all(|b| b.is_ascii_digit())
            && (size == "0" || !size.starts_with('0')),
        "a checkpoint size is a decimal number"
    );
    let size: u64 = size.parse().context("a checkpoint size fits in 64 bits")?;
    let root_bytes = STANDARD.decode(root).context("a checkpoint root is base64")?;
    ensure!(STANDARD.encode(&root_bytes) == root, "the root isn't canonical base64");
    let root: [u8; 32] = root_bytes
        .try_into()
        .map_err(|_| anyhow!("a checkpoint root has 32 bytes"))?;
    let line = signatures
        .iter()
        .find(|l| l.name == log_vkey.name && l.key_hash == log_vkey.key_hash)
        .ok_or_else(|| anyhow!("the checkpoint has no signature of the log"))?;
    ensure!(
        line.sig.len() == COSIG_LINE,
        "the log's line is a 0x06 cosignature"
    );
    let time = u64::from_be_bytes(line.sig[..8].try_into()?);
    ensure!(time != 0, "the log's cosignature has no log-time");
    let message = cosignature_message(origin, time, origin, size, &root)?;
    mldsa::verify(&log_vkey.key, &message, COSIG_CTX, &line.sig[8..])
        .map_err(|_| anyhow!("head0's log cosignature does not verify"))?;
    let reduced = format!("{text}\n{}\n", line.line);
    Ok((HeadZero { size, root, time }, reduced))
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
pub(crate) mod tests {
    use super::*;
    use crate::vitrine::mldsa::SecretKey;
    use crate::vitrine::note::key_hash;

    pub(crate) const ORIGIN: &str = "example.org/ballots";
    const ROOT: [u8; 32] = [0x95; 32];

    pub(crate) fn log_key() -> SecretKey {
        SecretKey::from_seed(&[0x0b; 32])
    }

    pub(crate) fn log_vkey() -> Vkey {
        let key = log_key().public_key().to_vec();
        Vkey {
            name: ORIGIN.into(),
            key_hash: key_hash(ORIGIN, KeyKind::Cosignature, &key),
            kind: KeyKind::Cosignature,
            key,
        }
    }

    /// A `0x06` line of `key` named `name`, dated `time`, over the checkpoint.
    pub(crate) fn cosig_line(key: &SecretKey, name: &str, time: u64, size: u64, root: &[u8; 32]) -> String {
        let id = key_hash(name, KeyKind::Cosignature, key.public_key());
        let msg = cosignature_message(name, time, ORIGIN, size, root).unwrap();
        let mut sig = id.to_vec();
        sig.extend_from_slice(&time.to_be_bytes());
        sig.extend_from_slice(&key.sign(&msg, COSIG_CTX).unwrap());
        format!("{SIGNATURE_PREFIX}{name} {}\n", STANDARD.encode(sig))
    }

    /// A checkpoint note of the log at `size`, with the log's line dated
    /// `time` and one witness line.
    pub(crate) fn head0_note(size: u64, root: &[u8; 32], time: u64) -> String {
        let witness = SecretKey::from_seed(&[0x21; 32]);
        format!(
            "{}\n{}{}",
            checkpoint_body(ORIGIN, size, root),
            cosig_line(&witness, "witness.example", time + 1, size, root),
            cosig_line(&log_key(), ORIGIN, time, size, root),
        )
    }

    #[test]
    fn head0_verifies_and_is_reduced_to_the_logs_line() {
        let note = head0_note(1234, &ROOT, 1_793_001_700);
        let (head, reduced) = parse_head0(&note, ORIGIN, &log_vkey()).unwrap();
        assert_eq!(head, HeadZero { size: 1234, root: ROOT, time: 1_793_001_700 });
        assert_eq!(split_note(&reduced).unwrap().1.len(), 1);
        assert!(reduced.starts_with(&checkpoint_body(ORIGIN, 1234, &ROOT)));
        // The reduced note reads back as the same head0.
        assert_eq!(parse_head0(&reduced, ORIGIN, &log_vkey()).unwrap().0, head);
        // About 3.4 KB, what the device keeps.
        assert!(reduced.len() > 3_000 && reduced.len() < 4_000, "{}", reduced.len());
    }

    #[test]
    fn a_changed_head0_is_refused() {
        let note = head0_note(1234, &ROOT, 1_793_001_700);
        let vkey = log_vkey();
        assert!(parse_head0(&note.replacen("1234", "1235", 1), ORIGIN, &vkey).is_err());
        assert!(parse_head0(&note, "example.org/other", &vkey).is_err());
        // The note twin of the log key is not the log key.
        assert!(parse_head0(&note, ORIGIN, &vkey.twin()).is_err());
        // Another key under the log's name.
        let other = SecretKey::from_seed(&[0x0c; 32]);
        let forged = format!(
            "{}\n{}",
            checkpoint_body(ORIGIN, 1234, &ROOT),
            cosig_line(&other, ORIGIN, 1_793_001_700, 1234, &ROOT)
        );
        assert!(parse_head0(&forged, ORIGIN, &vkey).is_err());
        // A line dated 0 is no log-time.
        let undated = format!(
            "{}\n{}",
            checkpoint_body(ORIGIN, 1234, &ROOT),
            cosig_line(&log_key(), ORIGIN, 0, 1234, &ROOT)
        );
        assert!(parse_head0(&undated, ORIGIN, &vkey).is_err());
        // An extension line in the checkpoint.
        let ext = note.replacen("\n\n", "\nextension\n\n", 1);
        assert!(parse_head0(&ext, ORIGIN, &vkey).is_err());
        // The witness's line alone is not the log's.
        let witness_only: String = note.lines().take(5).map(|l| format!("{l}\n")).collect();
        assert!(parse_head0(&witness_only, ORIGIN, &vkey).is_err());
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
    fn a_checkpoint_with_sixteen_witnesses_fits_and_an_oversized_note_is_not_parsed() {
        let mut note = checkpoint_body(ORIGIN, 1234, &ROOT) + "\n";
        for i in 0..16u8 {
            let w = SecretKey::from_seed(&[0x40 + i; 32]);
            note.push_str(&cosig_line(&w, &format!("w{i}.example"), 1_793_001_701, 1234, &ROOT));
        }
        note.push_str(&cosig_line(&log_key(), ORIGIN, 1_793_001_700, 1234, &ROOT));
        assert!(note.len() > 50_000 && note.len() <= MAX_HEAD0_BYTES, "{}", note.len());
        assert!(parse_head0(&note, ORIGIN, &log_vkey()).is_ok());
        while note.len() <= MAX_HEAD0_BYTES {
            let i = note.len();
            note.push_str(&format!("{SIGNATURE_PREFIX}pad{i}.example AAAAAAAAAAAAAAAA\n"));
        }
        let err = parse_head0(&note, ORIGIN, &log_vkey()).unwrap_err();
        assert!(err.to_string().contains("at most"), "{err}");
    }
}
