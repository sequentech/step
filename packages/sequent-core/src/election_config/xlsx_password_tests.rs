// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::election_config::problem::Code;
use crate::election_config::xlsx::{read_xlsx, read_xlsx_with_password};

const PLAIN: &[u8] = include_bytes!("xlsx_password_fixtures/plain.xlsx");
const AGILE: &[u8] = include_bytes!("xlsx_password_fixtures/agile.xlsx");
const STANDARD: &[u8] = include_bytes!("xlsx_password_fixtures/standard.xlsx");

/// Made up for these fixtures. Not ASCII, so a password reaching the key
/// derivation as anything but UTF-16 fails here.
const FAKE_PASSWORD: &str = "fixture-Contraseña";

const SECTOR: usize = 512;

// Just enough of the compound file format to find what a test damages,
// written apart from the reader so a test does not lean on the code it checks.
// Both fixtures use 512-byte sectors and a single FAT sector.

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn sector_at(sector: u32) -> usize {
    (sector as usize + 1) * SECTOR
}

fn fat_entry_at(bytes: &[u8], sector: u32) -> usize {
    assert!(sector < 128, "the fixtures have one FAT sector");
    sector_at(u32_at(bytes, 0x4C)) + 4 * sector as usize
}

/// The offset of the directory entry called `name`.
fn entry_at(bytes: &[u8], name: &str) -> usize {
    let wanted: Vec<u8> =
        name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut sector = u32_at(bytes, 0x30);
    for _ in 0..16 {
        for slot in 0..SECTOR / 128 {
            let at = sector_at(sector) + slot * 128;
            if bytes[at..].starts_with(&wanted) {
                return at;
            }
        }
        sector = u32_at(bytes, fat_entry_at(bytes, sector));
    }
    panic!("no directory entry called {name}");
}

fn start_of(bytes: &[u8], name: &str) -> u32 {
    u32_at(bytes, entry_at(bytes, name) + 0x74)
}

fn size_of(bytes: &[u8], name: &str) -> u32 {
    u32_at(bytes, entry_at(bytes, name) + 0x78)
}

fn unreadable(result: Result<Vec<u8>, UnlockError>) -> Damage {
    match result {
        Err(UnlockError::Unreadable(damage)) => damage,
        Err(other) => panic!("expected a damaged file, got {other:?}"),
        Ok(_) => panic!("expected a damaged file, it opened"),
    }
}

#[test]
fn the_fixtures_are_what_they_say() {
    assert_eq!(workbook_encryption(PLAIN), WorkbookEncryption::None);
    assert_eq!(workbook_encryption(AGILE), WorkbookEncryption::Agile);
    assert_eq!(workbook_encryption(STANDARD), WorkbookEncryption::Standard);
}

#[test]
fn an_ordinary_workbook_goes_through_untouched() {
    match unlock_workbook(PLAIN, None) {
        Ok(Cow::Borrowed(bytes)) => assert_eq!(bytes, PLAIN),
        other => panic!("expected the same bytes back, got {other:?}"),
    }
    // A password for a workbook that has none changes nothing either.
    match unlock_workbook(PLAIN, Some(FAKE_PASSWORD)) {
        Ok(Cow::Borrowed(bytes)) => assert_eq!(bytes, PLAIN),
        other => panic!("expected the same bytes back, got {other:?}"),
    }
    assert_eq!(
        read_xlsx_with_password(PLAIN, Some(FAKE_PASSWORD)).unwrap(),
        read_xlsx(PLAIN).unwrap()
    );
}

#[test]
fn neither_text_nor_a_zip_is_taken_for_an_encrypted_workbook() {
    for bytes in [&b""[..], b"PK\x03\x04", b"{\"version\": 3}", &[0xD0, 0xCF]] {
        assert_eq!(workbook_encryption(bytes), WorkbookEncryption::None);
        assert!(matches!(unlock_workbook(bytes, None), Ok(Cow::Borrowed(_))));
    }
}

#[test]
fn the_right_password_opens_an_agile_workbook_byte_for_byte() {
    assert_eq!(decrypt_workbook(AGILE, FAKE_PASSWORD).unwrap(), PLAIN);
}

