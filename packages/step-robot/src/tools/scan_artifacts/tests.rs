// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The scanner's rules on synthetic results directories (ported from
//! `test_scan_artifacts.py` and `test_robot.py`'s `ArtifactScanTests` and scan cases).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;

use base64::Engine as _;

use super::*;

// Synthetic values only; none is a credential of any environment.
const ENV: &str = "# development
CLOUDFLARE_API_KEY=synthetic-api-key-value-0001
SSP_SECRET_SALT=synthetic-salt-value-0002
AWS_SM_KEY_PREFIX=not-a-secret-prefix
KEYCLOAK_ADMIN_PASSWORD=synthetic-admin-value-0003
";

fn repo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Scan {
    _directory: tempfile::TempDir,
    results: std::path::PathBuf,
    secrets: Secrets,
}

impl Scan {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let env = directory.path().join("env");
        std::fs::write(&env, ENV).unwrap();
        let secrets = configured_secrets(&env).unwrap();
        let results = directory.path().join("results");
        std::fs::create_dir(&results).unwrap();
        Self {
            _directory: directory,
            results,
            secrets,
        }
    }

    fn found(&self, name: &str, text: &str) -> Vec<String> {
        std::fs::write(self.results.join(name), text).unwrap();
        findings(&self.results, &self.secrets, &BTreeSet::new())
            .into_iter()
            .map(|(_, description)| description)
            .collect()
    }

    fn archive(&self, name: &str, members: &[(&str, &[u8])]) -> Vec<Finding> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut archive = zip::ZipWriter::new(&mut buffer);
            for (member, content) in members {
                archive
                    .start_file(*member, zip::write::SimpleFileOptions::default())
                    .unwrap();
                archive.write_all(content).unwrap();
            }
            archive.finish().unwrap();
        }
        std::fs::write(self.results.join(name), buffer.into_inner()).unwrap();
        findings(&self.results, &self.secrets, &BTreeSet::new())
    }
}

#[test]
fn api_keys_and_salts_are_configured_secrets_but_key_prefixes_are_not() {
    let scan = Scan::new();
    assert!(scan.secrets.contains_key("synthetic-api-key-value-0001"));
    assert!(scan.secrets.contains_key("synthetic-salt-value-0002"));
    assert!(scan.secrets.contains_key("synthetic-admin-value-0003"));
    assert!(!scan.secrets.contains_key("not-a-secret-prefix"));
}

#[test]
fn a_configured_api_key_in_a_report_is_refused() {
    let scan = Scan::new();
    assert_eq!(
        scan.found("output.xml", "<msg>key synthetic-api-key-value-0001</msg>"),
        ["value of CLOUDFLARE_API_KEY"]
    );
}

#[test]
fn the_signer_policy_and_its_source_links_are_public_references() {
    let mut scan = Scan::new();
    let field = "electoral_log_signer_policy";
    let stem = "electoral_log";
    let name = "ELECTORAL_LOG_PG_PASSWORD";
    scan.secrets.insert(stem.into(), name.into());
    let refs = format!(
        "event.presentation.{field} services/{stem}_signers.rs:15 services/{stem}_board.rs routes/voter_{stem}.rs:1 \
         ovcs/6000x2-8voters-60s/{stem}_bytes_per_ballot \"metric\": \"{stem}_bytes_per_ballot\""
    );
    assert!(scan.found("coverage.md", &refs).is_empty());
    for extra in [
        stem.to_string(),
        format!("password={stem}"),
        format!("postgres://db:{stem}@host"),
        format!("{field}_extra"),
        format!("unrelated_{field}"),
        format!("{stem}_board.rs"),
        format!("{stem}_signers"),
        format!("{stem}_bytes_per_ballots"),
        // A reply clipped inside the field (BatteryElection's import refusal used to be).
        format!("x {}", &field[..field.len() - 3]),
    ] {
        assert_eq!(
            scan.found("coverage.md", &format!("{refs} {extra}")),
            [format!("value of {name}")],
            "{extra}"
        );
    }
    // A different secret and a changed database password retain the full substring check.
    scan.secrets.insert(stem.into(), "ANOTHER_PASSWORD".into());
    assert_eq!(
        scan.found("coverage.md", &refs),
        ["value of ANOTHER_PASSWORD"]
    );
    scan.secrets = Secrets::from([(field.to_string(), name.to_string())]);
    assert_eq!(
        scan.found("coverage.md", &refs),
        [format!("value of {name}")]
    );
}

#[test]
fn a_private_key_block_is_refused() {
    let scan = Scan::new();
    assert_eq!(
        scan.found(
            "coverage.md",
            "-----BEGIN EC PRIVATE KEY-----\nAAAA\n-----END EC PRIVATE KEY-----\n"
        ),
        ["private key"]
    );
    assert_eq!(
        scan.found("coverage.md", "-----BEGIN PRIVATE KEY-----\n"),
        ["private key"]
    );
}

