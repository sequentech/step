// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Signed notes, in the format of C2SP signed-note v1.1.0, with Vitrine
//! format v2's ML-DSA-44 keys: the statements step signs with the operator's
//! `authority` key use Vitrine's note type T (`0xff ||
//! "vitrine/ml-dsa-44-note/v1"`, context `vitrine/note/v1`); logs sign their
//! checkpoints with C2SP's `0x06` cosignature type.

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

use super::mldsa::{self, SecretKey, NOTE_CTX, PK_LEN, SEED_LEN, SIG_LEN};

/// A signature line starts with an em dash and a space.
pub const SIGNATURE_PREFIX: &str = "\u{2014} ";
const PRIVATE_KEY_PREFIX: &str = "PRIVATE+KEY+";
/// C2SP's timestamped ML-DSA-44 cosignature type.
pub const ALG_COSIGNATURE: u8 = 0x06;
/// Vitrine's placeholder ML-DSA-44 note type T (format v2, F3).
pub const NOTE_TYPE: &[u8; 26] = b"\xffvitrine/ml-dsa-44-note/v1";
const KEY_HASH_SIZE: usize = 4;
/// Signed notes step reads have at most this many signature lines.
pub const MAX_SIGNATURES: usize = 100;

/// The two key types of Vitrine format v2. Ed25519 (`0x01`) and the
/// format 1 cosignature (`0x04`) are refused everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyKind {
    /// `0x06`: checkpoint cosignatures (logs, witnesses, hubs).
    Cosignature,
    /// Type T: note texts (authorities, statements, the logs' other notes).
    Note,
}

impl KeyKind {
    pub fn type_bytes(self) -> &'static [u8] {
        match self {
            KeyKind::Cosignature => &[ALG_COSIGNATURE],
            KeyKind::Note => NOTE_TYPE,
        }
    }

    /// Splits `type || key` into the type and the key.
    fn split(data: &[u8]) -> Result<(KeyKind, &[u8])> {
        if let Some(rest) = data.strip_prefix(NOTE_TYPE.as_slice()) {
            Ok((KeyKind::Note, rest))
        } else if let Some(rest) = data.strip_prefix(&[ALG_COSIGNATURE]) {
            Ok((KeyKind::Cosignature, rest))
        } else {
            bail!("only ML-DSA-44 keys are accepted (type 0x06 or Vitrine's note type)")
        }
    }
}

/// The key ID: the first 4 bytes of `SHA-256(name || "\n" || type || key)`,
/// with all of the type's bytes.
pub fn key_hash(name: &str, kind: KeyKind, key: &[u8]) -> [u8; KEY_HASH_SIZE] {
    let mut h = Sha256::new();
    h.update(name.as_bytes());
    h.update(b"\n");
    h.update(kind.type_bytes());
    h.update(key);
    let sum = h.finalize();
    [sum[0], sum[1], sum[2], sum[3]]
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && !name.contains('+') && !name.chars().any(char::is_whitespace),
        "a key name is non-empty, with no spaces and no +"
    );
    Ok(())
}

fn key_id(text: &str) -> Result<[u8; KEY_HASH_SIZE]> {
    ensure!(
        text.len() == 2 * KEY_HASH_SIZE && text.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "a key ID has 8 lowercase hex digits"
    );
    hex::decode(text)
        .context("a key ID has 8 hex digits")?
        .try_into()
        .map_err(|_| anyhow!("a key ID has 8 hex digits"))
}

/// Canonical base64 only (padding, no stray bits).
fn unb64(text: &str, what: &str) -> Result<Vec<u8>> {
    let bytes = STANDARD.decode(text).with_context(|| format!("{what} is base64"))?;
    ensure!(STANDARD.encode(&bytes) == text, "{what} isn't canonical base64");
    Ok(bytes)
}

/// A verifier key, `<name>+<key ID hex>+<base64 of the type and key>`: an
/// ML-DSA-44 key of type `0x06` or T.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vkey {
    pub name: String,
    pub key_hash: [u8; KEY_HASH_SIZE],
    pub kind: KeyKind,
    pub key: Vec<u8>,
}