#[test]
fn the_right_password_opens_a_standard_workbook_cell_for_cell() {
    let opened = decrypt_workbook(STANDARD, FAKE_PASSWORD).unwrap();
    assert_eq!(read_xlsx(&opened).unwrap(), read_xlsx(PLAIN).unwrap());
}

#[test]
fn read_xlsx_with_the_password_reads_the_plain_workbook() {
    let plain = read_xlsx(PLAIN).unwrap();
    for encrypted in [AGILE, STANDARD] {
        assert_eq!(
            read_xlsx_with_password(encrypted, Some(FAKE_PASSWORD)).unwrap(),
            plain
        );
    }
}

#[test]
fn a_wrong_password_is_refused_and_nothing_is_read() {
    for encrypted in [AGILE, STANDARD] {
        for wrong in ["", "fixture-contraseña", "fixture-Contrasena", "x"] {
            assert_eq!(
                decrypt_workbook(encrypted, wrong),
                Err(UnlockError::WrongPassword)
            );
            let problem =
                read_xlsx_with_password(encrypted, Some(wrong)).unwrap_err();
            assert_eq!(problem.code, Code::WrongPassword);
        }
    }
}

#[test]
fn no_password_asks_for_one() {
    for encrypted in [AGILE, STANDARD] {
        assert!(matches!(
            unlock_workbook(encrypted, None),
            Err(UnlockError::PasswordRequired)
        ));
        let problem = read_xlsx(encrypted).unwrap_err();
        assert_eq!(problem.code, Code::PasswordRequired);
        assert_eq!(problem.path, "workbook");
    }
}

#[test]
fn no_error_carries_the_password() {
    let mut tampered = AGILE.to_vec();
    let package = sector_at(start_of(AGILE, "EncryptedPackage"));
    tampered[package + 100] ^= 1;

    let errors = [
        unlock_workbook(AGILE, None).unwrap_err(),
        decrypt_workbook(AGILE, "fixture-Contraseña!").unwrap_err(),
        decrypt_workbook(&tampered, FAKE_PASSWORD).unwrap_err(),
        decrypt_workbook(&AGILE[..4000], FAKE_PASSWORD).unwrap_err(),
    ];
    for error in errors {
        let problem = serde_json::to_string(&error.problem()).unwrap();
        let shown = format!("{error} {error:?} {problem}");
        assert!(!shown.contains("Contrase"), "{shown}");
    }
}

#[test]
fn each_refusal_has_its_own_code() {
    let cases = [
        (UnlockError::PasswordRequired, Code::PasswordRequired),
        (UnlockError::WrongPassword, Code::WrongPassword),
        (
            UnlockError::Unsupported(Unsupported::Rc4),
            Code::UnsupportedEncryption,
        ),
        (UnlockError::Unreadable(Damage::Chain), Code::Unreadable),
        (UnlockError::IntegrityMismatch, Code::IntegrityMismatch),
    ];
    for (error, code) in cases {
        let problem = error.problem();
        assert_eq!(problem.code, code, "{error:?}");
        assert_eq!(problem.path, "workbook");
        assert!(!problem.message.is_empty());
    }
}

#[test]
fn a_changed_byte_fails_the_integrity_check() {
    let package = sector_at(start_of(AGILE, "EncryptedPackage"));
    for at in [package + 3, package + 100, package + 5000] {
        let mut tampered = AGILE.to_vec();
        tampered[at] ^= 0x40;
        assert_eq!(
            decrypt_workbook(&tampered, FAKE_PASSWORD),
            Err(UnlockError::IntegrityMismatch),
            "byte {at}"
        );
        // The password is checked first, and still decides.
        assert_eq!(
            decrypt_workbook(&tampered, "wrong"),
            Err(UnlockError::WrongPassword)
        );
    }
}

#[test]
fn a_truncated_file_is_refused_or_still_whole() {
    for encrypted in [AGILE, STANDARD] {
        let expected = read_xlsx(PLAIN).unwrap();
        for len in (0..encrypted.len()).step_by(61).chain([511, 512, 513]) {
            let cut = &encrypted[..len];
            // Never a panic, and never a different workbook: either the part
            // that is gone held nothing that was needed, or it is refused.
            let _ = workbook_encryption(cut);
            if let Ok(workbook) =
                read_xlsx_with_password(cut, Some(FAKE_PASSWORD))
            {
                assert_eq!(workbook, expected, "cut at {len}");
            }
        }
        unreadable(decrypt_workbook(&encrypted[..SECTOR], FAKE_PASSWORD));
        unreadable(decrypt_workbook(
            &encrypted[..encrypted.len() / 2],
            FAKE_PASSWORD,
        ));
    }
}