#[test]
fn a_public_key_is_not_refused() {
    let scan = Scan::new();
    assert!(scan
        .found("coverage.md", "-----BEGIN PUBLIC KEY-----\nAAAA\n")
        .is_empty());
}

#[test]
fn the_signing_keys_inside_an_event_export_are_refused() {
    let scan = Scan::new();
    let found = scan.archive(
        "election-event-export.zip",
        &[
            ("export_election_event-e1.json", b"{\"name\": \"Council\"}"),
            (
                "export_protocol_manager_keys-e1.csv",
                b"board,key\nb1,c2VjcmV0\n",
            ),
        ],
    );
    assert_eq!(found.len(), 1);
    assert!(found[0]
        .0
        .ends_with("election-event-export.zip!export_protocol_manager_keys-e1.csv"));
    assert_eq!(
        found[0].1,
        "file named like the bulletin boards' signing keys"
    );
}

#[test]
fn a_token_in_an_archive_member_is_refused_and_named() {
    let scan = Scan::new();
    let token = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ2b3RlciJ9.c2lnbmF0dXJl";
    let content = format!("{{\"header\": \"{token}\"}}");
    let found = scan.archive("export.zip", &[("logs/tasks.json", content.as_bytes())]);
    assert_eq!(
        found.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(),
        ["JSON web token"]
    );
    assert!(found[0].0.ends_with("export.zip!logs/tasks.json"));
}

#[test]
fn an_archive_inside_an_archive_is_read() {
    let scan = Scan::new();
    let mut inner = Vec::new();
    {
        let encoder = flate2::write::GzEncoder::new(&mut inner, flate2::Compression::default());
        let mut archive = tar::Builder::new(encoder);
        let data = b"-----BEGIN PRIVATE KEY-----\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        archive
            .append_data(&mut header, "results/report.txt", &data[..])
            .unwrap();
        archive.into_inner().unwrap().finish().unwrap();
    }
    let found = scan.archive("bundle.zip", &[("tally.tar.gz", &inner)]);
    assert_eq!(
        found.iter().map(|f| f.1.as_str()).collect::<Vec<_>>(),
        ["private key"]
    );
}

#[test]
fn a_database_is_read_as_the_text_it_stores() {
    let scan = Scan::new();
    std::fs::write(
        scan.results.join("tally-results.db"),
        b"SQLite format 3\x00\x00synthetic-admin-value-0003\x00",
    )
    .unwrap();
    assert_eq!(
        scan.found("coverage.md", ""),
        ["value of KEYCLOAK_ADMIN_PASSWORD"]
    );
}

#[test]
fn a_clean_archive_passes() {
    let scan = Scan::new();
    assert!(scan
        .archive(
            "export.zip",
            &[
                ("event.json", b"{\"name\": \"Council\"}"),
                ("voters.csv", b"id\n1\n")
            ]
        )
        .is_empty());
}

#[test]
fn a_clean_report_passes() {
    let scan = Scan::new();
    assert!(scan
        .found(
            "coverage.md",
            "# Configuration battery coverage\n245 OVCS rows\n"
        )
        .is_empty());
}

