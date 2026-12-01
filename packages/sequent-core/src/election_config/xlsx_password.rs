// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Opening an `.xlsx` that was saved with a password.
//!
//! Excel's "Encrypt with Password" and LibreOffice's "Save with password" leave
//! the workbook itself alone: they wrap the whole `.xlsx` in an OLE compound
//! file holding two streams, `EncryptionInfo` (how the key is derived and
//! checked) and `EncryptedPackage` (the `.xlsx`, encrypted). This module finds
//! the two streams and hands back the `.xlsx` bytes, which then read like any
//! other workbook. It decrypts the two formats MS-OFFCRYPTO describes for a
//! password: agile, which Excel 2010 and later write, and standard, which
//! Excel 2007 and LibreOffice write.
//!
//! Everything in the file is untrusted, the compound file's own bookkeeping
//! included: every sector number and size is checked against the length of the
//! file before it is used, every chain is walked with a record of the sectors
//! already visited, and nothing is allocated from a header field that has not
//! been checked first.
//!
//! The password and the keys derived from it never leave this module. They are
//! not logged and never part of an error, and the keys are cleared from memory
//! when they are dropped.

use crate::election_config::problem::{Code, Problem};
use aes::cipher::{generic_array::GenericArray, BlockDecrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use sha1::Sha1;
use sha2::digest::{Digest, FixedOutputReset};
use sha2::{Sha256, Sha384, Sha512};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use zeroize::{Zeroize, Zeroizing};

/// How a file is protected, as far as reading it as a workbook goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkbookEncryption {
    /// Not encrypted, or not an Office file at all: read it as it is.
    None,
    /// Agile encryption, which Excel 2010 and later write.
    Agile,
    /// Standard encryption, which Excel 2007 and LibreOffice write.
    Standard,
    /// Encrypted, but in a way this module does not open: with RC4, with a
    /// certificate rather than a password, or with a damaged record of how.
    Unsupported,
}

impl WorkbookEncryption {
    /// The name a front end sees.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Agile => "agile",
            Self::Standard => "standard",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Encryption this module recognises and does not decrypt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// RC4, the CryptoAPI method of Office 2003.
    Rc4,
    /// Extensible encryption, which hands the work to a third-party module.
    Extensible,
    /// Protected with a certificate or rights management, not a password.
    NoPasswordKey,
    /// A cipher, chaining mode or hash other than AES-CBC with SHA-1 or SHA-2.
    Algorithm,
    /// An `EncryptionInfo` version no spreadsheet writes for a password.
    Version,
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Rc4 => "with RC4, an older method",
            Self::Extensible => "through a third-party encryption module",
            Self::NoPasswordKey => {
                "with a certificate or rights management rather than a password"
            }
            Self::Algorithm => {
                "with a cipher or hash other than AES with SHA-1 or SHA-2"
            }
            Self::Version => "in a format version no spreadsheet writes",
        })
    }
}

/// What is wrong with a file that looks encrypted and cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// Shorter than its own structure says.
    Truncated,
    /// Larger than any workbook this reader accepts.
    TooLarge,
    /// The compound file header is not one a spreadsheet writes.
    Header,
    /// A chain of sectors loops, or leads outside the file.
    Chain,
    /// The directory of streams is malformed.
    Directory,
    /// A stream says it is longer than the file that holds it.
    StreamSize,
    /// The record of how the workbook was encrypted cannot be read.
    EncryptionInfo,
    /// The encrypted workbook is shorter than it says.
    Package,
}

impl fmt::Display for Damage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Truncated => "it is shorter than its own structure says",
            Self::TooLarge => "it is larger than 512 MiB",
            Self::Header => "its header is not one a spreadsheet writes",
            Self::Chain => "a chain of sectors loops or leads outside the file",
            Self::Directory => "its directory of streams is malformed",
            Self::StreamSize => "a stream says it is longer than the file",
            Self::EncryptionInfo => {
                "the record of how it was encrypted cannot be read"
            }
            Self::Package => {
                "the encrypted workbook inside it is shorter than it says"
            }
        })
    }
}

/// Why an encrypted workbook was not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnlockError {
    /// It is encrypted with a password, and none was given.
    PasswordRequired,
    /// The password given does not open it.
    WrongPassword,
    /// It is encrypted in a way this module does not decrypt.
    Unsupported(Unsupported),
    /// The compound file, or the record of how it was encrypted, is damaged.
    Unreadable(Damage),
    /// The password is right, and the contents fail their integrity check.
    IntegrityMismatch,
}

impl UnlockError {
    /// The problem to report. About the file only: the password is not in it.
    pub fn problem(&self) -> Problem {
        let code = match self {
            Self::PasswordRequired => Code::PasswordRequired,
            Self::WrongPassword => Code::WrongPassword,
            Self::Unsupported(_) => Code::UnsupportedEncryption,
            Self::Unreadable(_) => Code::Unreadable,
            Self::IntegrityMismatch => Code::IntegrityMismatch,
        };
        Problem::error(code, "workbook", self.to_string())
    }
}

impl fmt::Display for UnlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PasswordRequired => {
                f.write_str("this workbook is encrypted with a password")
            }
            Self::WrongPassword => {
                f.write_str("that password does not open this workbook")
            }
            Self::Unsupported(how) => write!(
                f,
                "this workbook is encrypted {how}, which cannot be opened \
                 here: save it again with a password from Excel or LibreOffice"
            ),
            Self::Unreadable(damage) => {
                write!(f, "this encrypted workbook is damaged: {damage}")
            }
            Self::IntegrityMismatch => f.write_str(
                "this workbook does not match its integrity check: it was \
                 damaged or changed after it was encrypted",
            ),
        }
    }
}

