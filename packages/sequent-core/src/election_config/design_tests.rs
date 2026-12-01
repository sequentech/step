// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tests for [`super`]. The digests of real bundles, through the platform's
//! ballot-style builder, are in `preview_tests.rs`.

use super::*;
use serde_json::json;

fn digest(sha256: &str) -> DesignDigest {
    DesignDigest {
        area: "North".to_string(),
        election: "officers".to_string(),
        sha256: sha256.to_string(),
    }
}

fn design(version: u32, sha256: &str) -> BallotDesign {
    BallotDesign {
        area: "North".to_string(),
        election: "officers".to_string(),
        version,
        sha256: sha256.to_string(),
    }
}

#[test]
fn a_new_design_is_version_one() {
    assert_eq!(versioned(&[], vec![digest("aa")]), vec![design(1, "aa")]);
}

#[test]
fn an_unchanged_design_keeps_its_version() {
    assert_eq!(
        versioned(&[design(4, "aa")], vec![digest("aa")]),
        vec![design(4, "aa")]
    );
}

#[test]
fn a_changed_design_goes_up_by_one() {
    assert_eq!(
        versioned(&[design(4, "aa")], vec![digest("bb")]),
        vec![design(5, "bb")]
    );
}

#[test]
fn a_design_is_matched_by_area_and_election() {
    let mut other = design(7, "aa");
    other.area = "South".to_string();
    assert_eq!(
        versioned(&[other], vec![digest("aa")]),
        vec![design(1, "aa")]
    );
}

#[test]
fn the_approved_design_published_as_it_is_matches() {
    assert!(mismatches(&[design(3, "aa")], &[digest("aa")]).is_empty());
}

#[test]
fn a_design_edited_after_import_is_named() {
    let found = mismatches(&[design(3, "aa")], &[digest("bb")]);
    assert_eq!(
        found,
        vec![DesignMismatch {
            area: "North".to_string(),
            election: "officers".to_string(),
            expected: Some("aa".to_string()),
            actual: "bb".to_string(),
        }]
    );
    assert!(found[0].to_string().contains("not the approved design"));
}

#[test]
fn a_ballot_the_manifest_never_approved_is_named() {
    let found = mismatches(&[], &[digest("aa")]);
    assert_eq!(found[0].expected, None);
    assert!(found[0]
        .to_string()
        .contains("not in the signed configuration"));
}

#[test]
fn a_bucket_path_is_its_file_name() {
    assert_eq!(
        public_file_name("tenant-1/document-2/face.png"),
        Some("face.png")
    );
    assert_eq!(public_file_name("https://example.org/face.png"), None);
    assert_eq!(public_file_name("tenant-1/document-2/"), None);
    assert_eq!(public_file_name("tenant-1/document-2/a/b.png"), None);
}

#[test]
fn an_election_without_an_external_id_has_no_designs() {
    let election = crate::types::hasura::core::Election {
        id: "e1".to_string(),
        external_id: None,
        ..serde_json::from_value(json!({
            "id": "e1",
            "tenant_id": "t",
            "election_event_id": "ev",
            "name": "Officers"
        }))
        .unwrap()
    };
    let problem =
        DesignKeys::of_entities(&[], &[election], &[], &[]).unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("design.no-stable-key"));
    assert_eq!(problem.code, Code::MissingField);
}

#[test]
fn ids_volatile_fields_and_entity_order_are_normalised() {
    let keys = DesignKeys::default()
        .with_document("c1", "contest:president")
        .with_document("c2", "contest:secretary");
    let one = json!({
        "id": "style-1",
        "tenant_id": "t1",
        "contests": [
            {"id": "c1", "created_at": "2026-01-01", "max_votes": 1},
            {"id": "c2", "created_at": "2026-01-02", "max_votes": 2}
        ],
        "election_dates": {"start_date": "2026-03-01"}
    });
    let two = json!({
        "id": "style-2",
        "tenant_id": "t2",
        "contests": [
            {"id": "c2", "created_at": "2027-01-02", "max_votes": 2},
            {"id": "c1", "created_at": "2027-01-01", "max_votes": 1}
        ]
    });
    let bytes = |value: Value| {
        let mut normalised = normalise(value, &keys);
        normalised.as_object_mut().unwrap().remove("id");
        let mut out = Vec::new();
        write_sorted(&normalised, &mut out);
        String::from_utf8(out).unwrap()
    };
    assert_eq!(bytes(one), bytes(two));
}