#[test]
fn a_looping_chain_is_refused_rather_than_followed() {
    for encrypted in [AGILE, STANDARD] {
        // The package's first sector points back at itself.
        let mut looped = encrypted.to_vec();
        let start = start_of(encrypted, "EncryptedPackage");
        assert!(size_of(encrypted, "EncryptedPackage") as usize > 2 * SECTOR);
        put_u32(&mut looped, fat_entry_at(encrypted, start), start);
        assert_eq!(
            unreadable(decrypt_workbook(&looped, FAKE_PASSWORD)),
            Damage::Chain
        );

        // So does the directory's.
        let mut looped = encrypted.to_vec();
        let directory = u32_at(encrypted, 0x30);
        put_u32(&mut looped, fat_entry_at(encrypted, directory), directory);
        assert_eq!(
            unreadable(decrypt_workbook(&looped, FAKE_PASSWORD)),
            Damage::Chain
        );
        assert_eq!(workbook_encryption(&looped), WorkbookEncryption::None);

        // And the first mini sector of `EncryptionInfo`, which is small enough
        // to be kept in the mini stream.
        let mut looped = encrypted.to_vec();
        let info = start_of(encrypted, "EncryptionInfo");
        assert!(size_of(encrypted, "EncryptionInfo") > 64);
        assert!(info < 128);
        let mini_fat = sector_at(u32_at(encrypted, 0x3C));
        put_u32(&mut looped, mini_fat + 4 * info as usize, info);
        assert_eq!(
            unreadable(decrypt_workbook(&looped, FAKE_PASSWORD)),
            Damage::Chain
        );
    }
}

#[test]
fn a_looping_difat_chain_is_refused() {
    // The DIFAT only has sectors of its own past 109 FAT sectors, so the file
    // is given room for that many before its DIFAT is made to loop.
    let mut looped = AGILE.to_vec();
    let difat = (looped.len() / SECTOR - 1) as u32;
    looped.resize(looped.len() + 400 * SECTOR, 0);
    let fat = u32_at(&looped, 0x4C);
    for slot in 0..109 {
        put_u32(&mut looped, 0x4C + 4 * slot, fat);
    }
    // More than the header's 109 and the first DIFAT sector's 127 together,
    // so the walk has to come back round to the sector it started from.
    put_u32(&mut looped, 0x2C, 300);
    put_u32(&mut looped, 0x44, difat);
    put_u32(&mut looped, 0x48, 2);
    let at = sector_at(difat);
    for slot in 0..127 {
        put_u32(&mut looped, at + 4 * slot, fat);
    }
    put_u32(&mut looped, at + 4 * 127, difat);
    assert_eq!(
        unreadable(decrypt_workbook(&looped, FAKE_PASSWORD)),
        Damage::Chain
    );
}

#[test]
fn a_size_the_file_cannot_hold_is_refused_before_anything_is_allocated() {
    for encrypted in [AGILE, STANDARD] {
        for name in ["EncryptedPackage", "EncryptionInfo"] {
            let mut oversized = encrypted.to_vec();
            put_u32(
                &mut oversized,
                entry_at(encrypted, name) + 0x78,
                0xFFFF_FF00,
            );
            assert_eq!(
                unreadable(decrypt_workbook(&oversized, FAKE_PASSWORD)),
                Damage::StreamSize,
                "{name}"
            );
        }

        // More FAT sectors than the file has sectors.
        let mut oversized = encrypted.to_vec();
        put_u32(&mut oversized, 0x2C, u32::MAX);
        assert_eq!(
            unreadable(decrypt_workbook(&oversized, FAKE_PASSWORD)),
            Damage::Header
        );
    }

    // The plain size at the head of the package. The integrity check covers
    // it in an agile file; a standard one has no such check, so the size
    // itself has to be checked against what follows it.
    let mut agile = AGILE.to_vec();
    let at = sector_at(start_of(AGILE, "EncryptedPackage"));
    agile[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        decrypt_workbook(&agile, FAKE_PASSWORD),
        Err(UnlockError::IntegrityMismatch)
    );
    let mut standard = STANDARD.to_vec();
    let at = sector_at(start_of(STANDARD, "EncryptedPackage"));
    standard[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        unreadable(decrypt_workbook(&standard, FAKE_PASSWORD)),
        Damage::Package
    );
}