impl std::error::Error for UnlockError {}

/// How `bytes` are protected. Reads the compound file and the record of how
/// it was encrypted, never the encrypted workbook itself.
pub fn workbook_encryption(bytes: &[u8]) -> WorkbookEncryption {
    let Ok(Some(found)) = Encrypted::find(bytes) else {
        return WorkbookEncryption::None;
    };
    match found.info().and_then(|info| parse_info(&info)) {
        Ok(Info::Agile(_)) => WorkbookEncryption::Agile,
        Ok(Info::Standard(_)) => WorkbookEncryption::Standard,
        Err(_) => WorkbookEncryption::Unsupported,
    }
}

/// The `.xlsx` inside `bytes`: decrypted with `password` if it is encrypted,
/// and `bytes` themselves if it is not.
///
/// An encrypted workbook with no password is [`UnlockError::PasswordRequired`],
/// unless it is encrypted in a way a password would not open anyway.
pub fn unlock_workbook<'a>(
    bytes: &'a [u8],
    password: Option<&str>,
) -> Result<Cow<'a, [u8]>, UnlockError> {
    let found = match (Encrypted::find(bytes), password) {
        (Ok(Some(found)), _) => found,
        (Ok(None), _) => return Ok(Cow::Borrowed(bytes)),
        // A compound file that cannot be walked is not known to be a
        // workbook at all. Without a password it goes on to be refused as
        // one, as before; with one, its damage is the answer.
        (Err(_), None) => return Ok(Cow::Borrowed(bytes)),
        (Err(damage), Some(_)) => return Err(UnlockError::Unreadable(damage)),
    };
    let info = parse_info(&found.info()?)?;
    let password = password.ok_or(UnlockError::PasswordRequired)?;
    let package = found.package()?;
    let plain = match info {
        Info::Agile(agile) => agile.decrypt(password, &package)?,
        Info::Standard(standard) => standard.decrypt(password, &package)?,
    };
    Ok(Cow::Owned(plain))
}

/// [`unlock_workbook`] with a password, for a caller that knows the file is
/// encrypted. A file that is not comes back unchanged.
pub fn decrypt_workbook(
    bytes: &[u8],
    password: &str,
) -> Result<Vec<u8>, UnlockError> {
    unlock_workbook(bytes, Some(password)).map(Cow::into_owned)
}

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HEADER_LEN: usize = 512;
/// Far beyond any workbook, and small enough for a browser to hold twice.
const MAX_FILE_LEN: usize = 512 << 20;
/// `EncryptionInfo` is a few hundred bytes, or a few kilobytes of XML.
const MAX_INFO_LEN: usize = 1 << 20;
/// MS-OFFCRYPTO's ceiling on the agile password hash's iterations.
const MAX_SPIN_COUNT: u32 = 10_000_000;
const STANDARD_SPIN_COUNT: u32 = 50_000;

const MAXREGSECT: u32 = 0xFFFF_FFFA;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const NOSTREAM: u32 = 0xFFFF_FFFF;
const DIRECTORY_ENTRY_LEN: usize = 128;
const MINI_SECTOR_LEN: usize = 64;
const MINI_STREAM_CUTOFF: u64 = 4096;
const ROOT_STORAGE: u8 = 5;
const STREAM_OBJECT: u8 = 2;

const ENCRYPTION_INFO: &str = "EncryptionInfo";
const ENCRYPTED_PACKAGE: &str = "EncryptedPackage";

const BLOCK_LEN: usize = 16;
const SEGMENT_LEN: usize = 4096;
const PASSWORD_URI: &str =
    "http://schemas.microsoft.com/office/2006/keyEncryptor/password";

const VERIFIER_INPUT_BLOCK: [u8; 8] =
    [0xFE, 0xA7, 0xD2, 0x76, 0x3B, 0x4B, 0x9E, 0x79];
const VERIFIER_HASH_BLOCK: [u8; 8] =
    [0xD7, 0xAA, 0x0F, 0x6D, 0x30, 0x61, 0x34, 0x4E];
const KEY_VALUE_BLOCK: [u8; 8] =
    [0x14, 0x6E, 0x0B, 0xE7, 0xAB, 0xAC, 0xD0, 0xD6];
const INTEGRITY_KEY_BLOCK: [u8; 8] =
    [0x5F, 0xB2, 0xAD, 0x01, 0x0C, 0xB9, 0xE1, 0xF6];
const INTEGRITY_VALUE_BLOCK: [u8; 8] =
    [0xA0, 0x67, 0x7F, 0x02, 0xB2, 0x2C, 0x84, 0x33];

const F_CRYPTO_API: u32 = 0x04;
const F_EXTERNAL: u32 = 0x10;
const F_AES: u32 = 0x20;
const ALG_RC4: u32 = 0x6801;
const ALG_AES_128: u32 = 0x660E;
const ALG_AES_192: u32 = 0x660F;
const ALG_AES_256: u32 = 0x6610;
const ALG_SHA1: u32 = 0x8004;

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    bytes.get(at..end)?.try_into().ok().map(u16::from_le_bytes)
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    bytes.get(at..end)?.try_into().ok().map(u32::from_le_bytes)
}

