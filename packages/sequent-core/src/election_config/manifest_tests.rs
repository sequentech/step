// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tests for [`super`].

use super::*;

fn artifact(name: &str, bytes: &[u8]) -> Artifact {
    Artifact {
        name: name.to_string(),
        bytes: bytes.to_vec(),
    }
}

fn delivery_members() -> Vec<Artifact> {
    let nested = zip(&[
        artifact("export_election_event-1.json", b"{}\n"),
        artifact("export_areas-1.csv", b"id,name\n"),
    ])
    .unwrap();
    vec![
        artifact("official_election_setup.zip", &nested),
        artifact("blueprint.json", b"{\"version\":4}"),
    ]
}

fn content() -> Content {
    Content {
        files: file_entries(&delivery_members()).unwrap(),
        ballot_design_digest_algorithm: Default::default(),
        ballot_designs: vec![BallotDesign {
            area: "North".to_string(),
            election: "officers".to_string(),
            version: 1,
            sha256: "ab".repeat(32),
        }],
        reports: vec![ReportSetting {
            report_type: "ELECTORAL_RESULTS".to_string(),
            formats: vec![ReportFormat::Pdf, ReportFormat::Xml],
            copies: 7,
            template: Some("comelec-er".to_string()),
            template_sha256: Some("cd".repeat(32)),
            election: None,
        }],
        companion_events: Vec::new(),
    }
}

fn manifest() -> Manifest {
    let content = content();
    Manifest {
        format: ManifestFormat::V1,
        configuration: ConfigurationRevision {
            external_id: "ov-2028".to_string(),
            name: "Overseas Voting 2028".to_string(),
            revision: 8,
            previous: Some(PreviousRevision {
                revision: 7,
                manifest_sha256: "ef".repeat(32),
            }),
        },
        content_sha256: content.sha256().unwrap(),
        content,
        approvals: Vec::new(),
        produced: Produced {
            at: "2027-01-10T08:00:00Z".to_string(),
            custodian: "Key Custodian".to_string(),
            key_label: "configuration-signing-2027".to_string(),
            producer: BTreeMap::from([(
                "sequent-core".to_string(),
                "test".to_string(),
            )]),
        },
        revocation_lists: Vec::new(),
        signing: None,
    }
}

#[test]
fn every_member_is_listed_with_its_size_and_digest() {
    let entries = file_entries(&delivery_members()).unwrap();
    let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, vec!["blueprint.json", "official_election_setup.zip"]);
    assert_eq!(entries[0].size, 13);
    assert_eq!(entries[0].sha256, sha256_hex(b"{\"version\":4}"));
    assert!(entries[0].members.is_empty());
}

#[test]
fn a_nested_zip_lists_its_own_members() {
    let entries = file_entries(&delivery_members()).unwrap();
    let nested: Vec<(&str, u64)> = entries[1]
        .members
        .iter()
        .map(|e| (e.path.as_str(), e.size))
        .collect();
    assert_eq!(
        nested,
        vec![
            ("export_areas-1.csv", 8),
            ("export_election_event-1.json", 3)
        ]
    );
    assert_eq!(entries[1].members[1].sha256, sha256_hex(b"{}\n"));
}

#[test]
fn a_zip_that_names_a_file_twice_is_refused() {
    // The zip writer won't write a name twice, so rename the second member
    // in place: same length, in both its local header and the directory.
    let mut twice =
        zip(&[artifact("a.csv", b"1"), artifact("b.csv", b"2")]).unwrap();
    let mut at = 0;
    while let Some(found) = twice[at..].windows(5).position(|w| w == b"b.csv") {
        twice[at + found] = b'a';
        at += found + 5;
    }
    let problem = read_zip(&twice, "package").unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("package.duplicate-member"));
}

#[test]
fn a_member_that_is_not_a_zip_but_is_named_one_is_refused() {
    let problem =
        file_entries(&[artifact("broken.zip", b"not a zip")]).unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("package.unreadable-zip"));
    assert_eq!(problem.code, Code::Unreadable);
}

#[test]
fn the_content_digest_is_stable_and_follows_every_field() {
    assert_eq!(content().sha256().unwrap(), content().sha256().unwrap());

    let mut copies = content();
    copies.reports[0].copies = 6;
    assert_ne!(content().sha256().unwrap(), copies.sha256().unwrap());

    let mut design = content();
    design.ballot_designs[0].version = 2;
    assert_ne!(content().sha256().unwrap(), design.sha256().unwrap());

    let mut file = content();
    file.files[0].sha256 = "00".repeat(32);
    assert_ne!(content().sha256().unwrap(), file.sha256().unwrap());
}

#[test]
fn the_approval_payload_is_canonical_json() {
    assert_eq!(
        approval_payload("ov-2028", 8, "abc").unwrap(),
        r#"{"content_sha256":"abc","external_id":"ov-2028","format":"sequent.configuration-approval/1","revision":8}"#
    );
}

#[test]
fn the_approval_code_is_the_payloads_first_forty_bits() {
    let payload = approval_payload("ov-2028", 8, "abc").unwrap();
    let code = approval_code(&payload);
    assert_eq!(code.len(), 9);
    assert_eq!(&code[4..5], "-");
    assert!(code
        .chars()
        .filter(|c| *c != '-')
        .all(|c| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c)));

    let digest = Sha256::digest(payload.as_bytes());
    let mut leading = [0u8; 5];
    leading.copy_from_slice(&digest[..5]);
    assert_eq!(code, crockford_code(leading));
    assert_ne!(
        code,
        approval_code(&approval_payload("ov-2028", 9, "abc").unwrap())
    );
}

#[test]
fn the_manifest_is_written_once_with_a_trailing_newline() {
    let bytes = manifest().to_bytes().unwrap();
    assert_eq!(bytes.last(), Some(&b'\n'));
    let back: Manifest = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back, manifest());
    assert_eq!(
        declared_format(&bytes).as_deref(),
        Some("sequent.configuration-manifest/1")
    );
}

#[test]
fn an_unknown_format_is_not_read_as_this_one() {
    let mut value = serde_json::to_value(manifest()).unwrap();
    // Format 2 exists now; /3 is one this version never heard of.
    value["format"] = json!("sequent.configuration-manifest/3");
    let bytes = serde_json::to_vec(&value).unwrap();
    assert!(serde_json::from_slice::<Manifest>(&bytes).is_err());
    assert_eq!(
        declared_format(&bytes).as_deref(),
        Some("sequent.configuration-manifest/3")
    );
}

#[test]
fn a_format_1_manifest_is_written_exactly_as_before() {
    // No format-2 field appears in a format-1 manifest's bytes.
    let bytes = String::from_utf8(manifest().to_bytes().unwrap()).unwrap();
    assert!(!bytes.contains("\"signing\""));
    assert!(!bytes.contains("\"signer_id\""));
    assert!(bytes.contains("\"format\": \"sequent.configuration-manifest/1\""));
}