#[test]
fn tokens_and_configured_secrets_are_refused() {
    let root = repo_root();
    let env = root.join(".devcontainer/.env.development");
    let secrets = configured_secrets(&env).unwrap();
    // A value several variables share is reported under all their names.
    let shared: Vec<(&String, &String)> = secrets
        .iter()
        .filter(|(_, names)| {
            names
                .split(" or ")
                .any(|name| name == "API_KEY_CLIENT_SECRET")
        })
        .collect();
    assert_eq!(shared.len(), 1);
    let (secret, names) = shared[0];
    let mut expected = BTreeSet::new();
    for line in std::fs::read_to_string(&env).unwrap().lines() {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if !value.is_empty()
            && !name.starts_with('#')
            && value.trim().trim_matches(|c| c == '"' || c == '\'') == secret
        {
            expected.insert(name.trim().to_string());
        }
    }
    assert_eq!(
        names
            .split(" or ")
            .map(str::to_string)
            .collect::<BTreeSet<_>>(),
        expected
    );
    let directory = tempfile::tempdir().unwrap();
    let clean = directory.path().join("clean");
    std::fs::create_dir(&clean).unwrap();
    std::fs::write(clean.join("output.xml"), "<msg>Voter 1 signed in.</msg>").unwrap();
    assert!(findings(&clean, &secrets, &BTreeSet::new()).is_empty());
    let token = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ2b3RlciJ9.c2lnbmF0dXJl";
    let opening = r#"{"version":1,"issue_date":"x","config":{},"contests":[],"ballot_hash":"ab"}"#;
    for (name, text) in [
        ("token.xml", token.to_string()),
        ("secret.log", format!("x {secret} y")),
        ("download.json", opening.to_string()),
        ("auditable-ballot.png", String::new()),
        ("choice.xml", r#"{"randomness": "12"}"#.to_string()),
    ] {
        let dirty = directory.path().join(name.split('.').next().unwrap());
        std::fs::create_dir(&dirty).unwrap();
        std::fs::write(dirty.join(name), text).unwrap();
        assert!(
            !findings(&dirty, &secrets, &BTreeSet::new()).is_empty(),
            "{name}"
        );
    }
}

#[test]
fn service_names_equal_to_development_passwords_are_not_findings() {
    let secrets = Secrets::from([("trustee1".to_string(), "TRUSTEE1_PASSWORD".to_string())]);
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    std::fs::write(
        base.join("services.txt"),
        "trustee1 running healthy 0\nb3 exited  1\n",
    )
    .unwrap();
    std::fs::write(
        base.join("down.log"),
        " Container step-robot-x-trustee1-1  Removed\n",
    )
    .unwrap();
    assert!(findings(base, &secrets, &BTreeSet::new()).is_empty());
    std::fs::write(
        base.join("services.txt"),
        "trustee1 running healthy 0\nlogin trustee1\n",
    )
    .unwrap();
    std::fs::write(base.join("step-cli.log"), "password trustee1\n").unwrap();
    let mut found: Vec<(String, String)> = findings(base, &secrets, &BTreeSet::new())
        .into_iter()
        .map(|(place, description)| {
            (
                Path::new(&place)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                description,
            )
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (
                "services.txt".to_string(),
                "value of TRUSTEE1_PASSWORD".to_string()
            ),
            (
                "step-cli.log".to_string(),
                "value of TRUSTEE1_PASSWORD".to_string()
            )
        ]
    );
    redact_diagnostics(base).unwrap();
    assert_eq!(
        std::fs::read_to_string(base.join("services.txt")).unwrap(),
        format!("trustee1 running healthy 0\n{DROPPED}\n")
    );
}

#[test]
fn identifier_and_short_secret_values_are_refused_where_credentials_go() {
    let secrets = Secrets::from([
        ("trustee1".to_string(), "TRUSTEE1_PASSWORD".to_string()),
        (
            "admin".to_string(),
            "ADMIN_PORTAL_TEST_PASSWORD".to_string(),
        ),
    ]);
    let services = service_names(&repo_root().join(".devcontainer"));
    assert!(services.contains("trustee1"));
    let ordinary = concat!(
        "<msg>Trustees: [\"trustee1\", \"trustee2\"] Error! Failed to start the key ceremony</msg>\n",
        "<msg>admin signed in to the admin portal as admin</msg>\n",
        "<msg>Container step-robot-x-trustee1-1 Started</msg>\n",
        "<msg>All 32 rows pass; the admin user passes the check. Passing trustee1 to the ceremony</msg>\n",
        "<msg>{\"type\": \"password\", \"value\": \"\", \"user\": \"trustee1\"}</msg>\n",
    );
    let basic = base64::engine::general_purpose::STANDARD.encode(b"admin:admin");
    let credentials = [
        (
            "key=value",
            "<msg>connecting with password=trustee1</msg>".to_string(),
        ),
        (
            "HTML-escaped JSON",
            "<msg>{&quot;password&quot;: &quot;admin&quot;}</msg>".to_string(),
        ),
        (
            "JSON",
            r#"{"username": "admin", "password": "admin"}"#.to_string(),
        ),
        ("flag", "step-cli --password admin login".to_string()),
        ("key and space", "password trustee1".to_string()),
        (
            "URL user information",
            "postgres://postgres:trustee1@postgres/db".to_string(),
        ),
        ("Authorization", "Authorization: trustee1".to_string()),
        ("Basic credentials", format!("Authorization: Basic {basic}")),
        (
            "Keycloak credential",
            r#"{"credentials": [{"type": "password", "value": "admin", "temporary": false}]}"#
                .to_string(),
        ),
        (
            "Keycloak credential, value first",
            r#"{"value": "trustee1", "temporary": false, "type": "password"}"#.to_string(),
        ),
        (
            "escaped JSON",
            r#"<msg>body: "{\"username\":\"admin\",\"password\":\"admin\"}"</msg>"#.to_string(),
        ),
        (
            "curl -u",
            "curl -sf -u admin:admin http://keycloak:8090/".to_string(),
        ),
        ("pass key", "pass=trustee1".to_string()),
        ("pw key", "pw: admin".to_string()),
        (
            "percent-encoded user information",
            "postgres://postgres:%74rustee1@postgres/db".to_string(),
        ),
    ];
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    std::fs::write(base.join("output.xml"), ordinary).unwrap();
    assert!(findings(base, &secrets, &services).is_empty());
    for (description, text) in credentials {
        std::fs::write(base.join("output.xml"), format!("{ordinary}{text}")).unwrap();
        let found: Vec<String> = findings(base, &secrets, &services)
            .into_iter()
            .map(|(_, d)| d)
            .collect();
        assert_eq!(found.len(), 1, "{description}: {found:?}");
        assert!(
            found[0].contains("where a credential goes"),
            "{description}"
        );
    }
    std::fs::write(
        base.join("output.xml"),
        "password=Trustee1 and password=trustee10",
    )
    .unwrap();
    assert!(findings(base, &secrets, &services).is_empty());
}

#[test]
fn a_long_secret_is_still_refused_anywhere() {
    let root = repo_root();
    let secrets = configured_secrets(&root.join(".devcontainer/.env.development")).unwrap();
    let services = service_names(&root.join(".devcontainer"));
    let anywhere = split_secrets(&secrets, &services);
    assert!(!anywhere.values().any(|name| name == "TRUSTEE1_PASSWORD"));
    let (value, name) = anywhere.iter().next().unwrap();
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("report.md"),
        format!("row {value} row"),
    )
    .unwrap();
    let found: Vec<String> = findings(directory.path(), &secrets, &services)
        .into_iter()
        .map(|(_, d)| d)
        .collect();
    assert_eq!(found, [format!("value of {name}")]);
}