#[test]
fn the_reserved_half_of_the_package_size_is_not_read() {
    // LibreOffice and other readers take the size from the low four bytes and
    // skip the other four, so a writer may leave something there.
    let mut standard = STANDARD.to_vec();
    let at = sector_at(start_of(STANDARD, "EncryptedPackage"));
    standard[at + 4..at + 8].copy_from_slice(&[0x5A; 4]);
    assert_eq!(
        decrypt_workbook(&standard, FAKE_PASSWORD).unwrap(),
        decrypt_workbook(STANDARD, FAKE_PASSWORD).unwrap()
    );
}

#[test]
fn a_header_no_tool_writes_is_refused() {
    for (at, value) in [(0x1A, 5u16), (0x1C, 0xFEFF), (0x1E, 30), (0x20, 7)] {
        let mut odd = AGILE.to_vec();
        odd[at..at + 2].copy_from_slice(&value.to_le_bytes());
        assert_eq!(
            unreadable(decrypt_workbook(&odd, FAKE_PASSWORD)),
            Damage::Header,
            "{at:#x}"
        );
    }
}

/// A standard `EncryptionInfo` with the given flags and algorithm.
fn standard_info(flags: u32, algorithm: u32) -> Vec<u8> {
    let mut info = Vec::new();
    info.extend(3u16.to_le_bytes());
    info.extend(2u16.to_le_bytes());
    info.extend(flags.to_le_bytes());
    let csp: Vec<u8> =
        "Microsoft Enhanced RSA and AES Cryptographic Provider\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
    info.extend(((32 + csp.len()) as u32).to_le_bytes());
    for field in [flags, 0, algorithm, 0x8004, 128, 0x18, 0, 0] {
        info.extend(field.to_le_bytes());
    }
    info.extend(csp);
    info.extend(16u32.to_le_bytes());
    info.extend([7u8; 16]);
    info.extend([8u8; 16]);
    info.extend(20u32.to_le_bytes());
    info.extend([9u8; 32]);
    info
}

const BYTES_16: &str = "AAECAwQFBgcICQoLDA0ODw==";
const BYTES_32: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const BYTES_64: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+Pw==";

/// An agile `EncryptionInfo` around the given key encryptors.
fn agile_info(cipher_chaining: &str, encryptors: &str) -> Vec<u8> {
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password" xmlns:c="http://schemas.microsoft.com/office/2006/keyEncryptor/certificate"><keyData saltSize="16" blockSize="16" keyBits="256" hashSize="64" cipherAlgorithm="AES" cipherChaining="{cipher_chaining}" hashAlgorithm="SHA512" saltValue="{BYTES_16}"/><dataIntegrity encryptedHmacKey="{BYTES_64}" encryptedHmacValue="{BYTES_64}"/><keyEncryptors>{encryptors}</keyEncryptors></encryption>"#
    );
    let mut info = Vec::new();
    info.extend(4u16.to_le_bytes());
    info.extend(4u16.to_le_bytes());
    info.extend(0x40u32.to_le_bytes());
    info.extend(xml.as_bytes());
    info
}

fn password_encryptor(spin_count: u32) -> String {
    format!(
        r#"<keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="{spin_count}" saltSize="16" blockSize="16" keyBits="256" hashSize="64" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA512" saltValue="{BYTES_16}" encryptedVerifierHashInput="{BYTES_16}" encryptedVerifierHashValue="{BYTES_64}" encryptedKeyValue="{BYTES_32}"/></keyEncryptor>"#
    )
}