#[test]
fn a_package_opens_into_its_members_and_its_signature() {
    let manifest = manifest().to_bytes().unwrap();
    let signed = package(
        "ov-2028-r8.zip",
        &delivery_members(),
        &manifest,
        b"signature",
        "-----BEGIN CERTIFICATE-----\n",
    )
    .unwrap();
    assert_eq!(signed.name, "ov-2028-r8.zip");

    let opened = open_package(&signed.bytes).unwrap();
    assert_eq!(opened.members, delivery_members());
    assert_eq!(opened.manifest.as_deref(), Some(manifest.as_slice()));
    assert_eq!(opened.signature.as_deref(), Some(&b"signature"[..]));
    assert!(opened.is_signed());
}

#[test]
fn a_plain_delivery_opens_unsigned() {
    let delivery = zip(&delivery_members()).unwrap();
    let opened = open_package(&delivery).unwrap();
    assert!(!opened.is_signed());
    assert_eq!(opened.members, delivery_members());
}

fn limits() -> ArchiveLimits {
    ArchiveLimits {
        members: 8,
        member_bytes: 64,
        total_bytes: 4096,
        nesting_depth: 2,
    }
}

fn read_within(
    bytes: &[u8],
    limits: ArchiveLimits,
) -> Result<Vec<Artifact>, Problem> {
    read_members(bytes, "package", &mut Budget::new(limits), |_| true)
}

fn refusal<T: std::fmt::Debug>(result: Result<T, Problem>) -> String {
    result.unwrap_err().id.unwrap_or_default()
}

#[test]
fn a_zip_with_more_members_than_allowed_is_refused() {
    let three = zip(&[
        artifact("a.csv", b"1"),
        artifact("b.csv", b"2"),
        artifact("c.csv", b"3"),
    ])
    .unwrap();
    assert_eq!(read_within(&three, limits()).unwrap().len(), 3);
    assert_eq!(
        refusal(read_within(
            &three,
            ArchiveLimits {
                members: 2,
                ..limits()
            }
        )),
        "package.too-many-members"
    );
}

#[test]
fn a_member_larger_than_allowed_is_refused() {
    let fits = zip(&[artifact("a.csv", &[b'a'; 64])]).unwrap();
    assert_eq!(read_within(&fits, limits()).unwrap()[0].bytes.len(), 64);

    let over = zip(&[artifact("a.csv", &[b'a'; 65])]).unwrap();
    let problem = read_within(&over, limits()).unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("package.member-too-large"));
    assert_eq!(problem.details["file"], "a.csv");
    assert_eq!(problem.details["limit"], "64");
}

/// A zip of one 100,000-byte member whose directory entry says it holds one.
fn understated_in_the_directory() -> Vec<u8> {
    let mut lying = zip(&[artifact("a.csv", &[b'a'; 100_000])]).unwrap();
    let directory = lying
        .windows(CENTRAL_DIRECTORY_HEADER.len())
        .rposition(|window| window == CENTRAL_DIRECTORY_HEADER)
        .unwrap();
    lying[directory + 24..directory + 28].copy_from_slice(&1u32.to_le_bytes());
    lying
}

#[test]
fn a_member_that_understates_its_size_is_stopped_while_it_is_read() {
    // The zip library refuses such a member before the budget has to, so the
    // budget is given one directly.
    let contents = [b'a'; 100_000];
    let mut member = contents.as_slice();
    let read = Budget::new(limits()).read(&mut member, 1, "a.csv", "package");

    assert_eq!(refusal(read), "package.member-too-large");
    // It stopped one byte past the 64 allowed.
    assert_eq!(member.len(), 100_000 - 65);
}

#[test]
fn a_member_larger_than_its_headers_say_is_refused() {
    let mut lying = understated_in_the_directory();
    // The same lie in the member's own header, the first one in the zip.
    lying[22..26].copy_from_slice(&1u32.to_le_bytes());

    assert_eq!(
        refusal(read_within(&lying, limits())),
        "package.unreadable-zip"
    );
}

#[test]
fn a_member_whose_headers_disagree_about_its_size_is_refused() {
    assert_eq!(
        refusal(read_within(&understated_in_the_directory(), limits())),
        "package.unreadable-zip"
    );
}

#[test]
fn members_larger_together_than_allowed_are_refused() {
    let two = zip(&[
        artifact("a.csv", &[b'a'; 40]),
        artifact("b.csv", &[b'b'; 40]),
    ])
    .unwrap();
    assert_eq!(read_within(&two, limits()).unwrap().len(), 2);
    assert_eq!(
        refusal(read_within(
            &two,
            ArchiveLimits {
                total_bytes: 79,
                ..limits()
            }
        )),
        "package.too-large"
    );
}

#[test]
fn a_nested_zips_members_count_against_the_packages_limits() {
    let inner = zip(&[
        artifact("a.csv", &[b'a'; 40]),
        artifact("b.csv", &[b'b'; 40]),
    ])
    .unwrap();
    let outer = zip(&[artifact("inner.zip", &inner)]).unwrap();
    let roomy = ArchiveLimits {
        member_bytes: 1024,
        ..limits()
    };
    let held = inner.len() as u64 + 80;

    let whole = expand(
        &outer,
        "package",
        ArchiveLimits {
            total_bytes: held,
            members: 3,
            ..roomy
        },
    )
    .unwrap();
    assert_eq!(whole.files[0].members.len(), 2);

    assert_eq!(
        refusal(expand(
            &outer,
            "package",
            ArchiveLimits {
                total_bytes: held - 1,
                ..roomy
            }
        )),
        "package.too-large"
    );
    assert_eq!(
        refusal(expand(
            &outer,
            "package",
            ArchiveLimits {
                members: 2,
                ..roomy
            }
        )),
        "package.too-many-members"
    );
}

#[test]
fn a_zip_nested_deeper_than_allowed_is_refused() {
    let leaf = zip(&[artifact("leaf.csv", b"1")]).unwrap();
    let middle = zip(&[artifact("inner.zip", &leaf)]).unwrap();
    let outer = zip(&[artifact("inner.zip", &middle)]).unwrap();
    let roomy = ArchiveLimits {
        member_bytes: 1024,
        ..limits()
    };

    assert!(expand(&outer, "package", roomy).is_ok());
    assert_eq!(
        refusal(expand(
            &outer,
            "package",
            ArchiveLimits {
                nesting_depth: 1,
                ..roomy
            }
        )),
        "package.nested-too-deep"
    );
}

#[test]
fn the_signature_members_are_read_without_the_delivery() {
    let manifest = manifest().to_bytes().unwrap();
    let mut delivery = delivery_members();
    delivery.push(artifact("voters.csv", &vec![b'v'; 1_000_000]));
    let signed =
        package("p.zip", &delivery, &manifest, b"signature", "chain").unwrap();

    // A budget the delivery doesn't fit in.
    let mut budget = Budget::new(ArchiveLimits {
        member_bytes: manifest.len() as u64,
        total_bytes: manifest.len() as u64 + 64,
        ..limits()
    });
    let names: Vec<String> = read_members(
        &signed.bytes,
        "package",
        &mut budget,
        is_signature_member,
    )
    .unwrap()
    .into_iter()
    .map(|member| member.name)
    .collect();
    assert_eq!(names, vec![MANIFEST_MEMBER, SIGNATURE_MEMBER, CHAIN_MEMBER]);

    let found = signature_members(&signed.bytes).unwrap();
    assert_eq!(found.manifest.as_deref(), Some(manifest.as_slice()));
    assert_eq!(found.signature.as_deref(), Some(&b"signature"[..]));
    assert_eq!(found.chain.as_deref(), Some(&b"chain"[..]));
    assert!(found.missing().is_empty());

    let rest = payload(&signed.bytes).unwrap();
    assert_eq!(rest.members, delivery);
    assert_eq!(rest.files, file_entries(&delivery).unwrap());
}