#[test]
fn a_second_curl_user_after_a_first_credential_is_found() {
    // finditer resumes where a match ended, so a credential right after another is still read.
    let secrets = Secrets::from([
        ("abcd".to_string(), "FIRST_PASSWORD".to_string()),
        ("wxyz".to_string(), "SECOND_PASSWORD".to_string()),
    ]);
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("cli.log"), "curl -u a:abcd -u b:wxyz").unwrap();
    let found: Vec<String> = findings(directory.path(), &secrets, &BTreeSet::new())
        .into_iter()
        .map(|(_, d)| d)
        .collect();
    assert_eq!(
        found,
        [
            "value of FIRST_PASSWORD where a credential goes",
            "value of SECOND_PASSWORD where a credential goes"
        ]
    );
}

// Failing closed: whatever the scanner cannot inspect is refused, never passed as clean.

const TOKEN: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ2b3RlciJ9.c2lnbmF0dXJl";

fn zip_of(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut archive = zip::ZipWriter::new(&mut buffer);
        for (member, content) in members {
            archive
                .start_file(
                    *member,
                    zip::write::SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Stored),
                )
                .unwrap();
            archive.write_all(content).unwrap();
        }
        archive.finish().unwrap();
    }
    buffer.into_inner()
}

fn gzip_of(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

impl Scan {
    /// The findings after writing these bytes under `name`.
    fn bytes(&self, name: &str, data: &[u8]) -> Vec<Finding> {
        let path = self.results.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
        findings(&self.results, &self.secrets, &BTreeSet::new())
    }
}

fn descriptions(found: &[Finding]) -> Vec<&str> {
    found.iter().map(|(_, what)| what.as_str()).collect()
}

fn unreadable_parts(found: &[Finding]) -> Vec<&Finding> {
    found
        .iter()
        .filter(|(_, what)| what.starts_with(UNREADABLE))
        .collect()
}

#[test]
fn a_file_the_scanner_cannot_read_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let scan = Scan::new();
    let path = scan.results.join("output.xml");
    std::fs::write(&path, format!("<msg>{TOKEN}</msg>")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read(&path).is_ok(); // root reads it anyway
    let found = findings(&scan.results, &scan.secrets, &BTreeSet::new());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    if !readable {
        assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
        assert!(found[0].0.ends_with("output.xml"));
    }
}

#[test]
fn a_directory_the_scanner_cannot_list_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let scan = Scan::new();
    let hidden = scan.results.join("robot");
    std::fs::create_dir(&hidden).unwrap();
    std::fs::write(hidden.join("output.xml"), TOKEN).unwrap();
    std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000)).unwrap();
    let listable = std::fs::read_dir(&hidden).is_ok();
    let found = findings(&scan.results, &scan.secrets, &BTreeSet::new());
    std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !listable {
        assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
        assert!(found[0].0.ends_with("robot"));
    }
}

#[test]
fn a_dangling_link_is_refused() {
    let scan = Scan::new();
    std::os::unix::fs::symlink(scan.results.join("absent"), scan.results.join("link.txt")).unwrap();
    let found = findings(&scan.results, &scan.secrets, &BTreeSet::new());
    assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
}