fn le64(bytes: &[u8], at: usize) -> Option<u64> {
    let end = at.checked_add(8)?;
    bytes.get(at..end)?.try_into().ok().map(u64::from_le_bytes)
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// One entry of a compound file's directory.
#[derive(Debug, Clone)]
struct Entry {
    name: Vec<u16>,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

impl Entry {
    fn parse(raw: &[u8], version_3: bool) -> Option<Self> {
        // The length counts the terminating null, in bytes.
        let units = usize::from(le16(raw, 0x40)?).min(64) / 2;
        let name = raw
            .get(..units * 2)?
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        // Version 3 files may leave garbage in the high half of the size.
        let size = if version_3 {
            u64::from(le32(raw, 0x78)?)
        } else {
            le64(raw, 0x78)?
        };
        Some(Self {
            name,
            kind: *raw.get(0x42)?,
            left: le32(raw, 0x44)?,
            right: le32(raw, 0x48)?,
            child: le32(raw, 0x4C)?,
            start: le32(raw, 0x74)?,
            size,
        })
    }

    fn is_called(&self, name: &str) -> bool {
        let upper = |unit: u16| match unit {
            0x61..=0x7A => unit - 0x20,
            _ => unit,
        };
        self.name.len() == name.len()
            && self
                .name
                .iter()
                .zip(name.encode_utf16())
                .all(|(&have, want)| upper(have) == upper(want))
    }
}

/// The sector numbers of the chain starting at `start` in `table`, stopping
/// after `limit` of them. Every sector must be one of the first `sectors`,
/// and none may come round twice.
fn chain(
    table: &[u32],
    start: u32,
    sectors: usize,
    limit: usize,
) -> Result<Vec<usize>, Damage> {
    let bound = sectors.min(table.len());
    let mut seen = vec![false; bound];
    let mut found = Vec::new();
    let mut next = start;
    while next != ENDOFCHAIN && found.len() < limit {
        let index = next as usize;
        if next > MAXREGSECT || index >= bound {
            return Err(Damage::Chain);
        }
        if std::mem::replace(&mut seen[index], true) {
            return Err(Damage::Chain);
        }
        found.push(index);
        next = table[index];
    }
    Ok(found)
}

/// The first `size` bytes of the chain starting at `start`, in sectors of
/// `unit` bytes laid out in `data` from `offset` on.
fn gather(
    table: &[u32],
    data: &[u8],
    unit: usize,
    offset: usize,
    start: u32,
    size: usize,
) -> Result<Vec<u8>, Damage> {
    let room = data.len().saturating_sub(offset);
    if size > room {
        return Err(Damage::StreamSize);
    }
    let needed = size.div_ceil(unit);
    let sectors = chain(table, start, room.div_ceil(unit), needed)?;
    if sectors.len() < needed {
        return Err(Damage::StreamSize);
    }
    let mut out = Vec::with_capacity(size);
    for index in sectors {
        let from = offset + index * unit;
        let to = (from + unit).min(data.len());
        out.extend_from_slice(&data[from..to]);
    }
    if out.len() < size {
        return Err(Damage::Truncated);
    }
    out.truncate(size);
    Ok(out)
}

/// An OLE compound file, MS-CFB, read only as far as finding a stream at
/// its root.
struct Compound<'a> {
    bytes: &'a [u8],
    sector_len: usize,
    /// Sectors after the header, the last of which may be cut short.
    sectors: usize,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    entries: Vec<Entry>,
    mini_stream: Vec<u8>,
}

impl<'a> Compound<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, Damage> {
        if bytes.len() > MAX_FILE_LEN {
            return Err(Damage::TooLarge);
        }
        let header = bytes.get(..HEADER_LEN).ok_or(Damage::Truncated)?;
        if header[..SIGNATURE.len()] != SIGNATURE {
            return Err(Damage::Header);
        }
        let field16 = |at| le16(header, at).ok_or(Damage::Header);
        let field32 = |at| le32(header, at).ok_or(Damage::Header);

        let sector_len = match (field16(0x1A)?, field16(0x1E)?) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => return Err(Damage::Header),
        };
        if field16(0x1C)? != 0xFFFE
            || field16(0x20)? != 6
            || u64::from(field32(0x38)?) != MINI_STREAM_CUTOFF
        {
            return Err(Damage::Header);
        }
        // The header takes the whole of the first sector.
        if bytes.len() <= sector_len {
            return Err(Damage::Truncated);
        }
        let sectors = (bytes.len() - sector_len).div_ceil(sector_len);

        let fat_sectors = field32(0x2C)? as usize;
        let difat_sectors = field32(0x48)? as usize;
        if fat_sectors > sectors || difat_sectors > sectors {
            return Err(Damage::Header);
        }

        let mut file = Compound {
            bytes,
            sector_len,
            sectors,
            fat: Vec::new(),
            mini_fat: Vec::new(),
            entries: Vec::new(),
            mini_stream: Vec::new(),
        };
        file.fat = file.read_fat(header, fat_sectors, field32(0x44)?)?;

        let directory = file.read_unsized(field32(0x30)?)?;
        file.entries = directory
            .chunks_exact(DIRECTORY_ENTRY_LEN)
            .map(|raw| Entry::parse(raw, sector_len == 512))
            .collect::<Option<Vec<_>>>()
            .ok_or(Damage::Directory)?;
        let root = file.entries.first().ok_or(Damage::Directory)?;
        if root.kind != ROOT_STORAGE {
            return Err(Damage::Directory);
        }
        let (root_start, root_size) = (root.start, root.size);

        let first_mini_fat = field32(0x3C)?;
        if first_mini_fat != ENDOFCHAIN {
            file.mini_fat =
                words(&file.read_unsized(first_mini_fat)?).collect();
        }
        let root_size = file.checked_len(root_size)?;
        file.mini_stream = gather(
            &file.fat,
            file.bytes,
            file.sector_len,
            file.sector_len,
            root_start,
            root_size,
        )?;
        Ok(file)
    }

    /// Sector `index` whole; only the last sector may be cut short, and a
    /// sector that has to be read whole cannot be.
    fn whole_sector(&self, index: usize) -> Result<&'a [u8], Damage> {
        let from = (index + 1) * self.sector_len;
        self.bytes
            .get(from..from + self.sector_len)
            .ok_or(Damage::Truncated)
    }

    fn index(&self, sector: u32) -> Result<usize, Damage> {
        let index = sector as usize;
        if sector > MAXREGSECT || index >= self.sectors {
            return Err(Damage::Chain);
        }
        Ok(index)
    }

    /// The FAT, from the sectors the header and the DIFAT chain list.
    fn read_fat(
        &self,
        header: &[u8],
        fat_sectors: usize,
        first_difat: u32,
    ) -> Result<Vec<u32>, Damage> {
        let mut locations: Vec<u32> =
            words(&header[0x4C..]).take(fat_sectors).collect();

        let per_sector = self.sector_len / 4 - 1;
        let mut seen = vec![false; self.sectors];
        let mut next = first_difat;
        while locations.len() < fat_sectors {
            let index = self.index(next)?;
            if std::mem::replace(&mut seen[index], true) {
                return Err(Damage::Chain);
            }
            let sector = self.whole_sector(index)?;
            let wanted = fat_sectors - locations.len();
            locations.extend(words(sector).take(per_sector.min(wanted)));
            next = le32(sector, per_sector * 4).ok_or(Damage::Truncated)?;
        }

        let mut fat = Vec::with_capacity(fat_sectors * (self.sector_len / 4));
        for location in locations {
            fat.extend(words(self.whole_sector(self.index(location)?)?));
        }
        Ok(fat)
    }

    /// A chain of whole sectors read to its end, for the directory and the
    /// mini FAT, which do not record their own length.
    fn read_unsized(&self, start: u32) -> Result<Vec<u8>, Damage> {
        let sectors = chain(&self.fat, start, self.sectors, usize::MAX)?;
        let mut out = Vec::with_capacity(sectors.len() * self.sector_len);
        for index in sectors {
            out.extend_from_slice(self.whole_sector(index)?);
        }
        Ok(out)
    }

    fn checked_len(&self, size: u64) -> Result<usize, Damage> {
        match usize::try_from(size) {
            Ok(size) if size <= self.bytes.len() => Ok(size),
            _ => Err(Damage::StreamSize),
        }
    }

    /// The stream called `name` among the root's children.
    fn child(&self, name: &str) -> Result<Option<&Entry>, Damage> {
        let root = self.entries.first().ok_or(Damage::Directory)?;
        let mut seen = vec![false; self.entries.len()];
        let mut pending = vec![root.child];
        while let Some(id) = pending.pop() {
            if id == NOSTREAM {
                continue;
            }
            let index = id as usize;
            let entry = self.entries.get(index).ok_or(Damage::Directory)?;
            if index == 0 || std::mem::replace(&mut seen[index], true) {
                return Err(Damage::Directory);
            }
            if entry.is_called(name) {
                return match entry.kind {
                    STREAM_OBJECT => Ok(Some(entry)),
                    _ => Err(Damage::Directory),
                };
            }
            pending.push(entry.left);
            pending.push(entry.right);
        }
        Ok(None)
    }

    fn stream(&self, entry: &Entry) -> Result<Vec<u8>, Damage> {
        let size = self.checked_len(entry.size)?;
        if entry.size < MINI_STREAM_CUTOFF {
            gather(
                &self.mini_fat,
                &self.mini_stream,
                MINI_SECTOR_LEN,
                0,
                entry.start,
                size,
            )
        } else {
            gather(
                &self.fat,
                self.bytes,
                self.sector_len,
                self.sector_len,
                entry.start,
                size,
            )
        }
    }
}