impl Vkey {
    pub fn parse(text: &str) -> Result<Self> {
        let mut parts = text.splitn(3, '+');
        let (Some(name), Some(id), Some(data)) = (parts.next(), parts.next(), parts.next()) else {
            bail!("a vkey is <name>+<key ID>+<key>");
        };
        check_name(name)?;
        let key_hash = key_id(id)?;
        let data = unb64(data, "a vkey's key")?;
        let (kind, key) = KeyKind::split(&data)?;
        ensure!(key.len() == PK_LEN, "an ML-DSA-44 key has {PK_LEN} bytes");
        ensure!(
            self::key_hash(name, kind, key) == key_hash,
            "the vkey's key ID doesn't match its key"
        );
        Ok(Vkey {
            name: name.to_string(),
            key_hash,
            kind,
            key: key.to_vec(),
        })
    }

    /// The same name and key under the other type: a log's note key is the
    /// note-type twin of its `0x06` key (Vitrine `specs/note.md`, section 3).
    pub fn twin(&self) -> Vkey {
        let kind = match self.kind {
            KeyKind::Cosignature => KeyKind::Note,
            KeyKind::Note => KeyKind::Cosignature,
        };
        Vkey {
            name: self.name.clone(),
            key_hash: key_hash(&self.name, kind, &self.key),
            kind,
            key: self.key.clone(),
        }
    }

    /// This key as a note-type key: itself, or the twin of a `0x06` key.
    pub fn note_key(&self) -> Vkey {
        match self.kind {
            KeyKind::Note => self.clone(),
            KeyKind::Cosignature => self.twin(),
        }
    }

    pub fn text(&self) -> String {
        let mut data = self.kind.type_bytes().to_vec();
        data.extend_from_slice(&self.key);
        format!("{}+{}+{}", self.name, hex::encode(self.key_hash), STANDARD.encode(data))
    }