#[test]
fn a_missing_directory_fails_the_scan() {
    let scan = Scan::new();
    let missing = scan.results.join("absent").display().to_string();
    assert!(run(&[missing]).is_err());
    assert!(!findings(
        &scan.results.join("absent"),
        &scan.secrets,
        &BTreeSet::new()
    )
    .is_empty());
}

#[test]
fn options_are_read_in_any_order_and_unknown_ones_fail() {
    let strings = |args: &[&str]| args.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        arguments_of(&strings(&["out", "--redact-diagnostics"])),
        Ok((true, vec!["out"]))
    );
    assert_eq!(
        arguments_of(&strings(&["--redact-diagnostics", "a", "b"])),
        Ok((true, vec!["a", "b"]))
    );
    assert_eq!(arguments_of(&strings(&["a"])), Ok((false, vec!["a"])));
    assert_eq!(
        arguments_of(&strings(&["--", "--redact-diagnostics"])),
        Ok((false, vec!["--redact-diagnostics"]))
    );
    assert!(arguments_of(&strings(&["out", "--redact"])).is_err());
    assert!(arguments_of(&strings(&["--redact-diagnostics"])).is_err());
    assert_eq!(run(&strings(&["out", "--bogus"])).unwrap(), 2);
}

#[test]
fn every_file_is_read_whatever_its_name() {
    let scan = Scan::new();
    assert_eq!(
        descriptions(&scan.bytes("keys/board.pem", b"-----BEGIN PRIVATE KEY-----\nAAAA\n")),
        ["private key"]
    );
    std::fs::remove_dir_all(scan.results.join("keys")).unwrap();
    assert_eq!(
        descriptions(&scan.bytes("token", TOKEN.as_bytes())),
        ["JSON web token"]
    );
    std::fs::remove_file(scan.results.join("token")).unwrap();
    assert_eq!(
        descriptions(&scan.bytes(
            "results.sqlite3",
            b"SQLite format 3\x00\x01\x02synthetic-admin-value-0003\x00"
        )),
        ["value of KEYCLOAK_ADMIN_PASSWORD"]
    );
    std::fs::remove_file(scan.results.join("results.sqlite3")).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend_from_slice(b"tEXtComment\x00Bearer abcdefghijklmnopqrstuvwxyz0123");
    assert_eq!(
        descriptions(&scan.bytes("shot.png", &png)),
        ["bearer authorization"]
    );
}