#[test]
fn a_signature_member_larger_than_allowed_is_refused() {
    let oversized = vec![b' '; MAX_SIGNATURE_MEMBER_BYTES as usize + 1];
    let signed =
        package("p.zip", &delivery_members(), &oversized, b"s", "c").unwrap();
    assert_eq!(
        refusal(signature_members(&signed.bytes)),
        "package.member-too-large"
    );
}

#[test]
fn a_file_is_known_to_be_signed_by_its_directory() {
    let signed =
        package("p.zip", &delivery_members(), b"{}", b"s", "c").unwrap();
    assert!(has_signature_members(&signed.bytes));
    assert!(!has_signature_members(&zip(&delivery_members()).unwrap()));
    assert!(!has_signature_members(b"not a zip"));

    let plain = signature_members(&zip(&delivery_members()).unwrap()).unwrap();
    assert_eq!(
        plain.missing(),
        vec![MANIFEST_MEMBER, SIGNATURE_MEMBER, CHAIN_MEMBER]
    );
}

#[test]
fn a_report_set_twice_is_drawn_with_either_design() {
    let mut signed = manifest();
    signed.content.reports[0].template_sha256 = Some(sha256_hex(b"event"));
    let mut second = signed.content.reports[0].clone();
    second.template_sha256 = Some(sha256_hex(b"election"));
    signed.content.reports.push(second);

    for template in ["event", "election"] {
        assert!(
            report_stamp(&signed, "m", "ELECTORAL_RESULTS", template).is_ok()
        );
    }
    let problem =
        report_stamp(&signed, "m", "ELECTORAL_RESULTS", "edited").unwrap_err();
    assert_eq!(
        problem.id.as_deref(),
        Some("package.report-template-changed")
    );

    // A row that leaves the design to the platform doesn't excuse a
    // template the other rows name (meta#15660): every named one is checked.
    signed.content.reports[1].template_sha256 = None;
    assert!(report_stamp(&signed, "m", "ELECTORAL_RESULTS", "edited").is_err());
    assert!(report_stamp(&signed, "m", "ELECTORAL_RESULTS", "event").is_ok());
}

/// A manifest setting ELECTORAL_RESULTS per election: `post-a` drawn with
/// "a", `post-b` with "b", and the event-wide row with "event".
fn per_election_signed() -> Manifest {
    let mut signed = manifest();
    let base = signed.content.reports[0].clone();
    let row = |election: Option<&str>, design: &str| ReportSetting {
        election: election.map(str::to_string),
        template: Some(format!("er-{design}")),
        template_sha256: Some(sha256_hex(design.as_bytes())),
        ..base.clone()
    };
    signed.content.reports = vec![
        row(Some("post-a"), "a"),
        row(Some("post-b"), "b"),
        row(None, "event"),
    ];
    signed
}

fn stamp_for(
    signed: &Manifest,
    election: Option<&str>,
    template: &str,
) -> Result<ConfigurationStamp, Problem> {
    report_stamp_for_election(
        signed,
        "m",
        "ELECTORAL_RESULTS",
        election,
        template,
        &[],
        &[],
    )
}

#[test]
fn one_elections_design_never_passes_for_anothers() {
    let signed = per_election_signed();
    assert!(stamp_for(&signed, Some("post-a"), "a").is_ok());
    assert!(stamp_for(&signed, Some("post-b"), "b").is_ok());
    for (election, other) in [("post-a", "b"), ("post-b", "a")] {
        let problem = stamp_for(&signed, Some(election), other).unwrap_err();
        assert_eq!(
            problem.id.as_deref(),
            Some("package.report-template-changed")
        );
        assert!(problem.message.contains(election), "{}", problem.message);
    }
    // Nor does the event-wide design pass for an election set on its own.
    assert!(stamp_for(&signed, Some("post-a"), "event").is_err());
}

#[test]
fn an_election_without_its_own_row_takes_the_event_wide_design() {
    let signed = per_election_signed();
    assert!(stamp_for(&signed, Some("post-c"), "event").is_ok());
    assert!(stamp_for(&signed, Some("post-c"), "a").is_err());
    // A report of the whole event takes the event-wide row too.
    assert!(stamp_for(&signed, None, "event").is_ok());
    assert!(stamp_for(&signed, None, "b").is_err());

    // Set only per election, a report of no set election is still drawn
    // with one of the designs set, never with one nobody approved.
    let mut per_post_only = per_election_signed();
    per_post_only.content.reports.pop();
    assert!(stamp_for(&per_post_only, Some("post-c"), "a").is_ok());
    assert!(stamp_for(&per_post_only, Some("post-c"), "edited").is_err());
    assert!(stamp_for(&per_post_only, None, "b").is_ok());
    assert!(stamp_for(&per_post_only, None, "edited").is_err());
}

#[test]
fn an_elections_row_without_a_design_leaves_it_to_the_platform() {
    let mut signed = per_election_signed();
    signed.content.reports[0].template = None;
    signed.content.reports[0].template_sha256 = None;
    assert!(stamp_for(&signed, Some("post-a"), "platform default").is_ok());
    // The other election's row still names its design and is checked.
    assert!(stamp_for(&signed, Some("post-b"), "platform default").is_err());
}

#[test]
fn an_elections_design_signed_as_a_json_cell_or_approved_later_passes() {
    let mut signed = per_election_signed();
    signed.content.reports[0].template_sha256 =
        Some(template_sha256(STUDIO_CELL));
    let stored = stored_from_cell(STUDIO_CELL);
    let document = stored["document"].as_str().unwrap().to_string();
    // The signed-cell form (meta#15656) resolves per election.
    let stamp = report_stamp_for_election(
        &signed,
        "m",
        "ELECTORAL_RESULTS",
        Some("post-a"),
        &document,
        std::slice::from_ref(&stored),
        &[],
    )
    .unwrap();
    assert_eq!(stamp.template_sha256, template_sha256(STUDIO_CELL));
    assert!(report_stamp_for_election(
        &signed,
        "m",
        "ELECTORAL_RESULTS",
        Some("post-b"),
        &document,
        std::slice::from_ref(&stored),
        &[],
    )
    .is_err());

    // An executed approval's alias -> digest (meta#15657) still passes.
    let approved = vec![sha256_hex(b"edited")];
    assert!(report_stamp_for_election(
        &signed,
        "m",
        "ELECTORAL_RESULTS",
        Some("post-b"),
        "edited",
        &[],
        &approved,
    )
    .is_ok());
}