/// A compound file with the two streams of an encrypted workbook.
struct Encrypted<'a> {
    file: Compound<'a>,
    info: Entry,
    package: Entry,
}

impl<'a> Encrypted<'a> {
    /// `Ok(None)` for anything that is not a compound file, or is one without
    /// both streams: a legacy `.xls`, say.
    fn find(bytes: &'a [u8]) -> Result<Option<Self>, Damage> {
        if !bytes.starts_with(&SIGNATURE) {
            return Ok(None);
        }
        let file = Compound::parse(bytes)?;
        let info = file.child(ENCRYPTION_INFO)?.cloned();
        let package = file.child(ENCRYPTED_PACKAGE)?.cloned();
        Ok(match (info, package) {
            (Some(info), Some(package)) => Some(Self {
                file,
                info,
                package,
            }),
            _ => None,
        })
    }

    fn info(&self) -> Result<Vec<u8>, UnlockError> {
        let size = self
            .file
            .checked_len(self.info.size)
            .map_err(UnlockError::Unreadable)?;
        if size > MAX_INFO_LEN {
            return Err(UnlockError::Unreadable(Damage::EncryptionInfo));
        }
        self.file
            .stream(&self.info)
            .map_err(UnlockError::Unreadable)
    }

    fn package(&self) -> Result<Vec<u8>, UnlockError> {
        self.file
            .stream(&self.package)
            .map_err(UnlockError::Unreadable)
    }
}