#[test]
fn a_real_change_is_not_normalised_away() {
    let keys = DesignKeys::default();
    let bytes = |value: Value| {
        let mut out = Vec::new();
        write_sorted(&normalise(value, &keys), &mut out);
        out
    };
    assert_ne!(
        bytes(json!({"contests": [{"id": "c1", "max_votes": 1}]})),
        bytes(json!({"contests": [{"id": "c1", "max_votes": 2}]}))
    );
}

#[test]
fn keys_are_sorted_whatever_the_map_order() {
    let mut out = Vec::new();
    write_sorted(
        &json!({"b": 1, "a": [1.5, {"d": null, "c": true}]}),
        &mut out,
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        r#"{"a":[1.5,{"c":true,"d":null}],"b":1}"#
    );
}

fn written(value: Value, keys: &DesignKeys) -> String {
    let mut out = Vec::new();
    write_sorted(&normalise(value, keys), &mut out);
    String::from_utf8(out).unwrap()
}

fn president() -> DesignKeys {
    let mut keys = DesignKeys::default();
    keys.insert(EntityKind::Contest, "c1", Some("president"))
        .unwrap();
    keys
}

#[test]
fn a_label_that_reads_like_an_id_is_hashed_as_written() {
    let keys = president();
    let style = |label: &str| {
        json!({"contests": [{
            "id": "c1",
            "name": label,
            "name_i18n": {"en": label},
            "annotations": {"note": label}
        }]})
    };
    let text = written(style("c1"), &keys);
    assert!(text.contains(r#""id":"contest:president""#), "{text}");
    assert!(text.contains(r#""name":"c1""#), "{text}");
    assert!(text.contains(r#""en":"c1""#), "{text}");
    assert!(text.contains(r#""note":"c1""#), "{text}");
    assert_ne!(text, written(style("contest:president"), &keys));
}

#[test]
fn an_annotation_named_like_an_id_keeps_its_name() {
    let text = written(json!({"annotations": {"c1": "x"}}), &president());
    assert_eq!(text, r#"{"annotations":{"c1":"x"}}"#);
}

#[test]
fn a_translation_into_indonesian_is_not_an_id() {
    let text =
        written(json!({"name_i18n": {"en": "x", "id": "c1"}}), &president());
    assert_eq!(text, r#"{"name_i18n":{"en":"x","id":"c1"}}"#);
}

#[test]
fn references_are_replaced_wherever_a_field_holds_an_id() {
    let keys = president().with_document("d1", "face.png");
    let text = written(
        json!({
            "contest_id": "c1",
            "image_document_id": "d1",
            "contest_ids": ["c1", "unknown"],
            "election_id": "unknown"
        }),
        &keys,
    );
    assert_eq!(
        text,
        r#"{"contest_id":"contest:president","contest_ids":["contest:president","unknown"],"election_id":"unknown","image_document_id":"document:face.png"}"#
    );
}

#[test]
fn a_bucket_path_is_replaced_in_a_url_and_nowhere_else() {
    let path = "tenant-1/document-2/face.png";
    let text = written(
        json!({"url": path, "logo_url": path, "description": path}),
        &DesignKeys::default(),
    );
    assert_eq!(
        text,
        r#"{"description":"tenant-1/document-2/face.png","logo_url":"document:face.png","url":"document:face.png"}"#
    );
}

/// A row of the event, with the fields a test is about.
fn row<T: serde::de::DeserializeOwned>(id: &str, fields: Value) -> T {
    let mut row = json!({
        "id": id,
        "tenant_id": "t",
        "election_event_id": "ev",
        "election_id": "e1",
        "name": "A name voters read"
    });
    for (field, value) in fields.as_object().unwrap() {
        row[field.as_str()] = value.clone();
    }
    serde_json::from_value(row).unwrap()
}

fn event_keys() -> DesignKeys {
    DesignKeys::of_entities(
        &[row("a1", json!({"name": "North"}))],
        &[row("e1", json!({"external_id": "officers"}))],
        &[row("c1", json!({"external_id": "president"}))],
        &[row("k1", json!({"external_id": "alice"}))],
    )
    .unwrap()
}

#[test]
fn each_entity_is_keyed_by_what_survives_an_import() {
    let keys = event_keys();
    assert_eq!(keys.key("a1"), Some("North"));
    assert_eq!(keys.key("e1"), Some("officers"));
    assert_eq!(keys.key("unknown"), None);
    assert_eq!(
        written(
            json!({
                "area_id": "a1",
                "election_id": "e1",
                "contest_id": "c1",
                "candidate_id": "k1"
            }),
            &keys
        ),
        r#"{"area_id":"area:North","candidate_id":"candidate:alice","contest_id":"contest:president","election_id":"election:officers"}"#
    );
}

#[test]
fn an_entity_without_its_stable_key_is_named_with_what_it_lacks() {
    let unnamed_area: Area = row("a1", json!({"name": null}));
    let problem =
        DesignKeys::of_entities(&[unnamed_area], &[], &[], &[]).unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("design.no-stable-key"));
    assert_eq!(problem.path, "areas");
    assert_eq!(problem.details["kind"], "area");
    assert_eq!(problem.details["id"], "a1");
    assert!(
        problem.message.contains("area a1 has no name"),
        "{problem:?}"
    );

    let contest: Contest = row("c1", json!({"external_id": null}));
    let problem =
        DesignKeys::of_entities(&[], &[], &[contest], &[]).unwrap_err();
    assert_eq!(problem.details["kind"], "contest");
    assert!(
        problem.message.contains("contest c1 has no external id"),
        "{problem:?}"
    );

    // Blank is as good as absent: nothing could be matched by it.
    let candidate: Candidate = row("k1", json!({"external_id": "  "}));
    let problem =
        DesignKeys::of_entities(&[], &[], &[], &[candidate]).unwrap_err();
    assert_eq!(problem.details["kind"], "candidate");
    assert_eq!(problem.details["id"], "k1");
}

fn style(id: &str, area: &str, election: &str) -> BallotStyle {
    serde_json::from_value(json!({
        "id": id,
        "tenant_id": format!("tenant-of-{id}"),
        "election_event_id": "ev",
        "election_id": election,
        "area_id": area,
        "contests": []
    }))
    .unwrap()
}

#[test]
fn a_style_is_digested_under_its_areas_name_and_its_elections_external_id() {
    let keys = event_keys();
    let digest = ballot_design_digest(&style("s1", "a1", "e1"), &keys).unwrap();
    assert_eq!(digest.area, "North");
    assert_eq!(digest.election, "officers");
    assert_eq!(
        digest,
        ballot_design_digest(&style("s2", "a1", "e1"), &keys).unwrap(),
        "the style's own id and its tenant are not part of the design"
    );
}

#[test]
fn a_style_of_an_area_or_election_the_event_lacks_has_no_digest() {
    let keys = event_keys();
    let problem =
        ballot_design_digest(&style("s1", "a9", "e1"), &keys).unwrap_err();
    assert_eq!(problem.id.as_deref(), Some("design.no-stable-key"));
    assert_eq!(problem.details["kind"], "area");
    assert_eq!(problem.details["id"], "a9");

    let problem =
        ballot_design_digest(&style("s1", "a1", "e9"), &keys).unwrap_err();
    assert_eq!(problem.details["kind"], "election");
    assert_eq!(problem.details["id"], "e9");

    // One style that can't be digested leaves the whole list without digests.
    let styles = [style("s1", "a1", "e1"), style("s2", "a1", "e9")];
    assert_eq!(
        ballot_design_digests(&styles, &keys).unwrap_err().details["id"],
        "e9"
    );
}

#[test]
fn digests_are_listed_by_area_and_then_election() {
    let keys = DesignKeys::of_entities(
        &[
            row("a1", json!({"name": "South"})),
            row("a2", json!({"name": "North"})),
        ],
        &[
            row("e1", json!({"external_id": "officers"})),
            row("e2", json!({"external_id": "auditors"})),
        ],
        &[],
        &[],
    )
    .unwrap();
    let styles = [
        style("s1", "a1", "e1"),
        style("s2", "a2", "e1"),
        style("s3", "a2", "e2"),
    ];
    let listed: Vec<(String, String)> = ballot_design_digests(&styles, &keys)
        .unwrap()
        .into_iter()
        .map(|digest| (digest.area, digest.election))
        .collect();
    assert_eq!(
        listed,
        [
            ("North", "auditors"),
            ("North", "officers"),
            ("South", "officers")
        ]
        .map(|(area, election)| (area.to_string(), election.to_string()))
    );
}

#[test]
fn a_path_outside_a_tenants_documents_is_not_a_bucket_path() {
    assert_eq!(public_file_name("tenant-1/face.png"), None);
    assert_eq!(public_file_name("tenant-1/document-2"), None);
    assert_eq!(public_file_name("face.png"), None);
}

#[test]
fn a_contest_list_that_is_not_a_list_is_hashed_as_it_is() {
    assert_eq!(
        written(
            json!({"contests": null, "candidates": "none"}),
            &president()
        ),
        r#"{"candidates":"none","contests":null}"#
    );
}

#[test]
fn v2_excludes_only_root_event_messaging_and_preserves_v1() {
    let keys = event_keys();
    let base = style("s1", "a1", "e1");
    let digest = |style: &BallotStyle, algorithm| {
        ballot_design_digest_with_algorithm(style, &keys, algorithm).unwrap()
    };
    let v1 = ballot_design_digest(&base, &keys).unwrap();
    let v2 = digest(&base, DesignDigestAlgorithm::V2);
    assert_ne!(v1, v2, "even without messaging, V2 is domain separated");
    assert_eq!(digest(&base, DesignDigestAlgorithm::V1), v1);

    let mut changed = base.clone();
    changed.election_event_annotations = Some(Default::default());
    assert_eq!(digest(&changed, DesignDigestAlgorithm::V2), v2);
    let mut annotations = changed.election_event_annotations.take().unwrap();
    for field in [
        crate::types::messaging::MESSAGING_CONFIG_ANNOTATION,
        "janitor.param.event.messaging_config",
    ] {
        annotations.insert(field.to_string(), "target".to_string());
        changed.election_event_annotations = Some(annotations.clone());
        assert_eq!(digest(&changed, DesignDigestAlgorithm::V2), v2);
        assert_ne!(digest(&changed, DesignDigestAlgorithm::V1), v1);
    }

    annotations
        .insert("voter-facing-annotation".to_string(), "changed".to_string());
    changed.election_event_annotations = Some(annotations);
    assert_ne!(digest(&changed, DesignDigestAlgorithm::V2), v2);

    let mut same_key_elsewhere = serde_json::to_value(&base).unwrap();
    same_key_elsewhere["election_annotations"] =
        json!({"messaging:config": "still ballot design"});
    let changed: BallotStyle =
        serde_json::from_value(same_key_elsewhere).unwrap();
    assert_ne!(digest(&changed, DesignDigestAlgorithm::V2), v2);
}

/// A style as the signed package built it: the event's presentation with the
/// enrollment flag it was approved with.
fn signed_style(
    id: &str,
    area: &str,
    enrollment: Option<Enrollment>,
) -> BallotStyle {
    let mut style = style(id, area, "e1");
    style.election_event_presentation =
        Some(crate::ballot::ElectionEventPresentation {
            enrollment,
            ..Default::default()
        });
    style
}

fn with_enrollment(
    mut style: BallotStyle,
    enrollment: Option<Enrollment>,
) -> BallotStyle {
    style
        .election_event_presentation
        .as_mut()
        .expect("a presentation")
        .enrollment = enrollment;
    style
}

fn approved_of(
    styles: &[BallotStyle],
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
) -> Vec<BallotDesign> {
    versioned(
        &[],
        ballot_design_digests_with_algorithm(styles, keys, algorithm).unwrap(),
    )
}

fn two_area_keys() -> DesignKeys {
    DesignKeys::of_entities(
        &[
            row("a1", json!({"name": "North"})),
            row("a2", json!({"name": "South"})),
        ],
        &[row("e1", json!({"external_id": "officers"}))],
        &[],
        &[],
    )
    .unwrap()
}

#[test]
fn scheduled_enrollment_after_signing_still_matches_the_approved_design() {
    let keys = two_area_keys();
    for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
        for (signed, runtime) in [
            (None, Some(Enrollment::ENABLED)),
            (None, Some(Enrollment::DISABLED)),
            (Some(Enrollment::DISABLED), Some(Enrollment::ENABLED)),
            (Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)),
        ] {
            let signed_styles = [
                signed_style("s1", "a1", signed.clone()),
                signed_style("s2", "a2", signed.clone()),
            ];
            let approved = approved_of(&signed_styles, &keys, algorithm);
            let published: Vec<BallotStyle> = signed_styles
                .iter()
                .cloned()
                .map(|style| with_enrollment(style, runtime.clone()))
                .collect();

            // The digest itself is unchanged: the published style hashes
            // differently from the approved one under either algorithm.
            assert!(!mismatches(
                &approved,
                &ballot_design_digests_with_algorithm(
                    &published, &keys, algorithm
                )
                .unwrap()
            )
            .is_empty());

            let check =
                check_approved_designs(&published, &keys, algorithm, &approved)
                    .unwrap();
            assert!(check.mismatches.is_empty(), "{algorithm:?} {check:?}");
            assert_eq!(
                check.restored,
                Some(RuntimeBaseline {
                    enrollment: signed.clone(),
                    locked_down: None,
                })
            );
            // What the log records is exactly what the manifest approved.
            assert_eq!(
                check.digests.iter().map(|d| &d.sha256).collect::<Vec<_>>(),
                approved.iter().map(|d| &d.sha256).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn an_unchanged_design_needs_nothing_restored() {
    let keys = two_area_keys();
    let styles = [signed_style("s1", "a1", Some(Enrollment::ENABLED))];
    let approved = approved_of(&styles, &keys, DesignDigestAlgorithm::V2);
    let check = check_approved_designs(
        &styles,
        &keys,
        DesignDigestAlgorithm::V2,
        &approved,
    )
    .unwrap();
    assert!(check.mismatches.is_empty());
    assert_eq!(check.restored, None);
}

#[test]
fn an_unsigned_design_edit_is_refused_even_with_enrollment_changed() {
    let keys = two_area_keys();
    for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
        let signed = [signed_style("s1", "a1", None)];
        let approved = approved_of(&signed, &keys, algorithm);

        // Enrollment opened and a voter-facing annotation edited.
        let mut edited =
            with_enrollment(signed[0].clone(), Some(Enrollment::ENABLED));
        edited.election_event_annotations = Some(
            [("voter-facing-annotation".to_string(), "edited".to_string())]
                .into_iter()
                .collect(),
        );
        // Or another presentation field than the enrollment flag.
        let mut other_field = signed[0].clone();
        other_field
            .election_event_presentation
            .as_mut()
            .unwrap()
            .custom_urls = Some(crate::ballot::CustomUrls {
            login: Some("https://elsewhere.invalid".to_string()),
            enrollment: None,
            saml: None,
        });

        for published in [edited, other_field] {
            let as_published = ballot_design_digests_with_algorithm(
                std::slice::from_ref(&published),
                &keys,
                algorithm,
            )
            .unwrap();
            let check = check_approved_designs(
                std::slice::from_ref(&published),
                &keys,
                algorithm,
                &approved,
            )
            .unwrap();
            assert_eq!(check.mismatches.len(), 1, "{algorithm:?}");
            assert_eq!(check.restored, None);
            // Reported as published, not as restored.
            assert_eq!(check.digests, as_published);
            assert_eq!(check.mismatches[0].actual, as_published[0].sha256);
        }
    }
}

#[test]
fn styles_that_need_different_enrollment_flags_are_refused() {
    let keys = two_area_keys();
    let signed = [
        signed_style("s1", "a1", Some(Enrollment::ENABLED)),
        signed_style("s2", "a2", Some(Enrollment::DISABLED)),
    ];
    let approved = approved_of(&signed, &keys, DesignDigestAlgorithm::V2);
    // One event presentation: both styles carry the same runtime flag, and
    // no single signed value restores both.
    let published = [
        with_enrollment(signed[0].clone(), None),
        with_enrollment(signed[1].clone(), None),
    ];
    let check = check_approved_designs(
        &published,
        &keys,
        DesignDigestAlgorithm::V2,
        &approved,
    )
    .unwrap();
    assert_eq!(check.mismatches.len(), 2);
    assert_eq!(check.restored, None);
}

#[test]
fn a_ballot_the_manifest_never_approved_stays_refused() {
    let keys = two_area_keys();
    let approved = approved_of(
        &[signed_style("s1", "a1", None)],
        &keys,
        DesignDigestAlgorithm::V2,
    );
    let published = [
        with_enrollment(
            signed_style("s1", "a1", None),
            Some(Enrollment::ENABLED),
        ),
        signed_style("s2", "a2", Some(Enrollment::ENABLED)),
    ];
    let check = check_approved_designs(
        &published,
        &keys,
        DesignDigestAlgorithm::V2,
        &approved,
    )
    .unwrap();
    assert_eq!(check.restored, None);
    assert!(check.mismatches.iter().any(
        |mismatch| mismatch.area == "South" && mismatch.expected.is_none()
    ));
}

fn with_lockdown(
    mut style: BallotStyle,
    locked_down: Option<LockedDown>,
) -> BallotStyle {
    style
        .election_event_presentation
        .as_mut()
        .expect("a presentation")
        .locked_down = locked_down;
    style
}

#[test]
fn scheduled_lockdown_and_enrollment_after_signing_still_match() {
    let keys = two_area_keys();
    for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
        let signed = [
            signed_style("s1", "a1", None),
            signed_style("s2", "a2", None),
        ];
        let approved = approved_of(&signed, &keys, algorithm);
        // Locked down by the schedule, then enrollment opened.
        let published: Vec<BallotStyle> = signed
            .iter()
            .cloned()
            .map(|style| {
                with_enrollment(
                    with_lockdown(style, Some(LockedDown::LOCKED_DOWN)),
                    Some(Enrollment::ENABLED),
                )
            })
            .collect();
        let check =
            check_approved_designs(&published, &keys, algorithm, &approved)
                .unwrap();
        assert!(check.mismatches.is_empty(), "{algorithm:?} {check:?}");
        assert_eq!(
            check.restored,
            Some(RuntimeBaseline {
                enrollment: None,
                locked_down: None,
            })
        );
        // The comparison works on copies: the styles to publish keep the
        // event's actual lockdown, which the lockdown gate reads.
        for style in &published {
            assert_eq!(
                style
                    .election_event_presentation
                    .as_ref()
                    .unwrap()
                    .locked_down,
                Some(LockedDown::LOCKED_DOWN)
            );
        }
    }
}

#[test]
fn a_lockdown_change_does_not_cover_another_edit() {
    let keys = two_area_keys();
    let signed = [signed_style("s1", "a1", None)];
    let approved = approved_of(&signed, &keys, DesignDigestAlgorithm::V2);
    let mut published =
        with_lockdown(signed[0].clone(), Some(LockedDown::NOT_LOCKED_DOWN));
    published.election_event_presentation.as_mut().unwrap().otp =
        Some(Default::default());
    let check = check_approved_designs(
        std::slice::from_ref(&published),
        &keys,
        DesignDigestAlgorithm::V2,
        &approved,
    )
    .unwrap();
    assert_eq!(check.mismatches.len(), 1);
    assert_eq!(check.restored, None);
    assert!(
        check.mismatches[0]
            .to_string()
            .contains("new configuration revision"),
        "{}",
        check.mismatches[0]
    );
}