#[test]
fn a_manifest_written_before_rows_named_their_election_reads_and_hashes_as_before(
) {
    let setting = &manifest().content.reports[0];
    let json = serde_json::to_value(setting).unwrap();
    assert!(json.get("election").is_none(), "None is omitted: {json}");
    let read: ReportSetting = serde_json::from_value(json).unwrap();
    assert_eq!(read.election, None);
    assert_eq!(&read, setting);

    let mut scoped = setting.clone();
    scoped.election = Some("post-a".into());
    assert_eq!(serde_json::to_value(&scoped).unwrap()["election"], "post-a");
    // Its rows all read as event-wide: any of the type's designs applies to
    // any election, as before.
    let mut legacy = manifest();
    let mut second = legacy.content.reports[0].clone();
    second.template_sha256 = Some(sha256_hex(b"other"));
    legacy.content.reports[0].template_sha256 = Some(sha256_hex(b"one"));
    legacy.content.reports.push(second);
    for template in ["one", "other"] {
        assert!(stamp_for(&legacy, Some("post-a"), template).is_ok());
    }
    assert!(stamp_for(&legacy, Some("post-a"), "edited").is_err());
}

#[test]
fn per_election_rows_of_one_type_are_compared_apart() {
    let before = Content {
        reports: per_election_signed().content.reports,
        ..content()
    };
    let mut after = before.clone();
    after.reports[1].template_sha256 = Some(sha256_hex(b"b2"));
    assert_eq!(
        changes(&before, &after),
        vec![Change {
            subject: ChangeSubject::Report,
            kind: ChangeKind::Changed,
            name: "ELECTORAL_RESULTS / post-b".to_string(),
            versions: None,
        }]
    );
}

#[test]
fn the_same_content_has_no_changes() {
    assert_eq!(changes(&content(), &content()), Vec::new());
}

#[test]
fn a_change_inside_a_nested_zip_is_named_inside_it() {
    let mut members = delivery_members();
    members[0].bytes = zip(&[
        artifact("export_election_event-1.json", b"{\"changed\":1}\n"),
        artifact("export_areas-1.csv", b"id,name\n"),
        artifact("export_reports-1.csv", b"id\n"),
    ])
    .unwrap();
    let mut after = content();
    after.files = file_entries(&members).unwrap();

    assert_eq!(
        changes(&content(), &after),
        vec![
            Change {
                subject: ChangeSubject::File,
                kind: ChangeKind::Changed,
                name:
                    "official_election_setup.zip/export_election_event-1.json"
                        .to_string(),
                versions: None,
            },
            Change {
                subject: ChangeSubject::File,
                kind: ChangeKind::Added,
                name: "official_election_setup.zip/export_reports-1.csv"
                    .to_string(),
                versions: None,
            },
        ]
    );
}

#[test]
fn designs_and_reports_say_what_changed() {
    let mut after = content();
    after.ballot_designs[0].version = 2;
    after.ballot_designs[0].sha256 = "ff".repeat(32);
    after.ballot_designs.push(BallotDesign {
        area: "South".to_string(),
        election: "officers".to_string(),
        version: 1,
        sha256: "ee".repeat(32),
    });
    after.reports[0].copies = 3;
    after.reports.push(ReportSetting {
        report_type: "ACTIVITY_LOGS".to_string(),
        formats: vec![ReportFormat::Csv],
        copies: 1,
        template: None,
        template_sha256: None,
        election: None,
    });

    let summary: Vec<(ChangeSubject, ChangeKind, String, Option<(u32, u32)>)> =
        changes(&content(), &after)
            .into_iter()
            .map(|change| {
                (change.subject, change.kind, change.name, change.versions)
            })
            .collect();
    assert_eq!(
        summary,
        vec![
            (
                ChangeSubject::BallotDesign,
                ChangeKind::Changed,
                "North / officers".to_string(),
                Some((1, 2))
            ),
            (
                ChangeSubject::BallotDesign,
                ChangeKind::Added,
                "South / officers".to_string(),
                None
            ),
            (
                ChangeSubject::Report,
                ChangeKind::Changed,
                "ELECTORAL_RESULTS".to_string(),
                None
            ),
            (
                ChangeSubject::Report,
                ChangeKind::Added,
                "ACTIVITY_LOGS".to_string(),
                None
            ),
        ]
    );
    let removed = changes(&after, &content());
    assert!(removed
        .iter()
        .any(|change| change.kind == ChangeKind::Removed
            && change.subject == ChangeSubject::Report));
}

#[test]
fn a_report_drawn_with_the_approved_template_is_stamped() {
    let mut signed = manifest();
    signed.content.reports[0].template_sha256 =
        Some(sha256_hex(b"<h1>Election Returns</h1>"));
    let stamp = report_stamp(
        &signed,
        "manifest-digest",
        "ELECTORAL_RESULTS",
        "<h1>Election Returns</h1>",
    )
    .unwrap();
    assert_eq!(stamp.revision, 8);
    assert_eq!(stamp.manifest_sha256, "manifest-digest");
    assert_eq!(
        stamp.template_sha256,
        sha256_hex(b"<h1>Election Returns</h1>")
    );
}

#[test]
fn a_report_drawn_with_another_template_is_refused() {
    let mut signed = manifest();
    signed.content.reports[0].template_sha256 = Some("00".repeat(32));
    let problem =
        report_stamp(&signed, "m", "ELECTORAL_RESULTS", "<h1>Edited</h1>")
            .unwrap_err();
    assert_eq!(
        problem.id.as_deref(),
        Some("package.report-template-changed")
    );
    assert_eq!(problem.details["expected"], "00".repeat(32));
}

#[test]
fn a_report_the_configuration_sets_no_design_for_is_stamped_with_its_template()
{
    let stamp =
        report_stamp(&manifest(), "m", "ACTIVITY_LOGS", "anything").unwrap();
    assert_eq!(stamp.template_sha256, sha256_hex(b"anything"));
}

#[test]
fn a_report_manifest_lists_each_file_with_its_digest() {
    let stamp = report_stamp(&manifest(), "m", "ACTIVITY_LOGS", "t").unwrap();
    let written = report_manifest(
        "ACTIVITY_LOGS",
        &stamp,
        &[
            artifact("report.pdf", b"%PDF"),
            artifact("report.csv", b"a,b\n"),
        ],
    );
    let paths: Vec<&str> =
        written.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["report.csv", "report.pdf"]);
    assert_eq!(written.files[1].sha256, sha256_hex(b"%PDF"));
    assert_eq!(
        serde_json::to_value(&written).unwrap()["format"],
        "sequent.report-manifest/1"
    );
}

#[test]
fn a_report_manifest_is_written_as_a_file_that_reads_back() {
    let stamp = report_stamp(&manifest(), "m", "ACTIVITY_LOGS", "t").unwrap();
    let written = report_manifest(
        "ACTIVITY_LOGS",
        &stamp,
        &[artifact("report.csv", b"a,b\n")],
    );
    let bytes = written.to_bytes().unwrap();
    assert_eq!(bytes.last(), Some(&b'\n'));
    let read: ReportManifest = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(read, written);
    assert_eq!(read.files[0].size, 4);
    assert_eq!(read.configuration.revision, 8);
    assert_eq!(REPORT_MANIFEST_NAME, "report-manifest.json");
}

#[test]
fn a_stamp_names_its_configuration_in_one_line() {
    let stamp =
        report_stamp(&manifest(), "digest", "ACTIVITY_LOGS", "t").unwrap();
    assert_eq!(
        stamp.line(),
        "Configuration revision 8, manifest SHA-256 digest"
    );
}