/// What `EncryptionInfo` says.
pub(crate) enum Info {
    Agile(Agile),
    Standard(Standard),
}

/// Read `EncryptionInfo`, checking everything the decryption will rely on.
pub(crate) fn parse_info(info: &[u8]) -> Result<Info, UnlockError> {
    let damaged = UnlockError::Unreadable(Damage::EncryptionInfo);
    let (Some(major), Some(minor), Some(xml)) =
        (le16(info, 0), le16(info, 2), info.get(8..))
    else {
        return Err(damaged);
    };
    match (major, minor) {
        (4, 4) => Agile::parse(xml).map(Info::Agile),
        (2..=4, 2) => Standard::parse(info).map(Info::Standard),
        (3 | 4, 3) => Err(UnlockError::Unsupported(Unsupported::Extensible)),
        _ => Err(UnlockError::Unsupported(Unsupported::Version)),
    }
}

/// The plain size at the head of `EncryptedPackage`, and the whole blocks of
/// ciphertext that hold that many bytes. The field is eight bytes, but other
/// readers take the size from the low four and skip the rest, which a writer
/// may leave set; no file under `MAX_FILE_LEN` needs more than four.
fn package_parts(package: &[u8]) -> Result<(usize, &[u8]), UnlockError> {
    let damaged = UnlockError::Unreadable(Damage::Package);
    let size = le32(package, 0).ok_or(damaged)?;
    let size = usize::try_from(size).map_err(|_| damaged)?;
    let padded = size.checked_next_multiple_of(BLOCK_LEN).ok_or(damaged)?;
    let end = padded.checked_add(8).ok_or(damaged)?;
    let body = package.get(8..end).ok_or(damaged)?;
    Ok((size, body))
}

fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0u8, |differ, (a, b)| differ | (a ^ b))
            == 0
}

fn utf16le(password: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new(password.encode_utf16().flat_map(u16::to_le_bytes).collect())
}

/// `bytes` cut or padded with 0x36 to `len`, the way MS-OFFCRYPTO fits a
/// hash to a key or a salt to an IV.
fn fit(bytes: &[u8], len: usize) -> Zeroizing<Vec<u8>> {
    let mut fitted = Zeroizing::new(vec![0x36; len]);
    let n = len.min(bytes.len());
    fitted[..n].copy_from_slice(&bytes[..n]);
    fitted
}

fn iv(bytes: &[u8]) -> [u8; BLOCK_LEN] {
    let mut iv = [0x36; BLOCK_LEN];
    let n = BLOCK_LEN.min(bytes.len());
    iv[..n].copy_from_slice(&bytes[..n]);
    iv
}

enum Aes {
    Aes128(Aes128),
    Aes192(Aes192),
    Aes256(Aes256),
}

impl Aes {
    fn new(key: &[u8]) -> Result<Self, UnlockError> {
        let unsupported = UnlockError::Unsupported(Unsupported::Algorithm);
        match key.len() {
            16 => Aes128::new_from_slice(key).map(Self::Aes128),
            24 => Aes192::new_from_slice(key).map(Self::Aes192),
            32 => Aes256::new_from_slice(key).map(Self::Aes256),
            _ => return Err(unsupported),
        }
        .map_err(|_| unsupported)
    }

    fn decrypt_block(&self, block: &mut [u8]) {
        let block = GenericArray::from_mut_slice(block);
        match self {
            Self::Aes128(cipher) => cipher.decrypt_block(block),
            Self::Aes192(cipher) => cipher.decrypt_block(block),
            Self::Aes256(cipher) => cipher.decrypt_block(block),
        }
    }

    /// Callers hand over whole blocks; their lengths are checked when parsed.
    fn decrypt_ecb(&self, data: &mut [u8]) {
        for block in data.chunks_exact_mut(BLOCK_LEN) {
            self.decrypt_block(block);
        }
    }

    fn decrypt_cbc(&self, iv: &[u8; BLOCK_LEN], data: &mut [u8]) {
        let mut previous = *iv;
        for block in data.chunks_exact_mut(BLOCK_LEN) {
            let mut ciphertext = [0; BLOCK_LEN];
            ciphertext.copy_from_slice(block);
            self.decrypt_block(block);
            for (byte, mask) in block.iter_mut().zip(previous) {
                *byte ^= mask;
            }
            previous = ciphertext;
        }
    }
}

fn digest<D: Digest>(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let mut hasher = D::new();
    for part in parts {
        Digest::update(&mut hasher, part);
    }
    Zeroizing::new(hasher.finalize().to_vec())
}

/// H(salt + password), then `count` rounds of H(round + previous).
fn spin<D: Digest + FixedOutputReset>(
    salt: &[u8],
    password: &[u8],
    count: u32,
) -> Zeroizing<Vec<u8>> {
    let mut hasher = D::new();
    Digest::update(&mut hasher, salt);
    Digest::update(&mut hasher, password);
    let mut hash = Digest::finalize_reset(&mut hasher);
    for round in 0..count {
        Digest::update(&mut hasher, round.to_le_bytes());
        Digest::update(&mut hasher, &hash);
        Digest::finalize_into_reset(&mut hasher, &mut hash);
    }
    let spun = Zeroizing::new(hash.to_vec());
    hash.as_mut_slice().zeroize();
    spun
}