#[test]
fn binary_files_without_secrets_pass() {
    let scan = Scan::new();
    // Deterministic noise, as compressed screenshots and databases look.
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let noise: Vec<u8> = (0..200_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect();
    for name in ["shot.png", "results.sqlite3", "blob", "report.pdf"] {
        assert!(scan.bytes(name, &noise).is_empty(), "{name}");
    }
}

#[test]
fn a_secret_in_a_compressed_pdf_stream_is_refused() {
    let scan = Scan::new();
    let mut compressed =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    compressed
        .write_all(b"BT /F1 12 Tf (password: synthetic-admin-value-0003) Tj ET")
        .unwrap();
    let stream = compressed.finish().unwrap();
    let mut pdf = b"%PDF-1.7\n1 0 obj\n<< /Length 0 /Filter /FlateDecode >>\nstream\r\n".to_vec();
    pdf.extend_from_slice(&stream);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    assert_eq!(
        descriptions(&scan.bytes("results-report.pdf", &pdf)),
        ["value of KEYCLOAK_ADMIN_PASSWORD"]
    );
}

#[test]
fn a_spreadsheet_is_read_as_the_archive_it_is() {
    let scan = Scan::new();
    let xlsx = zip_of(&[("xl/sharedStrings.xml", format!("<t>{TOKEN}</t>").as_bytes())]);
    let found = scan.bytes("tally-results.xlsx", &xlsx);
    assert_eq!(descriptions(&found), ["JSON web token"]);
    assert!(found[0]
        .0
        .ends_with("tally-results.xlsx!xl/sharedStrings.xml"));
}

#[test]
fn a_plain_gzip_file_is_read() {
    let scan = Scan::new();
    let found = scan.bytes("step-cli.log.gz", &gzip_of(TOKEN.as_bytes()));
    assert_eq!(descriptions(&found), ["JSON web token"]);
    assert!(
        found[0].0.ends_with("step-cli.log.gz!step-cli.log"),
        "{found:?}"
    );
    std::fs::remove_file(scan.results.join("step-cli.log.gz")).unwrap();
    assert!(scan
        .bytes("clean.log.gz", &gzip_of(b"all good\n"))
        .is_empty());
}

#[test]
fn an_archive_the_scanner_cannot_parse_is_refused() {
    let scan = Scan::new();
    for (name, data) in [
        ("export.zip", &b"not a zip at all"[..]),
        ("results.tar", &[b'x'; 1024][..]),
        ("results.tar.gz", &b"\x1f\x8b\x08\x00broken"[..]),
        ("logs.gz", &b"not gzip"[..]),
    ] {
        let found = scan.bytes(name, data);
        assert_eq!(unreadable_parts(&found).len(), 1, "{name}: {found:?}");
        assert!(found[0].0.ends_with(name), "{found:?}");
        std::fs::remove_file(scan.results.join(name)).unwrap();
    }
    // A zip whose member fails its checksum when read.
    let mut damaged = zip_of(&[("event.json", b"{\"name\": \"Council\"}")]);
    let at = damaged
        .windows(7)
        .position(|window| window == b"Council")
        .unwrap();
    damaged[at] = b'K';
    let found = scan.bytes("export.zip", &damaged);
    assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
    assert!(found[0].0.ends_with("export.zip!event.json"), "{found:?}");
}

#[test]
fn an_archive_nested_beyond_the_limit_is_refused() {
    let scan = Scan::new();
    let mut nested = zip_of(&[("deepest.json", TOKEN.as_bytes())]);
    for level in 0..ARCHIVE_DEPTH {
        nested = zip_of(&[(&format!("level{level}.zip"), &nested)]);
    }
    let found = scan.bytes("bundle.zip", &nested);
    assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
    assert!(found[0].1.contains("nested more than 3 deep"), "{found:?}");
    // One level less is read through to the token.
    std::fs::remove_file(scan.results.join("bundle.zip")).unwrap();
    let mut nested = zip_of(&[("deepest.json", TOKEN.as_bytes())]);
    for level in 0..ARCHIVE_DEPTH - 1 {
        nested = zip_of(&[(&format!("level{level}.zip"), &nested)]);
    }
    assert_eq!(
        descriptions(&scan.bytes("bundle.zip", &nested)),
        ["JSON web token"]
    );
}

#[test]
fn a_member_over_the_size_limit_is_refused() {
    let scan = Scan::new();
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut archive = zip::ZipWriter::new(&mut buffer);
        archive
            .start_file(
                "huge.bin",
                zip::write::SimpleFileOptions::default().large_file(true),
            )
            .unwrap();
        let chunk = vec![0u8; 1024 * 1024];
        for _ in 0..=MEMBER_LIMIT / (1024 * 1024) {
            archive.write_all(&chunk).unwrap();
        }
        archive.finish().unwrap();
    }
    let found = scan.bytes("export.zip", &buffer.into_inner());
    assert_eq!(unreadable_parts(&found).len(), 1, "{found:?}");
    assert!(found[0].0.ends_with("export.zip!huge.bin"));
    assert!(found[0].1.contains("larger than 64 MiB"), "{found:?}");
}

// Compressed data, other encodings and the bytes around an archive's members.

const SECRET_LINE: &str = "client_secret=synthetic-admin-value-0003";
const SECRET_FOUND: &str = "value of KEYCLOAK_ADMIN_PASSWORD";

fn zlib_of(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn tar_of(name: &str, data: &[u8]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append_data(&mut header, name, data).unwrap();
    archive.into_inner().unwrap()
}

#[test]
fn a_raw_zlib_stream_is_read() {
    let scan = Scan::new();
    // Long enough to compress: a short stream is stored, its bytes as they are.
    let log = format!("{}{SECRET_LINE}\n", "request sent\n".repeat(50));
    let compressed = zlib_of(log.as_bytes());
    assert!(!String::from_utf8_lossy(&compressed).contains(SECRET_LINE));
    let found = scan.bytes("trace.bin", &compressed);
    assert_eq!(descriptions(&found), [SECRET_FOUND], "{found:?}");
    std::fs::remove_file(scan.results.join("trace.bin")).unwrap();
    assert!(scan.bytes("clean.zz", &zlib_of(b"all good\n")).is_empty());
    std::fs::remove_file(scan.results.join("clean.zz")).unwrap();
    // A zlib header over data that does not inflate is binary data, read as bytes.
    let mut noise = b"\x78\x9c".to_vec();
    noise.extend_from_slice(&[0xff; 64]);
    assert!(scan.bytes("shot.bin", &noise).is_empty());
}

#[test]
fn a_compressed_stream_the_scanner_cannot_open_is_refused() {
    let scan = Scan::new();
    for (name, data) in [
        ("log.xz", &b"\xfd7zXZ\x00\x00\x04\xe6\xd6\xb4\x46"[..]),
        ("log.bin", &b"\xfd7zXZ\x00\x00\x04\xe6\xd6\xb4\x46"[..]),
        ("log.bz2", &b"BZh91AY&SY\x00\x01"[..]),
        ("bzip", &b"BZh91AY&SY\x00\x01"[..]),
        ("log.zst", &b"\x28\xb5\x2f\xfd\x04\x00"[..]),
        ("zstd", &b"\x28\xb5\x2f\xfd\x04\x00"[..]),
        ("log.lzma", &b"\x5d\x00\x00\x80\x00\xff\xff"[..]),
        ("lzma", &b"\x5d\x00\x00\x80\x00\xff\xff"[..]),
        ("bundle.7z", &b"7z\xbc\xaf\x27\x1c\x00\x04"[..]),
        ("log.xz", &b"plain text named like xz"[..]),
    ] {
        let found = scan.bytes(name, data);
        assert_eq!(unreadable_parts(&found).len(), 1, "{name}: {found:?}");
        assert!(found[0].0.ends_with(name), "{found:?}");
        std::fs::remove_file(scan.results.join(name)).unwrap();
    }
    // Text that only starts with the letters of a bzip2 header is text.
    assert!(scan.bytes("notes.txt", b"BZh is a prefix").is_empty());
}

fn utf16(text: &str, little_endian: bool, bom: bool) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    if bom {
        units.insert(0, 0xfeff);
    }
    units
        .into_iter()
        .flat_map(|unit| {
            if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            }
        })
        .collect()
}