#[test]
fn packaging_the_same_members_gives_the_same_bytes() {
    let manifest = manifest().to_bytes().unwrap();
    let make = || {
        package("p.zip", &delivery_members(), &manifest, b"s", "c")
            .unwrap()
            .bytes
    };
    assert_eq!(make(), make());
}

#[test]
fn a_delivery_cannot_carry_a_member_named_like_the_manifest() {
    let mut members = delivery_members();
    members.push(artifact(MANIFEST_MEMBER, b"{}"));
    let problem = package("p.zip", &members, b"{}", b"s", "c").unwrap_err();
    assert_eq!(problem.code, Code::InvalidValue);
    assert_eq!(problem.path, "archive");
}

#[test]
fn a_number_too_large_to_sign_exactly_is_refused() {
    // Canonical JSON holds integers up to 2^53 - 1: past that, two readers
    // may not agree on the number that was signed.
    let problem = approval_payload("ov-2028", 1 << 53, "abc").unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("package.unhashable-content"));
    assert_eq!(problem.path, "content");
    assert!(problem.details["reason"].contains("9007199254740992"));

    let mut huge = content();
    huge.files[0].size = 1 << 53;
    assert_eq!(refusal(huge.sha256()), "package.unhashable-content");
}

#[test]
fn a_manifest_that_does_not_say_its_format_declares_none() {
    assert_eq!(declared_format(b"not json"), None);
    assert_eq!(declared_format(b"{}"), None);
    assert_eq!(declared_format(br#"{"format": 1}"#), None);
}

#[test]
fn a_file_that_is_gone_is_named_as_removed() {
    let mut members = delivery_members();
    members[0].bytes =
        zip(&[artifact("export_election_event-1.json", b"{}\n")]).unwrap();
    members.pop();
    let mut after = content();
    after.files = file_entries(&members).unwrap();

    let removed: Vec<(ChangeKind, String)> = changes(&content(), &after)
        .into_iter()
        .map(|change| (change.kind, change.name))
        .collect();
    assert_eq!(
        removed,
        vec![
            (
                ChangeKind::Removed,
                "official_election_setup.zip/export_areas-1.csv".to_string()
            ),
            (ChangeKind::Removed, "blueprint.json".to_string()),
        ]
    );
}

#[test]
fn a_removed_design_is_named_by_its_area_and_election() {
    let mut after = content();
    after.ballot_designs.clear();
    assert_eq!(
        changes(&content(), &after),
        vec![Change {
            subject: ChangeSubject::BallotDesign,
            kind: ChangeKind::Removed,
            name: "North / officers".to_string(),
            versions: None,
        }]
    );
}

#[test]
fn a_change_is_written_in_snake_case_without_versions_it_does_not_have() {
    let change = Change {
        subject: ChangeSubject::BallotDesign,
        kind: ChangeKind::Changed,
        name: "North / officers".to_string(),
        versions: Some((1, 2)),
    };
    let written = serde_json::to_value(&change).unwrap();
    assert_eq!(
        written,
        json!({
            "subject": "ballot_design",
            "kind": "changed",
            "name": "North / officers",
            "versions": [1, 2]
        })
    );
    assert_eq!(serde_json::from_value::<Change>(written).unwrap(), change);

    let file: Change = serde_json::from_value(
        json!({"subject": "file", "kind": "removed", "name": "voters.csv"}),
    )
    .unwrap();
    assert_eq!(file.versions, None);
    assert!(serde_json::to_value(&file)
        .unwrap()
        .get("versions")
        .is_none());
}

fn unreadable(bytes: &[u8]) -> String {
    let problem = read_zip(bytes, "package").unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("package.unreadable-zip"));
    assert_eq!(problem.details["archive"], "package");
    problem.details["reason"].clone()
}

/// A directory entry for `name`, with no file behind it.
fn directory_entry(name: &str) -> Vec<u8> {
    let mut entry = CENTRAL_DIRECTORY_HEADER.to_vec();
    entry.resize(46, 0);
    entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
    entry.extend_from_slice(name.as_bytes());
    entry
}

/// The record a zip ends with: how many entries its directory has and where
/// the directory starts.
fn end_of_directory(count: u16, offset: u32) -> Vec<u8> {
    let mut end = END_OF_CENTRAL_DIRECTORY.to_vec();
    end.resize(22, 0);
    end[8..10].copy_from_slice(&count.to_le_bytes());
    end[10..12].copy_from_slice(&count.to_le_bytes());
    end[16..20].copy_from_slice(&offset.to_le_bytes());
    end
}

/// The locator a zip64 file carries before its end record, pointing at the
/// zip64 end record.
fn zip64_locator(record_at: u64) -> Vec<u8> {
    let mut locator = ZIP64_LOCATOR.to_vec();
    locator.resize(20, 0);
    locator[8..16].copy_from_slice(&record_at.to_le_bytes());
    locator[16..20].copy_from_slice(&1u32.to_le_bytes());
    locator
}

/// The zip64 end record, which holds the count and the offset the short end
/// record has no room for.
fn zip64_end_of_directory(count: u64, offset: u64) -> Vec<u8> {
    let mut end = ZIP64_END_OF_CENTRAL_DIRECTORY.to_vec();
    end.resize(56, 0);
    end[4..12].copy_from_slice(&44u64.to_le_bytes());
    end[24..32].copy_from_slice(&count.to_le_bytes());
    end[32..40].copy_from_slice(&count.to_le_bytes());
    end[48..56].copy_from_slice(&offset.to_le_bytes());
    end
}

/// A zip64 file's directory alone, naming `names`.
fn zip64_directory(names: &[&str]) -> Vec<u8> {
    let mut bytes: Vec<u8> = names
        .iter()
        .flat_map(|name| directory_entry(name))
        .collect();
    let record_at = bytes.len() as u64;
    let mut end64 = zip64_end_of_directory(names.len() as u64, 0);
    end64[40..48].copy_from_slice(&record_at.to_le_bytes());
    bytes.extend(end64);
    bytes.extend(zip64_locator(record_at));
    bytes.extend(end_of_directory(u16::MAX, u32::MAX));
    bytes
}

#[test]
fn a_file_without_a_zips_end_record_is_not_a_zip() {
    assert_eq!(unreadable(b"PK"), "it is too short");
    assert_eq!(unreadable(&[0u8; 64]), "it has no central directory");
}

#[test]
fn a_directory_that_starts_where_no_entry_is_is_refused() {
    let mut no_entry = vec![0u8; 46];
    let mut end = end_of_directory(1, 0);
    end[12..16].copy_from_slice(&46u32.to_le_bytes());
    no_entry.extend(end);
    assert_eq!(unreadable(&no_entry), "its central directory is damaged");

    assert_eq!(
        unreadable(&end_of_directory(1, 4000)),
        "inconsistent central directory size"
    );
}

#[test]
fn a_directory_entry_cut_short_is_refused() {
    let entry = directory_entry("a.csv");
    // With the 22-byte end record right behind it, an entry cut before byte
    // 24 leaves a file shorter than the 46 bytes an entry's header takes.
    for kept in 4..24 {
        let mut bytes = entry[..kept].to_vec();
        let mut end = end_of_directory(1, 0);
        end[12..16].copy_from_slice(&(kept as u32).to_le_bytes());
        bytes.extend(end);
        assert_eq!(unreadable(&bytes), "it ends early", "cut at {kept}");
    }

    let mut long_name = directory_entry("a.csv");
    long_name[28..30].copy_from_slice(&500u16.to_le_bytes());
    let mut end = end_of_directory(1, 0);
    end[12..16].copy_from_slice(&(long_name.len() as u32).to_le_bytes());
    long_name.extend(end);
    assert_eq!(unreadable(&long_name), "it ends early");
}

#[test]
fn a_directory_with_no_file_behind_it_is_refused() {
    let mut bytes = directory_entry("a.csv");
    let mut end = end_of_directory(1, 0);
    end[12..16].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    bytes.extend(end);
    assert_eq!(
        central_directory_names(&bytes, 8),
        Ok(vec!["a.csv".to_string()])
    );
    unreadable(&bytes);
}

#[test]
fn a_name_used_twice_cannot_hide_behind_a_directory_that_counts_no_entries() {
    let mut twice =
        zip(&[artifact("a.csv", b"1"), artifact("b.csv", b"2")]).unwrap();
    let mut at = 0;
    while let Some(found) = twice[at..].windows(5).position(|w| w == b"b.csv") {
        twice[at + found] = b'a';
        at += found + 5;
    }
    // The end record's total, which the directory is read by here; its
    // count for this disk still says two.
    let end = twice.len() - 22;
    twice[end + 10..end + 12].fill(0);

    // Conflicting disk and total counts are rejected before enumeration.
    assert_eq!(
        central_directory_names(&twice, 8),
        Err("inconsistent archive end or multiple disks".into())
    );
    unreadable(&twice);
}

#[test]
fn the_directory_is_read_no_further_than_one_past_the_limit() {
    let five = zip(&[
        artifact("a.csv", b"1"),
        artifact("b.csv", b"2"),
        artifact("c.csv", b"3"),
        artifact("d.csv", b"4"),
        artifact("e.csv", b"5"),
    ])
    .unwrap();
    assert_eq!(central_directory_names(&five, 8).unwrap().len(), 5);
    assert_eq!(
        central_directory_names(&five, 2).unwrap(),
        vec!["a.csv", "b.csv", "c.csv"]
    );
}

#[test]
fn a_zip64_directory_is_read_through_its_locator() {
    let signed = zip64_directory(&["voters.csv", MANIFEST_MEMBER]);
    assert_eq!(
        central_directory_names(&signed, 8).unwrap(),
        vec!["voters.csv", MANIFEST_MEMBER]
    );
    assert!(has_signature_members(&signed));
    assert!(!has_signature_members(&zip64_directory(&["voters.csv"])));
}

#[test]
fn a_zip64_file_without_its_zip64_directory_is_refused() {
    let missing = "its zip64 directory is missing";

    // No room for a locator before the end record.
    assert_eq!(unreadable(&end_of_directory(u16::MAX, 0)), missing);

    // Room, and no locator in it. An offset of all ones asks for zip64 as
    // a count of all ones does.
    let mut no_locator = vec![0u8; 20];
    no_locator.extend(end_of_directory(1, u32::MAX));
    assert_eq!(unreadable(&no_locator), missing);

    // A locator that points past the end of the file.
    let mut nowhere = zip64_locator(4000);
    nowhere.extend(end_of_directory(u16::MAX, 0));
    assert_eq!(unreadable(&nowhere), missing);

    // A locator that points at something else.
    let mut elsewhere = directory_entry("a.csv");
    elsewhere.extend(zip64_locator(0));
    elsewhere.extend(end_of_directory(u16::MAX, 0));
    assert_eq!(unreadable(&elsewhere), missing);

    // A zip64 end record cut off after its signature.
    let mut cut = ZIP64_END_OF_CENTRAL_DIRECTORY.to_vec();
    cut.extend(zip64_locator(0));
    cut.extend(end_of_directory(u16::MAX, 0));
    assert_eq!(unreadable(&cut), "inconsistent zip64 directory");
}

fn directory_of(zipped: &[u8]) -> usize {
    zipped
        .windows(CENTRAL_DIRECTORY_HEADER.len())
        .rposition(|window| window == CENTRAL_DIRECTORY_HEADER)
        .unwrap()
}

#[test]
fn a_member_that_does_not_match_its_checksum_is_refused() {
    let mut damaged = zip(&[artifact("a.csv", b"id,name\n")]).unwrap();
    let directory = directory_of(&damaged);
    // The CRC-32, in the directory entry.
    damaged[directory + 16] ^= 0xff;
    assert!(!unreadable(&damaged).is_empty());
}

#[test]
fn a_member_whose_own_header_is_gone_is_refused() {
    let mut damaged = zip(&[artifact("a.csv", b"id,name\n")]).unwrap();
    // The member's local header, which the directory points at.
    damaged[..4].fill(0);
    assert_eq!(central_directory_names(&damaged, 8).unwrap(), vec!["a.csv"]);
    assert!(!unreadable(&damaged).is_empty());
}

#[test]
fn a_file_that_is_not_a_zip_opens_as_neither_a_package_nor_a_delivery() {
    assert_eq!(
        refusal(open_package(b"not a zip")),
        "package.unreadable-zip"
    );
    assert_eq!(refusal(payload(b"not a zip")), "package.unreadable-zip");
    assert_eq!(
        refusal(signature_members(b"not a zip")),
        "package.unreadable-zip"
    );
}

#[test]
fn a_package_missing_one_signature_member_says_which() {
    let mut members = delivery_members();
    members.push(artifact(MANIFEST_MEMBER, b"{}"));
    members.push(artifact(CHAIN_MEMBER, b"chain"));
    let bytes = zip(&members).unwrap();

    assert_eq!(
        signature_members(&bytes).unwrap().missing(),
        vec![SIGNATURE_MEMBER]
    );
    let opened = open_package(&bytes).unwrap();
    assert!(opened.is_signed());
    assert_eq!(opened.chain.as_deref(), Some(&b"chain"[..]));
    assert_eq!(opened.signature, None);
    assert_eq!(opened.members, delivery_members());
}

#[test]
fn a_complete_zip64_archive_has_one_canonical_view() {
    let mut bytes =
        zip(&[artifact("a.csv", b"one"), artifact("b.csv", b"two")]).unwrap();
    let end_at = bytes.len() - 22;
    let offset =
        u32::from_le_bytes(bytes[end_at + 16..end_at + 20].try_into().unwrap());
    let size =
        u32::from_le_bytes(bytes[end_at + 12..end_at + 16].try_into().unwrap());
    bytes.truncate(end_at);
    let mut end64 = zip64_end_of_directory(2, u64::from(offset));
    end64[40..48].copy_from_slice(&u64::from(size).to_le_bytes());
    bytes.extend(end64);
    bytes.extend(zip64_locator(end_at as u64));
    bytes.extend(end_of_directory(u16::MAX, u32::MAX));
    assert_eq!(member_names(&bytes).unwrap(), vec!["a.csv", "b.csv"]);
    assert_eq!(
        read_zip(&bytes, "package").unwrap(),
        vec![artifact("a.csv", b"one"), artifact("b.csv", b"two")]
    );
}

#[test]
fn only_absence_defaults_the_design_algorithm_and_v1_encoding_is_unchanged() {
    let legacy = content();
    let v1 = serde_json::to_value(&legacy).unwrap();
    assert!(v1.get("ballot_design_digest_algorithm").is_none());
    assert_eq!(
        serde_json::from_value::<Content>(v1.clone())
            .unwrap()
            .sha256()
            .unwrap(),
        legacy.sha256().unwrap()
    );
    let mut candidate = v1.clone();
    for bad in [json!(null), json!("v3"), json!(2)] {
        candidate["ballot_design_digest_algorithm"] = bad;
        assert!(serde_json::from_value::<Content>(candidate.clone()).is_err());
    }
    candidate["ballot_design_digest_algorithm"] = json!("v2");
    let v2 = serde_json::from_value::<Content>(candidate.clone()).unwrap();
    assert_eq!(v2.ballot_design_digest_algorithm, DesignDigestAlgorithm::V2);
    assert_eq!(serde_json::to_value(&v2).unwrap(), candidate);
    assert_ne!(v2.sha256().unwrap(), legacy.sha256().unwrap());
}

/// The content as it was written before companion events existed, by hand,
/// so the digest is checked against the old shape rather than against itself.
fn content_without_companions_field() -> Value {
    let legacy = content();
    json!({
        "files": legacy.files,
        "ballot_designs": legacy.ballot_designs,
        "reports": legacy.reports,
    })
}

#[test]
fn content_without_companions_hashes_and_writes_as_before() {
    let legacy = content();
    assert!(legacy.companion_events.is_empty());
    let old_shape = content_without_companions_field();
    let expected = sha256_hex(canonical_json(&old_shape).unwrap().as_bytes());
    assert_eq!(legacy.sha256().unwrap(), expected);
    assert_eq!(serde_json::to_value(&legacy).unwrap(), old_shape);
    let written = String::from_utf8(manifest().to_bytes().unwrap()).unwrap();
    assert!(!written.contains("companion_events"));
    let read: Content =
        serde_json::from_value(content_without_companions_field()).unwrap();
    assert_eq!(read, legacy);
}

#[test]
fn no_companion_policy_leaves_a_revision_as_it_was() {
    use super::super::companion::CompanionEventsPolicy;

    let revision = RevisionContent {
        delivery_name: "delivery.zip".to_string(),
        members: delivery_members(),
        content: content(),
    };
    let before = revision.content.sha256().unwrap();
    let same = revision
        .clone()
        .with_companion_events(CompanionEventsPolicy::None, "ov-2028");
    assert_eq!(same.content, revision.content);
    assert_eq!(same.content.sha256().unwrap(), before);

    let paired = revision
        .with_companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    assert_eq!(paired.content.companion_events.len(), 1);
    assert_eq!(
        paired.content.companion_events[0].external_id,
        "ov-2028-tfl"
    );
    assert_ne!(paired.content.sha256().unwrap(), before);
    let value = serde_json::to_value(&paired.content).unwrap();
    assert_eq!(
        value["companion_events"],
        json!([{"role": "final-test", "external_id": "ov-2028-tfl"}])
    );
    let read: Content = serde_json::from_value(value).unwrap();
    assert_eq!(read, paired.content);
}

#[test]
fn an_unknown_companion_field_or_role_makes_the_content_unreadable() {
    let mut value = content_without_companions_field();
    value["companion_events"] =
        json!([{"role": "final-test", "external_id": "x-tfl", "extra": 1}]);
    assert!(serde_json::from_value::<Content>(value.clone()).is_err());
    value["companion_events"] =
        json!([{"role": "rehearsal", "external_id": "x-tfl"}]);
    assert!(serde_json::from_value::<Content>(value.clone()).is_err());
    value["companion_events"] = json!(null);
    assert!(serde_json::from_value::<Content>(value).is_err());
}

/// The digests of this file's fixture content and format-1 manifest,
/// computed at Step `bca1b12`, before companion events existed. A content
/// that declares none must hash, and a manifest must be written, exactly as
/// it was then.
const CONTENT_SHA256_BEFORE_COMPANIONS: &str =
    "cfa68a851c292fb8099f8736739ad69b9596c15b9d038adee02120241bf13abf";
const MANIFEST_SHA256_BEFORE_COMPANIONS: &str =
    "6ff89795fdab7ddd0b8e1eb2b4ea443cf14b3425c504657ab6058dd40a524da4";

#[test]
fn a_legacy_content_and_manifest_keep_the_digests_they_had_before_companions() {
    assert_eq!(
        content().sha256().unwrap(),
        CONTENT_SHA256_BEFORE_COMPANIONS
    );
    assert_eq!(
        sha256_hex(&manifest().to_bytes().unwrap()),
        MANIFEST_SHA256_BEFORE_COMPANIONS
    );
}

#[test]
fn an_ert_companion_is_bound_to_the_revisions_own_ert_census_member() {
    use super::super::companion::{
        companion_census_problems, companion_problems, CompanionEventsPolicy,
        CompanionRole,
    };
    let entry = |path: &str, sha: &str, members: Vec<FileEntry>| FileEntry {
        path: path.to_string(),
        size: 1,
        sha256: sha.to_string(),
        members,
    };
    let revision = |files: Vec<FileEntry>| RevisionContent {
        delivery_name: "delivery.zip".to_string(),
        members: delivery_members(),
        content: Content { files, ..content() },
    };
    let digest = "ab".repeat(32);
    let nested = vec![entry(
        "event.zip",
        &"cd".repeat(32),
        vec![
            entry("export_voters-e1.csv", &"ef".repeat(32), Vec::new()),
            entry("ert_census-e1.csv", &digest, Vec::new()),
        ],
    )];

    let paired = revision(nested).with_companion_events(
        CompanionEventsPolicy::FinalTestAndRehearsal,
        "ov-2028",
    );
    let companions = &paired.content.companion_events;
    assert_eq!(
        companions.iter().map(|c| c.role).collect::<Vec<_>>(),
        vec![CompanionRole::FinalTest, CompanionRole::Rehearsal]
    );
    let ert = &companions[1];
    assert_eq!(ert.external_id, "ov-2028-ert");
    assert_eq!(ert.display_name_suffix.as_deref(), Some("ERT"));
    let census = ert.census.as_ref().expect("its census");
    assert_eq!(census.member, "ert_census-e1.csv");
    assert_eq!(census.sha256, digest);
    // It is the official census's member never: that one stays the official's.
    assert_ne!(census.member, "export_voters-e1.csv");
    // And every verifier's checks pass.
    assert!(companion_problems("ov-2028", companions, "c").is_empty());
    assert!(
        companion_census_problems(companions, &paired.content.files, "c")
            .is_empty()
    );

    // No ERT member, or two: no census is declared, so verification refuses
    // the package rather than letting the official roster stand in.
    for files in [
        vec![entry("export_voters-e1.csv", &"ef".repeat(32), Vec::new())],
        vec![
            entry("ert_census-e1.csv", &digest, Vec::new()),
            entry(
                "x.zip",
                &digest,
                vec![entry("ert_census-e2.csv", &digest, Vec::new())],
            ),
        ],
    ] {
        let unbound = revision(files)
            .with_companion_events(CompanionEventsPolicy::Rehearsal, "ov-2028");
        let ert = &unbound.content.companion_events[0];
        assert!(ert.census.is_none());
        let problems = companion_problems(
            "ov-2028",
            &unbound.content.companion_events,
            "c",
        );
        assert!(problems.iter().any(
            |p| p.id.as_deref() == Some("package.companion-census-missing")
        ));
    }
}

/// A Template Studio design as the Election Architect writes its
/// `template.document` cell: compact JSON with sorted keys (`canonicalJson`
/// in `reports/design.ts`), its strings escaped as `JSON.stringify` does.
const STUDIO_CELL: &str = r##"{"document":"<h1>Initialization — {{election.name}}</h1>\n<p>\"ok\"</p>","pdf_options":{"landscape":false,"margin_top":0.4,"paper_height":11.69,"paper_width":8.27,"print_background":true,"scale":1},"system_template":"<html>\n<body class=\"x\">{{{content}}}</body>\u0001 ñ € 😀 / \\ \t</html>"}"##;

/// The stored template a templates-file row is applied as, with its keys in
/// the order Postgres `jsonb` gives them back (shortest first).
fn stored_from_cell(cell: &str) -> serde_json::Value {
    let mut writer = csv::Writer::from_writer(vec![]);
    writer
        .write_record(super::super::package_templates::COLUMNS)
        .unwrap();
    writer
        .write_record(["init", "", "INITIALIZATION_REPORT", "", cell, ""])
        .unwrap();
    let read =
        super::super::package_templates::read(&writer.into_inner().unwrap())
            .unwrap();
    let serde_json::Value::Object(stored) = read[0].template.clone() else {
        panic!("a stored template is an object");
    };
    let mut keys: Vec<_> = stored.keys().cloned().collect();
    keys.sort_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
    serde_json::Value::Object(
        keys.into_iter()
            .map(|key| (key.clone(), stored[&key].clone()))
            .collect(),
    )
}

fn init_report_signed(cell: &str) -> Manifest {
    let mut signed = manifest();
    signed.content.reports[0].report_type = "INITIALIZATION_REPORT".into();
    signed.content.reports[0].template = Some("init".into());
    signed.content.reports[0].template_sha256 = Some(template_sha256(cell));
    signed
}

#[test]
fn a_design_signed_as_a_json_cell_is_drawn_with_its_inner_document() {
    let signed = init_report_signed(STUDIO_CELL);
    let stored = stored_from_cell(STUDIO_CELL);
    let document = stored["document"].as_str().unwrap().to_string();
    // The inner document alone isn't what was signed (meta#15656) ...
    assert!(
        report_stamp(&signed, "m", "INITIALIZATION_REPORT", &document).is_err()
    );
    // ... the cell rebuilt from the stored template is, byte for byte.
    assert!(super::super::package_templates::signed_cells(&stored)
        .contains(&STUDIO_CELL.to_string()));
    let stamp = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        &document,
        &[stored],
        &[],
    )
    .unwrap();
    assert_eq!(stamp.template_sha256, template_sha256(STUDIO_CELL));
}