    /// Whether `note` carries a note-type signature line of this key (or of
    /// its note twin) that verifies over the note's text.
    pub fn verifies_note(&self, note: &str) -> Result<bool> {
        let key = self.note_key();
        let (text, lines) = split_note(note)?;
        for line in lines {
            if line.name != key.name || line.key_hash != key.key_hash {
                continue;
            }
            if line.sig.len() == SIG_LEN && mldsa::verify(&key.key, text.as_bytes(), NOTE_CTX, &line.sig).is_ok() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A note signer: an ML-DSA-44 seed that signs note texts with the note
/// type T. A `0x06` private key (a log's) signs notes with its note twin.
pub struct NoteSigner {
    name: String,
    key_hash: [u8; KEY_HASH_SIZE],
    key: SecretKey,
}

impl NoteSigner {
    /// A note-type key from its 32-byte seed.
    pub fn from_seed(name: &str, seed: &[u8; SEED_LEN]) -> Result<Self> {
        check_name(name)?;
        let key = SecretKey::from_seed(seed);
        let key_hash = key_hash(name, KeyKind::Note, key.public_key());
        Ok(NoteSigner {
            name: name.to_string(),
            key_hash,
            key,
        })
    }

    /// Reads a `PRIVATE+KEY+<name>+<key ID>+<base64(type || seed)>` key
    /// (`vitrine-log keygen`), of type T or `0x06`, checking its key ID.
    pub fn from_private_key(text: &str) -> Result<Self> {
        let rest = text
            .trim()
            .strip_prefix(PRIVATE_KEY_PREFIX)
            .ok_or_else(|| anyhow!("a private key starts with PRIVATE+KEY+"))?;
        let mut parts = rest.splitn(3, '+');
        let (Some(name), Some(id), Some(data)) = (parts.next(), parts.next(), parts.next()) else {
            bail!("a private key is PRIVATE+KEY+<name>+<key ID>+<key>");
        };
        let expected = key_id(id)?;
        let data = unb64(data, "a private key's key")?;
        let (kind, seed) = KeyKind::split(&data)?;
        let seed: [u8; SEED_LEN] = seed
            .try_into()
            .map_err(|_| anyhow!("an ML-DSA-44 private key is a 32-byte seed"))?;
        let signer = NoteSigner::from_seed(name, &seed)?;
        ensure!(
            key_hash(name, kind, signer.key.public_key()) == expected,
            "the private key's key ID doesn't match its key"
        );
        Ok(signer)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The note-type vkey of this signer.
    pub fn vkey(&self) -> String {
        let mut data = NOTE_TYPE.to_vec();
        data.extend_from_slice(self.key.public_key());
        format!(
            "{}+{}+{}",
            self.name,
            hex::encode(self.key_hash),
            STANDARD.encode(data)
        )
    }

    fn note(&self, text: &str, signature: Vec<u8>) -> String {
        let mut sig = self.key_hash.to_vec();
        sig.extend_from_slice(&signature);
        format!(
            "{text}\n{SIGNATURE_PREFIX}{} {}\n",
            self.name,
            STANDARD.encode(sig)
        )
    }

    /// The note: the text, a blank line and this key's signature line,
    /// signed hedged (two calls give different bytes).
    pub fn sign(&self, text: &str) -> Result<String> {
        check_text(text)?;
        let signature = self.key.sign(text.as_bytes(), NOTE_CTX)?;
        Ok(self.note(text, signature))
    }

    /// `sign`, deterministically: only to compare with Vitrine's vectors.
    pub fn sign_deterministic(&self, text: &str) -> Result<String> {
        check_text(text)?;
        let signature = self.key.sign_deterministic(text.as_bytes(), NOTE_CTX)?;
        Ok(self.note(text, signature))
    }
}

/// One signature line of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigLine<'a> {
    pub line: &'a str,
    pub name: &'a str,
    pub key_hash: [u8; KEY_HASH_SIZE],
    /// The bytes after the key ID.
    pub sig: Vec<u8>,
}

/// A note text ends with a newline, has no blank line and no control
/// characters other than newline.
pub fn check_text(text: &str) -> Result<()> {
    ensure!(text.ends_with('\n'), "a note text ends with a newline");
    ensure!(!text.contains("\n\n"), "a note text has no blank line");
    ensure!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "a note text has no control characters"
    );
    Ok(())
}

/// The text and the signature lines of a signed note. Refuses two lines with
/// the same key name and key ID (signed-note, tlog-checkpoint).
pub fn split_note(note: &str) -> Result<(&str, Vec<SigLine<'_>>)> {
    let at = note
        .find("\n\n")
        .ok_or_else(|| anyhow!("a signed note has a blank line before its signatures"))?;
    let (text, signatures) = (&note[..=at], &note[at + 2..]);
    check_text(text)?;
    ensure!(
        signatures.ends_with('\n'),
        "a signed note ends with a newline"
    );
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for line in signatures[..signatures.len() - 1].split('\n') {
        let rest = line
            .strip_prefix(SIGNATURE_PREFIX)
            .ok_or_else(|| anyhow!("a signature line starts with an em dash"))?;
        let (name, sig) = rest
            .split_once(' ')
            .ok_or_else(|| anyhow!("a signature line is <name> <base64>"))?;
        check_name(name)?;
        let sig = unb64(sig, "a signature")?;
        ensure!(
            sig.len() > KEY_HASH_SIZE,
            "a signature has a key ID and bytes"
        );
        let key_hash: [u8; KEY_HASH_SIZE] = sig[..KEY_HASH_SIZE].try_into()?;
        ensure!(
            seen.insert((name, key_hash)),
            "a note has one signature line per key"
        );
        out.push(SigLine {
            line,
            name,
            key_hash,
            sig: sig[KEY_HASH_SIZE..].to_vec(),
        });
    }
    ensure!(out.len() <= MAX_SIGNATURES, "a note has at most {MAX_SIGNATURES} signatures");
    Ok((text, out))
}

/// Checks that `note` has the shape of a signed note.
pub fn check_note(note: &str) -> Result<()> {
    split_note(note).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_verifies_with_the_note_type() {
        let signer = NoteSigner::from_seed("board.example", &[7; 32]).unwrap();
        let vkey = Vkey::parse(&signer.vkey()).unwrap();
        assert_eq!(vkey.kind, KeyKind::Note);
        assert_eq!(vkey.text(), signer.vkey());
        let note = signer.sign("vitrine/x\n").unwrap();
        assert!(vkey.verifies_note(&note).unwrap());
        // Hedged: a second signature differs, and verifies too.
        let again = signer.sign("vitrine/x\n").unwrap();
        assert_ne!(note, again);
        assert!(vkey.verifies_note(&again).unwrap());
        let det = signer.sign_deterministic("vitrine/x\n").unwrap();
        assert_eq!(det, signer.sign_deterministic("vitrine/x\n").unwrap());
        // The 0x06 twin of the key doesn't verify a note line.
        let twin = vkey.twin();
        assert_eq!(twin.kind, KeyKind::Cosignature);
        assert_ne!(twin.key_hash, vkey.key_hash);
        let (_, lines) = split_note(&note).unwrap();
        assert_eq!(lines[0].key_hash, vkey.key_hash);
        assert!(mldsa::verify(&twin.key, b"vitrine/x\n", mldsa::COSIG_CTX, &lines[0].sig).is_err());
        // Another text doesn't verify.
        let forged = note.replacen("vitrine/x", "vitrine/y", 1);
        assert!(!vkey.verifies_note(&forged).unwrap());
    }

    #[test]
    fn private_keys_round_trip_and_a_log_key_signs_with_its_twin() {
        let seed = [9u8; 32];
        let note = NoteSigner::from_seed("a.example", &seed).unwrap();
        let mut data = NOTE_TYPE.to_vec();
        data.extend_from_slice(&seed);
        let vkey = Vkey::parse(&note.vkey()).unwrap();
        let text = format!(
            "PRIVATE+KEY+a.example+{}+{}",
            hex::encode(vkey.key_hash),
            STANDARD.encode(&data)
        );
        assert_eq!(NoteSigner::from_private_key(&text).unwrap().vkey(), note.vkey());
        // A 0x06 private key: same seed, so the same note vkey.
        let mut data = vec![ALG_COSIGNATURE];
        data.extend_from_slice(&seed);
        let cosig_id = vkey.twin().key_hash;
        let text = format!(
            "PRIVATE+KEY+a.example+{}+{}",
            hex::encode(cosig_id),
            STANDARD.encode(&data)
        );
        assert_eq!(NoteSigner::from_private_key(&text).unwrap().vkey(), note.vkey());
        assert!(NoteSigner::from_private_key(&text.replace(&hex::encode(cosig_id), "00000000")).is_err());
    }

    #[test]
    fn rejects_format_1_keys_and_malformed_notes() {
        // sumdb's Ed25519 example key and vkey.
        assert!(NoteSigner::from_private_key(
            "PRIVATE+KEY+PeterNeumann+c74f20a3+AYEKFALVFGyNhPJEMzD1QIDr+Y7hfZx09iUvxdXHKDFz"
        )
        .is_err());
        assert!(Vkey::parse("PeterNeumann+c74f20a3+ARpc2QcUPDhMQegwxbzhKqiBfsVkmqq/LDE4izWy10TW").is_err());
        assert!(Vkey::parse("no-key").is_err());
        let signer = NoteSigner::from_seed("board.example", &[7; 32]).unwrap();
        let vkey = signer.vkey();
        assert!(Vkey::parse(&vkey.replacen('+', "+0", 1)).is_err());
        assert!(signer.sign("no newline").is_err());
        assert!(signer.sign("blank\n\nline\n").is_err());
        assert!(signer.sign("tab\there\n").is_err());
        assert!(check_note("hello").is_err());
        assert!(check_note("text\n\nnot a signature\n").is_err());
        // Two lines of one key are refused.
        let note = signer.sign("x\n").unwrap();
        let line = note.split("\n\n").nth(1).unwrap();
        assert!(check_note(&format!("{note}{line}")).is_err());
    }
}