#[test]
fn a_secret_saved_as_utf16_is_refused() {
    let scan = Scan::new();
    for little_endian in [true, false] {
        for bom in [true, false] {
            let label = format!("little endian {little_endian}, mark {bom}");
            let found = scan.bytes("settings.txt", &utf16(SECRET_LINE, little_endian, bom));
            assert_eq!(descriptions(&found), [SECRET_FOUND], "{label}");
            let mut embedded = b"\x89PNG\r\n\x1a\n\x00\x00".to_vec();
            embedded.extend(utf16(&format!("token {TOKEN}"), little_endian, false));
            embedded.extend_from_slice(b"\x00\x01\x02");
            let found = scan.bytes("settings.txt", &embedded);
            assert_eq!(descriptions(&found), ["JSON web token"], "{label}");
        }
    }
    assert!(scan
        .bytes("settings.txt", &utf16("all good", true, true))
        .is_empty());
}

#[test]
fn the_bytes_around_an_archives_members_are_read() {
    let scan = Scan::new();
    // A zip comment.
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut archive = zip::ZipWriter::new(&mut buffer);
        archive
            .start_file("event.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(b"{\"name\": \"Council\"}").unwrap();
        archive.set_comment(format!("uploaded with {TOKEN}"));
        archive.finish().unwrap();
    }
    let found = scan.bytes("export.zip", &buffer.into_inner());
    assert_eq!(descriptions(&found), ["JSON web token"], "{found:?}");
    assert!(found[0].0.ends_with("export.zip"), "{found:?}");
    std::fs::remove_file(scan.results.join("export.zip")).unwrap();
    // Data after a tar's end blocks.
    let mut tar = tar_of("report.txt", b"all good\n");
    tar.extend_from_slice(SECRET_LINE.as_bytes());
    let found = scan.bytes("results.tar", &tar);
    assert_eq!(descriptions(&found), [SECRET_FOUND], "{found:?}");
    assert!(found[0].0.ends_with("results.tar"), "{found:?}");
    std::fs::remove_file(scan.results.join("results.tar")).unwrap();
    // A tar that starts with zero blocks, which end the archive for a reader.
    let mut hidden = vec![0u8; 1024];
    hidden.extend(tar_of("report.txt", SECRET_LINE.as_bytes()));
    let found = scan.bytes("results.tar", &hidden);
    assert_eq!(descriptions(&found), [SECRET_FOUND], "{found:?}");
    std::fs::remove_file(scan.results.join("results.tar")).unwrap();
    // A member's finding is not repeated for the archive that stores it uncompressed.
    let found = scan.bytes(
        "stored.zip",
        &zip_of(&[("logs.txt", SECRET_LINE.as_bytes())]),
    );
    assert_eq!(descriptions(&found), [SECRET_FOUND], "{found:?}");
    assert!(found[0].0.ends_with("stored.zip!logs.txt"), "{found:?}");
}