#[test]
fn a_json_cell_design_edited_after_it_was_applied_is_refused() {
    let signed = init_report_signed(STUDIO_CELL);
    let stored = stored_from_cell(STUDIO_CELL);

    let mut edited = stored.clone();
    edited["document"] = "<h1>Edited</h1>".into();
    let problem = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Edited</h1>",
        &[edited],
        &[],
    )
    .unwrap_err();
    assert_eq!(
        problem.id.as_deref(),
        Some("package.report-template-changed")
    );

    let mut repaged = stored.clone();
    repaged["pdf_options"]["landscape"] = true.into();
    let document = stored["document"].as_str().unwrap().to_string();
    assert!(report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        &document,
        &[repaged],
        &[],
    )
    .is_err());

    // A stored template other than the one drawn proves nothing.
    assert!(report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Edited</h1>",
        &[stored],
        &[],
    )
    .is_err());
}

#[test]
fn a_design_signed_as_plain_html_is_still_drawn_as_it_is() {
    let cell = "<h1>Initialization {{election.name}}</h1>";
    let signed = init_report_signed(cell);
    let stored = stored_from_cell(cell);
    assert_eq!(stored["document"], cell);
    assert!(report_stamp(&signed, "m", "INITIALIZATION_REPORT", cell).is_ok());
    let stamp = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        cell,
        &[stored],
        &[],
    )
    .unwrap();
    assert_eq!(stamp.template_sha256, template_sha256(cell));
}