fn hmac_matches<M: Mac + KeyInit>(
    key: &[u8],
    data: &[u8],
    expected: &[u8],
) -> bool {
    match <M as KeyInit>::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(data);
            mac.verify_slice(expected).is_ok()
        }
        Err(_) => false,
    }
}

#[derive(Debug, Clone, Copy)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn named(name: &str) -> Option<Self> {
        match name {
            "SHA1" => Some(Self::Sha1),
            "SHA256" => Some(Self::Sha256),
            "SHA384" => Some(Self::Sha384),
            "SHA512" => Some(Self::Sha512),
            _ => None,
        }
    }

    fn len(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }

    fn digest(self, parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
        match self {
            Self::Sha1 => digest::<Sha1>(parts),
            Self::Sha256 => digest::<Sha256>(parts),
            Self::Sha384 => digest::<Sha384>(parts),
            Self::Sha512 => digest::<Sha512>(parts),
        }
    }

    fn spin(
        self,
        salt: &[u8],
        password: &[u8],
        count: u32,
    ) -> Zeroizing<Vec<u8>> {
        match self {
            Self::Sha1 => spin::<Sha1>(salt, password, count),
            Self::Sha256 => spin::<Sha256>(salt, password, count),
            Self::Sha384 => spin::<Sha384>(salt, password, count),
            Self::Sha512 => spin::<Sha512>(salt, password, count),
        }
    }

    fn hmac_matches(self, key: &[u8], data: &[u8], expected: &[u8]) -> bool {
        match self {
            Self::Sha1 => hmac_matches::<Hmac<Sha1>>(key, data, expected),
            Self::Sha256 => hmac_matches::<Hmac<Sha256>>(key, data, expected),
            Self::Sha384 => hmac_matches::<Hmac<Sha384>>(key, data, expected),
            Self::Sha512 => hmac_matches::<Hmac<Sha512>>(key, data, expected),
        }
    }
}

/// The attributes of one element of the agile XML, by local name.
struct Fields(BTreeMap<String, String>);

impl Fields {
    fn read(element: &BytesStart<'_>) -> Result<Self, UnlockError> {
        let damaged = UnlockError::Unreadable(Damage::EncryptionInfo);
        let mut fields = BTreeMap::new();
        for attribute in element.attributes() {
            let attribute = attribute.map_err(|_| damaged)?;
            let name = std::str::from_utf8(attribute.key.local_name().as_ref())
                .map_err(|_| damaged)?
                .to_owned();
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|_| damaged)?
                .into_owned();
            fields.insert(name, value);
        }
        Ok(Self(fields))
    }

    fn text(&self, name: &str) -> Result<&str, UnlockError> {
        self.0
            .get(name)
            .map(|value| value.trim())
            .ok_or(UnlockError::Unreadable(Damage::EncryptionInfo))
    }

    fn number(&self, name: &str) -> Result<usize, UnlockError> {
        self.text(name)?
            .parse()
            .map_err(|_| UnlockError::Unreadable(Damage::EncryptionInfo))
    }

    fn bytes(&self, name: &str) -> Result<Vec<u8>, UnlockError> {
        base64::engine::general_purpose::STANDARD
            .decode(self.text(name)?)
            .map_err(|_| UnlockError::Unreadable(Damage::EncryptionInfo))
    }

    /// Ciphertext: whole AES blocks, at least `least` bytes of them.
    fn blocks(&self, name: &str, least: usize) -> Result<Vec<u8>, UnlockError> {
        let bytes = self.bytes(name)?;
        if bytes.len() < least || bytes.len() % BLOCK_LEN != 0 {
            return Err(UnlockError::Unreadable(Damage::EncryptionInfo));
        }
        Ok(bytes)
    }
}

/// The cipher settings `keyData` and `p:encryptedKey` each carry.
struct Cipher {
    key_len: usize,
    hash: Hash,
    salt: Vec<u8>,
}

impl Cipher {
    fn read(fields: &Fields) -> Result<Self, UnlockError> {
        let unsupported = UnlockError::Unsupported(Unsupported::Algorithm);
        let damaged = UnlockError::Unreadable(Damage::EncryptionInfo);
        if fields.text("cipherAlgorithm")? != "AES"
            || fields.text("cipherChaining")? != "ChainingModeCBC"
            || fields.number("blockSize")? != BLOCK_LEN
        {
            return Err(unsupported);
        }
        let hash =
            Hash::named(fields.text("hashAlgorithm")?).ok_or(unsupported)?;
        let key_len = match fields.number("keyBits")? {
            128 => 16,
            192 => 24,
            256 => 32,
            _ => return Err(unsupported),
        };
        let salt = fields.bytes("saltValue")?;
        if fields.number("hashSize")? != hash.len()
            || salt.is_empty()
            || salt.len() != fields.number("saltSize")?
        {
            return Err(damaged);
        }
        Ok(Self {
            key_len,
            hash,
            salt,
        })
    }
}