#[test]
fn base64_encoded_credentials_are_refused() {
    let scan = Scan::new();
    let engine = base64::engine::general_purpose::STANDARD;
    for (label, text) in [
        ("line", engine.encode(SECRET_LINE)),
        ("value", engine.encode("synthetic-admin-value-0003")),
        (
            "value in JSON",
            format!(
                "{{\"blob\": \"{}\"}}",
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .encode("{\"password\": \"synthetic-admin-value-0003\"}")
            ),
        ),
    ] {
        let found = scan.bytes("output.xml", text.as_bytes());
        assert_eq!(descriptions(&found), [SECRET_FOUND], "{label}: {text}");
    }
    let found = scan.bytes("output.xml", engine.encode(TOKEN).as_bytes());
    assert_eq!(descriptions(&found), ["JSON web token"]);
    assert!(scan
        .bytes(
            "output.xml",
            engine.encode("all good, nothing to see").as_bytes()
        )
        .is_empty());
}

#[test]
fn ballot_and_token_keys_are_found_in_escaped_json_and_python_reprs() {
    let scan = Scan::new();
    for (text, expected) in [
        (
            r#"body: "{\"randomness\": \"12\"}""#,
            "ballot encryption randomness",
        ),
        ("{'randomness': '12'}", "ballot encryption randomness"),
        (r#"body: "{\"access_token\": \"x\"}""#, "token response"),
        ("{'refresh_token': 'x'}", "token response"),
        (
            r#"{\"issue_date\":\"x\",\"config\":{},\"ballot_hash\":\"ab\"}"#,
            "auditable ballot",
        ),
        (
            "{'issue_date': 'x', 'config': {}, 'ballot_hash': 'ab'}",
            "auditable ballot",
        ),
    ] {
        assert_eq!(
            descriptions(&scan.bytes("output.xml", text.as_bytes())),
            [expected],
            "{text}"
        );
    }
}

#[test]
fn a_pgp_private_key_block_is_refused() {
    let scan = Scan::new();
    assert_eq!(
        scan.found(
            "coverage.md",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nlQOYBF\n"
        ),
        ["private key"]
    );
    assert!(scan
        .found("coverage.md", "-----BEGIN PGP PUBLIC KEY BLOCK-----\n")
        .is_empty());
}

fn secrets_of(env: &str) -> Secrets {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("env");
    std::fs::write(&path, env).unwrap();
    configured_secrets(&path).unwrap()
}

#[test]
fn pass_variables_are_configured_secrets() {
    let secrets = secrets_of(concat!(
        "RABBITMQ_DEFAULT_PASS=synthetic-rabbit-0004\n",
        "PASS=synthetic-pass-0005\n",
        "MONITORING_VOTER_FULL_PASS_SECONDS=1200\n",
        "SMTP_PASSWD=synthetic-passwd-0006\n",
    ));
    assert_eq!(
        secrets.get("synthetic-rabbit-0004").map(String::as_str),
        Some("RABBITMQ_DEFAULT_PASS")
    );
    assert!(secrets.contains_key("synthetic-pass-0005"));
    assert!(secrets.contains_key("synthetic-passwd-0006"));
    assert!(!secrets.contains_key("1200"));
}

#[test]
fn references_and_settings_named_like_secrets_are_not_configured_secrets() {
    let secrets = secrets_of(concat!(
        "KC_DB_PASSWORD=synthetic-db-value-0007\n",
        "KEYCLOAK_DB__PASSWORD=${KC_DB_PASSWORD}\n",
        "HASURA_PG_DATABASE_URL=\"postgres://${USER}:${KC_DB_PASSWORD}@db:5432/x\"\n",
        "OTHER_PASSWORD=$KC_DB_PASSWORD\n",
        "SECRETS_BACKEND=EnvVarMasterSecret\n",
        "TOKEN_TYPE=OpaqueReference\n",
        "LITERAL_PASSWORD='synthetic$dollar-0008'\n",
        "ESCAPED_PASSWORD=synthetic$$dollar-0009\n",
    ));
    let values: Vec<&str> = secrets.keys().map(String::as_str).collect();
    assert_eq!(
        values,
        [
            "synthetic-db-value-0007",
            "synthetic$dollar-0008",
            "synthetic$$dollar-0009"
        ]
    );
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("compose.log"),
        "password: ${KC_DB_PASSWORD} backend EnvVarMasterSecret",
    )
    .unwrap();
    assert!(findings(directory.path(), &secrets, &BTreeSet::new()).is_empty());
}

#[test]
fn diagnostics_behind_a_symbolic_link_are_not_rewritten() {
    let directory = tempfile::tempdir().unwrap();
    let results = directory.path().join("results");
    std::fs::create_dir(&results).unwrap();
    let outside = directory.path().join("outside.txt");
    std::fs::write(&outside, "kept as it is\n").unwrap();
    std::os::unix::fs::symlink(&outside, results.join("services.txt")).unwrap();
    assert!(redact_diagnostics(&results).is_err());
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "kept as it is\n"
    );
}