#[test]
fn encryption_this_reader_does_not_decrypt_is_named() {
    const AES_128: u32 = 0x660E;
    let unsupported = |info: Vec<u8>| match parse_info(&info) {
        Err(UnlockError::Unsupported(kind)) => kind,
        Err(other) => panic!("expected unsupported, got {other:?}"),
        Ok(_) => panic!("expected unsupported, it parsed"),
    };

    assert!(matches!(
        parse_info(&standard_info(0x24, AES_128)),
        Ok(Info::Standard(_))
    ));
    assert_eq!(unsupported(standard_info(0x04, 0x6801)), Unsupported::Rc4);
    assert_eq!(
        unsupported(standard_info(0x34, AES_128)),
        Unsupported::Extensible
    );
    assert_eq!(
        unsupported(standard_info(0x24, 0x6602)),
        Unsupported::Algorithm
    );

    let mut extensible = standard_info(0x24, AES_128);
    extensible[2..4].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(unsupported(extensible), Unsupported::Extensible);
    let mut ancient = standard_info(0x24, AES_128);
    ancient[..4].copy_from_slice(&[1, 0, 1, 0]);
    assert_eq!(unsupported(ancient), Unsupported::Version);

    assert!(matches!(
        parse_info(&agile_info(
            "ChainingModeCBC",
            &password_encryptor(100_000)
        )),
        Ok(Info::Agile(_))
    ));
    assert_eq!(
        unsupported(agile_info(
            "ChainingModeCFB",
            &password_encryptor(100_000)
        )),
        Unsupported::Algorithm
    );
    let certificate = r#"<keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/certificate"><c:encryptedKey encryptedKeyValue="AAAA" x509Certificate="AAAA" certVerifier="AAAA"/></keyEncryptor>"#;
    assert_eq!(
        unsupported(agile_info("ChainingModeCBC", certificate)),
        Unsupported::NoPasswordKey
    );
}

#[test]
fn an_unbounded_spin_count_is_refused_before_any_hashing() {
    let info = agile_info("ChainingModeCBC", &password_encryptor(10_000_001));
    assert!(matches!(
        parse_info(&info),
        Err(UnlockError::Unreadable(Damage::EncryptionInfo))
    ));
}

#[test]
fn a_damaged_encryption_record_is_refused() {
    for info in [
        Vec::new(),
        vec![4, 0, 4, 0],
        agile_info("ChainingModeCBC", &password_encryptor(100_000))[..60]
            .to_vec(),
        standard_info(0x24, 0x660E)[..40].to_vec(),
    ] {
        assert!(
            matches!(
                parse_info(&info),
                Err(UnlockError::Unreadable(Damage::EncryptionInfo))
            ),
            "{info:?}"
        );
    }
}

/// The same workbook builds the same package whether it arrived encrypted or
/// not, and opens the same way.
#[cfg(feature = "election_config_archive")]
mod same_package {
    use super::*;
    use crate::election_config::archive::{layout, Layout};
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::open::open_named;
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    fn package(bytes: &[u8]) -> Layout {
        let workbook = read_xlsx(bytes).unwrap();
        let templates = TemplateSet::builtin().unwrap();
        match build(
            &workbook,
            &templates,
            &BuildOptions::default(),
            &Sources::default(),
        ) {
            Ok(bundle) => layout(&bundle),
            Err(report) => panic!("expected a clean build, got:\n{report}"),
        }
    }

    #[test]
    fn an_encrypted_workbook_builds_the_package_its_plain_copy_builds() {
        let plain = package(PLAIN);
        for encrypted in [AGILE, STANDARD] {
            let opened = decrypt_workbook(encrypted, FAKE_PASSWORD).unwrap();
            assert_eq!(package(&opened), plain);
        }
    }

    #[test]
    fn opening_an_encrypted_workbook_asks_for_its_password() {
        for encrypted in [AGILE, STANDARD] {
            let report = open_named(encrypted, Some("event.xlsx")).unwrap_err();
            let codes: Vec<Code> =
                report.problems.iter().map(|p| p.code).collect();
            assert_eq!(codes, [Code::PasswordRequired]);
        }
        let opened = decrypt_workbook(AGILE, FAKE_PASSWORD).unwrap();
        let from_decrypted = open_named(&opened, Some("event.xlsx")).unwrap();
        let from_plain = open_named(PLAIN, Some("event.xlsx")).unwrap();
        assert!(from_decrypted.plan == from_plain.plan);
    }
}