/// meta#15657: a configuration approval covering the report's template.
#[test]
fn a_template_the_newest_approval_signed_passes_without_a_new_package() {
    let signed = init_report_signed(STUDIO_CELL);
    let mut edited = stored_from_cell(STUDIO_CELL);
    edited["document"] = "<h1>Edited</h1>".into();
    let approval =
        super::approved_template_sha256(&edited).expect("a document template");
    // The approval's digest is one of the forms the runtime rebuilds.
    assert!(super::super::package_templates::signed_cells(&edited)
        .iter()
        .any(|cell| template_sha256(cell) == approval));

    // Without the approval the package alone decides: refused.
    let refused = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Edited</h1>",
        &[edited.clone()],
        &[],
    )
    .unwrap_err();
    assert_eq!(
        refused.id.as_deref(),
        Some("package.report-template-changed")
    );

    // With it, accepted, and the stamp names the approved digest.
    let stamp = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Edited</h1>",
        &[edited.clone()],
        &[approval.clone()],
    )
    .unwrap();
    assert_eq!(stamp.template_sha256, approval);

    // The package's own template still passes beside the approval.
    let original = stored_from_cell(STUDIO_CELL);
    let document = original["document"].as_str().unwrap().to_string();
    assert!(report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        &document,
        &[original],
        &[approval],
    )
    .is_ok());
}