/// Agile encryption, from the XML in `EncryptionInfo`.
pub(crate) struct Agile {
    key_data: Cipher,
    /// `encryptedHmacKey` and `encryptedHmacValue`, which every password-
    /// encrypted file from Excel or LibreOffice carries.
    integrity: Option<(Vec<u8>, Vec<u8>)>,
    password: PasswordKey,
}

/// `p:encryptedKey`: how the package key is wrapped under the password.
struct PasswordKey {
    cipher: Cipher,
    spin_count: u32,
    verifier_input: Vec<u8>,
    verifier_hash: Vec<u8>,
    key_value: Vec<u8>,
}

impl Agile {
    fn parse(xml: &[u8]) -> Result<Self, UnlockError> {
        let damaged = UnlockError::Unreadable(Damage::EncryptionInfo);
        let xml = std::str::from_utf8(xml).map_err(|_| damaged)?;
        let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));

        let mut key_data = None;
        let mut integrity = None;
        let mut password = None;
        let mut encryptors = false;
        let mut in_password = false;
        loop {
            let (element, opens) =
                match reader.read_event().map_err(|_| damaged)? {
                    Event::Start(element) => (element, true),
                    Event::Empty(element) => (element, false),
                    Event::End(element) => {
                        if element.local_name().as_ref() == b"keyEncryptor" {
                            in_password = false;
                        }
                        continue;
                    }
                    Event::Eof => break,
                    _ => continue,
                };
            match element.local_name().as_ref() {
                b"keyData" => key_data = Some(Fields::read(&element)?),
                b"dataIntegrity" => integrity = Some(Fields::read(&element)?),
                b"keyEncryptors" => encryptors = true,
                b"keyEncryptor" => {
                    in_password = opens
                        && Fields::read(&element)?.text("uri").ok()
                            == Some(PASSWORD_URI);
                }
                b"encryptedKey" if in_password => {
                    password = Some(Fields::read(&element)?);
                }
                _ => {}
            }
        }

        let key_data = Cipher::read(&key_data.ok_or(damaged)?)?;
        if !encryptors {
            return Err(damaged);
        }
        let password = password
            .ok_or(UnlockError::Unsupported(Unsupported::NoPasswordKey))?;
        let cipher = Cipher::read(&password)?;
        let spin_count = u32::try_from(password.number("spinCount")?)
            .ok()
            .filter(|&count| count <= MAX_SPIN_COUNT)
            .ok_or(damaged)?;
        let password = PasswordKey {
            verifier_input: password
                .blocks("encryptedVerifierHashInput", cipher.salt.len())?,
            verifier_hash: password
                .blocks("encryptedVerifierHashValue", cipher.hash.len())?,
            key_value: password
                .blocks("encryptedKeyValue", key_data.key_len)?,
            cipher,
            spin_count,
        };
        let integrity = match integrity {
            Some(fields) => {
                let least = key_data.hash.len();
                Some((
                    fields.blocks("encryptedHmacKey", least)?,
                    fields.blocks("encryptedHmacValue", least)?,
                ))
            }
            None => None,
        };
        Ok(Self {
            key_data,
            integrity,
            password,
        })
    }

    fn decrypt(
        &self,
        password: &str,
        package: &[u8],
    ) -> Result<Vec<u8>, UnlockError> {
        let secret = self.password.unwrap(password, self.key_data.key_len)?;
        let cipher = Aes::new(&secret)?;
        let hash = self.key_data.hash;
        let salt: &[u8] = &self.key_data.salt;

        // The HMAC covers the stream as stored, size field included, and is
        // checked before a byte of it is decrypted.
        let (encrypted_key, encrypted_value) = self
            .integrity
            .as_ref()
            .ok_or(UnlockError::IntegrityMismatch)?;
        let mut hmac_key = Zeroizing::new(encrypted_key.clone());
        cipher.decrypt_cbc(
            &iv(&hash.digest(&[salt, &INTEGRITY_KEY_BLOCK[..]])),
            &mut hmac_key,
        );
        let mut hmac_value = encrypted_value.clone();
        cipher.decrypt_cbc(
            &iv(&hash.digest(&[salt, &INTEGRITY_VALUE_BLOCK[..]])),
            &mut hmac_value,
        );
        let len = hash.len();
        if !hash.hmac_matches(&hmac_key[..len], package, &hmac_value[..len]) {
            return Err(UnlockError::IntegrityMismatch);
        }

        let (size, body) = package_parts(package)?;
        let mut plain = body.to_vec();
        for (index, segment) in plain.chunks_mut(SEGMENT_LEN).enumerate() {
            let index = u32::try_from(index)
                .map_err(|_| UnlockError::Unreadable(Damage::Package))?;
            let segment_iv =
                iv(&hash.digest(&[salt, &index.to_le_bytes()[..]]));
            cipher.decrypt_cbc(&segment_iv, segment);
        }
        plain.truncate(size);
        Ok(plain)
    }
}

impl PasswordKey {
    /// The key the package is encrypted with, once the password is shown to
    /// be the right one.
    fn unwrap(
        &self,
        password: &str,
        key_len: usize,
    ) -> Result<Zeroizing<Vec<u8>>, UnlockError> {
        let cipher = &self.cipher;
        let spun =
            cipher
                .hash
                .spin(&cipher.salt, &utf16le(password), self.spin_count);
        let salt_iv = iv(&cipher.salt);
        let decrypt = |block: &[u8; 8], data: &[u8]| {
            let key = fit(
                &cipher.hash.digest(&[&spun[..], &block[..]]),
                cipher.key_len,
            );
            let mut out = Zeroizing::new(data.to_vec());
            Aes::new(&key)?.decrypt_cbc(&salt_iv, &mut out);
            Ok::<_, UnlockError>(out)
        };

        let input = decrypt(&VERIFIER_INPUT_BLOCK, &self.verifier_input)?;
        let value = decrypt(&VERIFIER_HASH_BLOCK, &self.verifier_hash)?;
        let expected = cipher.hash.digest(&[&input[..cipher.salt.len()]]);
        if !same(&expected, &value[..cipher.hash.len()]) {
            return Err(UnlockError::WrongPassword);
        }
        let mut secret = decrypt(&KEY_VALUE_BLOCK, &self.key_value)?;
        secret.truncate(key_len);
        Ok(secret)
    }
}

/// Standard encryption: the binary header and verifier in `EncryptionInfo`.
pub(crate) struct Standard {
    key_len: usize,
    salt: [u8; 16],
    verifier: [u8; 16],
    verifier_hash: [u8; 32],
}

impl Standard {
    fn parse(info: &[u8]) -> Result<Self, UnlockError> {
        let damaged = UnlockError::Unreadable(Damage::EncryptionInfo);

        let flags = le32(info, 4).ok_or(damaged)?;
        let header_len = le32(info, 8).ok_or(damaged)? as usize;
        let header_end = header_len.checked_add(12).ok_or(damaged)?;
        let header = info.get(12..header_end).ok_or(damaged)?;
        let verifier = info.get(header_end..).ok_or(damaged)?;
        // Flags, SizeExtra, AlgID, AlgIDHash, KeySize, ProviderType and two
        // reserved words come before the provider's name.
        if header.len() < 32 {
            return Err(damaged);
        }
        let field = |at| le32(header, at).ok_or(damaged);
        let flags = flags | field(0)?;
        let algorithm = field(8)?;
        let hash = field(12)?;
        let key_bits = field(16)?;

        if flags & F_EXTERNAL != 0 {
            return Err(UnlockError::Unsupported(Unsupported::Extensible));
        }
        if flags & F_AES == 0 || algorithm == ALG_RC4 {
            return Err(UnlockError::Unsupported(Unsupported::Rc4));
        }
        if flags & F_CRYPTO_API == 0 || (hash != 0 && hash != ALG_SHA1) {
            return Err(UnlockError::Unsupported(Unsupported::Algorithm));
        }
        let key_len = match algorithm {
            0 | ALG_AES_128 => 16,
            ALG_AES_192 => 24,
            ALG_AES_256 => 32,
            _ => return Err(UnlockError::Unsupported(Unsupported::Algorithm)),
        };
        if key_bits != 0 && key_bits as usize != key_len * 8 {
            return Err(UnlockError::Unsupported(Unsupported::Algorithm));
        }

        // SaltSize, Salt, EncryptedVerifier, VerifierHashSize and
        // EncryptedVerifierHash, padded to two AES blocks.
        let array = |from: usize| {
            verifier
                .get(from..)
                .and_then(|rest| rest.get(..16))
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .ok_or(damaged)
        };
        if le32(verifier, 0) != Some(16) || le32(verifier, 36) != Some(20) {
            return Err(damaged);
        }
        let verifier_hash = verifier
            .get(40..72)
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
            .ok_or(damaged)?;
        Ok(Self {
            key_len,
            salt: array(4)?,
            verifier: array(20)?,
            verifier_hash,
        })
    }

    fn decrypt(
        &self,
        password: &str,
        package: &[u8],
    ) -> Result<Vec<u8>, UnlockError> {
        let cipher = Aes::new(&self.key(password))?;
        let mut verifier = Zeroizing::new(self.verifier);
        cipher.decrypt_ecb(&mut verifier[..]);
        let mut hash = Zeroizing::new(self.verifier_hash);
        cipher.decrypt_ecb(&mut hash[..]);
        if !same(&digest::<Sha1>(&[&verifier[..]]), &hash[..20]) {
            return Err(UnlockError::WrongPassword);
        }

        let (size, body) = package_parts(package)?;
        let mut plain = body.to_vec();
        cipher.decrypt_ecb(&mut plain);
        plain.truncate(size);
        Ok(plain)
    }

    /// MS-OFFCRYPTO 2.3.4.7: the password hash, stretched by a fixed
    /// 50,000 rounds of SHA-1, then widened the way CryptDeriveKey widens it.
    fn key(&self, password: &str) -> Zeroizing<Vec<u8>> {
        let spun =
            spin::<Sha1>(&self.salt, &utf16le(password), STANDARD_SPIN_COUNT);
        let derived = digest::<Sha1>(&[&spun[..], &0u32.to_le_bytes()[..]]);
        let mut inner = Zeroizing::new([0x36u8; 64]);
        let mut outer = Zeroizing::new([0x5Cu8; 64]);
        for (at, byte) in derived.iter().enumerate() {
            inner[at] ^= byte;
            outer[at] ^= byte;
        }
        let mut key = Zeroizing::new(Vec::with_capacity(40));
        key.extend_from_slice(&digest::<Sha1>(&[&inner[..]]));
        key.extend_from_slice(&digest::<Sha1>(&[&outer[..]]));
        key.truncate(self.key_len);
        key
    }
}

#[cfg(test)]
#[path = "xlsx_password_tests.rs"]
mod tests;