#[test]
fn a_template_edited_after_the_approval_is_refused() {
    let signed = init_report_signed(STUDIO_CELL);
    let mut approved = stored_from_cell(STUDIO_CELL);
    approved["document"] = "<h1>Approved</h1>".into();
    let approval = super::approved_template_sha256(&approved).unwrap();

    let mut edited = approved.clone();
    edited["document"] = "<h1>Edited again</h1>".into();
    let problem = report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Edited again</h1>",
        &[edited],
        &[approval.clone()],
    )
    .unwrap_err();
    assert_eq!(
        problem.id.as_deref(),
        Some("package.report-template-changed")
    );
    assert!(problem.message.contains(&approval));

    // A page setup edited after the approval is refused too.
    let mut repaged = approved.clone();
    repaged["pdf_options"]["landscape"] = true.into();
    assert!(report_stamp_of_stored(
        &signed,
        "m",
        "INITIALIZATION_REPORT",
        "<h1>Approved</h1>",
        &[repaged],
        &[approval],
    )
    .is_err());
}

#[test]
fn a_template_without_a_document_has_no_approval_digest() {
    assert_eq!(
        super::approved_template_sha256(&serde_json::json!({"x": 1})),
        None
    );
    assert_eq!(
        super::approved_template_sha256(&serde_json::json!("<p>x</p>")),
        None
    );
}
