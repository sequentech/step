// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// The realm and the census, in one archive, checked against each other.
///
/// The owner's own example of what cross-checking should be: two artifacts that
/// arrived together, compared where both are in hand. Nothing is stored about what
/// a census *ought* to contain, so there is nothing to keep in step.
#[test]
fn a_census_column_the_realm_never_declared_is_worth_saying() {
    let realm = |names: &[&str]| {
        let attributes: Vec<Value> = names
            .iter()
            .map(|name| serde_json::json!({"name": name}))
            .collect();
        let profile = serde_json::json!({"attributes": attributes}).to_string();
        serde_json::json!({
            "keycloak_event_realm": {
                "components": {
                    "org.keycloak.userprofile.UserProfileProvider": [
                        {"config": {"kc.user.profile.config": [profile]}}
                    ]
                }
            }
        })
    };

    let census = "username,area_name,branch_code\nada,North,B-14\n";
    let named = |document: &Value| -> Vec<String> {
        let mut report = Report::default();
        check_census_against_profile(document, census, &mut report);
        report.problems.into_iter().filter_map(|p| p.id).collect()
    };

    // Declared: nothing to say. This is what the wizard's own build produces, so a
    // check that fired here would fire on every export it writes.
    assert!(named(&realm(&["branch_code"])).is_empty());

    // Not declared: the platform this came from was dropping the column, silently,
    // and somebody can still ask for a better export.
    assert_eq!(
        named(&realm(&["something_else"])),
        vec!["census.column-not-declared".to_string()]
    );

    // `username` and `area_name` are the platform's own and are never declared as
    // custom attributes. Naming them would make the warning worthless, so the
    // sentence has to mention `branch_code` and nothing else.
    let mut report = Report::default();
    check_census_against_profile(&realm(&[]), census, &mut report);
    let said = &report.problems[0].message;
    assert!(said.contains("branch_code"), "{said}");
    assert!(!said.contains("username"), "{said}");
    assert!(!said.contains("area_name"), "{said}");

    // No realm in the export at all is ordinary: there is nothing to compare with.
    assert!(named(&serde_json::json!({})).is_empty());
}

/// An export with no identifier gets one derived from its name.
///
/// **Reported as an import that left the identifier blank.** An export without one
/// is ordinary — the platform keys events by UUID and does not always write the
/// external identifier — and `validate_plan` refuses a plan that has none, so the
/// old warning told somebody to go and invent a slug for a plan that could not be
/// built until they did. The wizard already derives one from the name for a plan
/// started from nothing; this is the same rule at the other door.
#[test]
fn an_export_with_no_identifier_gets_one_from_its_name() {
    let document = serde_json::json!({
        "election_event": {
            "presentation": {"i18n": {"en": {"name": "Union Election 2027"}}}
        }
    });

    let read = plan_from_event(&document).expect("a readable export");
    assert_eq!(read.plan.external_id, "union-election-2027");
    // Said out loud, because the plan now carries a value the file did not — and
    // it decides every generated identifier in the build.
    assert!(read
        .report
        .problems
        .iter()
        .any(|problem| problem.message.contains("derived from its name")));
}

/// And an export that *does* name one keeps it, untouched.
#[test]
fn an_export_that_names_an_identifier_keeps_it() {
    let document = serde_json::json!({
        "election_event": {
            "external_id": "theirs-2027",
            "presentation": {"i18n": {"en": {"name": "Union Election 2027"}}}
        }
    });

    let read = plan_from_event(&document).expect("a readable export");
    assert_eq!(read.plan.external_id, "theirs-2027");
}

/// A name that slugifies to nothing still gets a usable identifier.
#[test]
fn an_export_with_no_name_either_gets_the_fallback() {
    let document = serde_json::json!({"election_event": {}});

    let read = plan_from_event(&document).expect("a readable export");
    assert_eq!(read.plan.external_id, "election-event");
}

/// A plan built rather than deserialised starts at two trustees, not nought.
///
/// **`#[derive(Default)]` and `#[serde(default)]` disagreed.** The derive gave
/// `trustee_threshold: 0` while the serde default gives 2, and every import path
/// builds its plan with `..Blueprint::default()` — so an imported election event
/// arrived asking for a trustee minimum of nought and warning about it on the same
/// screen. `Default` is now defined as the serde defaults, so the two cannot drift.
#[test]
fn a_default_plan_asks_for_two_trustees() {
    assert_eq!(Blueprint::default().trustee_threshold, 2);

    // Through the import door, which is where it was seen.
    let read = plan_from_event(&serde_json::json!({"election_event": {}}))
        .expect("a readable export");
    assert_eq!(read.plan.trustee_threshold, 2);
}

/// An export whose areas carry no identifier gets one derived from each name.
///
/// **Reported as "the area identifier still didn't load, it was empty".** The
/// platform keys areas by UUID and does not always write the external identifier,
/// and every consequence of a blank one is worse than a derived one: `check_areas`
/// refuses the plan, a voter cannot be resolved to an area without it, and since
/// the Areas screen started showing the identifier it is an empty box somebody has
/// to fill in by hand. Same rule as the event's own identifier.
#[test]
fn areas_with_no_identifier_get_one_from_their_names() {
    let document = serde_json::json!({
        "election_event": {"external_id": "union-2027"},
        "elections": [], "contests": [], "candidates": [], "area_contests": [],
        "areas": [
            {"id": "11111111-1111-1111-1111-111111111111", "name": "North Region"},
            {"id": "22222222-2222-2222-2222-222222222222", "name": "South Region"},
        ],
    });

    let read = plan_from_event(&document).expect("a readable export");
    assert_eq!(
        read.plan
            .areas
            .iter()
            .map(|area| area.external_id.as_str())
            .collect::<Vec<_>>(),
        vec!["north-region", "south-region"]
    );
    assert!(read.report.problems.iter().any(|problem| problem
        .message
        .contains("derived from each area's name")));
}

/// Two areas of one name get identifiers that differ.
///
/// `check_unique_identifiers` refuses a build whose areas share one, so deriving
/// the same slug twice would trade a blank field for a refused plan.
#[test]
fn two_areas_of_one_name_get_different_identifiers() {
    let document = serde_json::json!({
        "election_event": {"external_id": "union-2027"},
        "elections": [], "contests": [], "candidates": [], "area_contests": [],
        "areas": [
            {"id": "1", "name": "Local"},
            {"id": "2", "name": "Local"},
            {"id": "3", "name": ""},
        ],
    });

    let read = plan_from_event(&document).expect("a readable export");
    let ids: Vec<&str> = read
        .plan
        .areas
        .iter()
        .map(|area| area.external_id.as_str())
        .collect();
    // And an area with no name at all is named for its row rather than for the
    // plan-wide `election-event` fallback, which says nothing about which one it is.
    assert_eq!(ids, vec!["local", "local-2", "area-3"]);
}

/// An area the export *does* name keeps its identifier, and a child still finds it.
#[test]
fn a_derived_identifier_is_what_a_child_area_points_at() {
    let document = serde_json::json!({
        "election_event": {"external_id": "union-2027"},
        "elections": [], "contests": [], "candidates": [], "area_contests": [],
        "areas": [
            {"id": "outer", "name": "North Region"},
            {"id": "inner", "name": "North Local 1", "parent_id": "outer"},
            {"id": "kept", "name": "South", "external_id": "theirs-south"},
        ],
    });

    let read = plan_from_event(&document).expect("a readable export");
    let areas = &read.plan.areas;
    assert_eq!(areas[0].external_id, "north-region");
    // The parent is resolved through the same map the derivation filled, so the
    // child points at the derived identifier rather than at nothing.
    assert_eq!(areas[1].parent_external_id.as_deref(), Some("north-region"));
    // And an identifier the export gave is untouched.
    assert_eq!(areas[2].external_id, "theirs-south");
}

// -- what does not look like an export -------------------------------------

#[test]
fn json_with_no_election_event_is_refused_with_what_to_open_instead() {
    for document in [
        serde_json::json!({}),
        serde_json::json!({"election_event": "not an object"}),
        serde_json::json!([1, 2]),
    ] {
        let refused = plan_from_event(&document).expect_err("not an export");
        assert_eq!(refused.problems.len(), 1);
        assert!(
            refused.problems[0]
                .message
                .contains("export_election_event"),
            "{}",
            refused.problems[0].message
        );
        assert!(refused.has_errors());
    }
}

/// An export with the awkward parts in it: a blank translation, a contest whose
/// description is only in the flat column, a tally configuration, an area whose
/// parent is missing, and IVR annotations nobody could parse.
fn awkward() -> Value {
    serde_json::json!({
        "election_event": {
            "external_id": "union-2027",
            "presentation": {
                "i18n": {
                    "en": {"name": "Union Election"},
                    "es": {"name": ""},
                    "fr": {"description": "Tous"}
                }
            },
            "annotations": {
                "ivr:config": "{not json",
                "ivr:prompts": "also not json",
                "ivr:phone-number": "   "
            }
        },
        "areas": [
            {"id": "a1", "external_id": "north", "name": "North"},
            {"id": "a2", "external_id": "south", "name": "South",
             "parent_id": "gone"},
            "not an area"
        ],
        "elections": [
            {"id": "e1", "external_id": "officers",
             "presentation": {"i18n": {"en": {"name": "Officers"}}}}
        ],
        "contests": [
            {"id": "c1", "external_id": "president", "election_id": "e1",
             "description": "Elects the president",
             "tally_configuration": {"counting_algorithm": "plurality-at-large"},
             "presentation": {"i18n": {"en": {"name": "President"}}}}
        ],
        "candidates": [
            {"id": "k1", "external_id": "alice", "contest_id": "c1",
             "image_document_id": "photo-alice",
             "presentation": {"i18n": {"en": {"name": "Alice"}}}},
            {"id": "k2", "external_id": "bob", "contest_id": "c1",
             "image_document_id": "photo-bob",
             "presentation": {"i18n": {"en": {"name": "Bob"}}}}
        ],
        "support_materials": [
            {"external_id": "guide", "document_id": "doc-guide", "kind": "PDF",
             "is_hidden": true,
             "presentation": {"i18n": {"en": {"title": "Voter guide"}}}},
            {"external_id": "faq", "document_id": "doc-faq", "kind": "PDF"},
            "not a row"
        ]
    })
}

/// An Admin Portal export: two areas with no `external_id`, a contest linked to
/// one of them, and the fields a round trip used to drop.
fn admin_export() -> Value {
    serde_json::json!({
        "election_event": {
            "id": "event-uuid",
            "external_id": "postqual",
            "encryption_protocol": "WBRAID",
            "annotations": {
                "miru:event-code": "PQ-2026",
                "ivr:phone-number": "+15550100"
            },
            "presentation": {
                "i18n": {"en": {"name": "Postqual", "common.next": "Onward"}},
                "language_conf": {
                    "enabled_language_codes": ["en", "fil"],
                    "default_language_code": "en"
                },
                "audio_instructions_policy": "recorded-or-synthesized",
                "screen_capture_policy": "warn",
                "batch_anonymity_policy": "enabled",
                "receipts": {"checks_period_policy": "enabled"},
                "voter_accessibility_settings_policy": "enabled",
                "materials": {"activated": true, "policy": "show-on-start"}
            }
        },
        "keycloak_event_realm": {
            "realm": "tenant-t-event-event-uuid",
            "supportedLocales": ["en", "fil"],
            "authenticationFlows": [{"alias": "scanovate"}]
        },
        "version": "v11.0.0-rc.3",
        "areas": [
            {
                "id": "north-uuid",
                "name": "North Region",
                "description": "Northern precincts",
                "annotations": {"miru:area-code": "N-1"}
            },
            {"id": "south-uuid", "name": "South Region"}
        ],
        "elections": [{
            "id": "election-uuid",
            "external_id": "president",
            "annotations": {"miru:election-code": "E-1"},
            "presentation": {
                "i18n": {"en": {"name": "President"}},
                "start_screen_title_policy": "election"
            }
        }],
        "contests": [{
            "id": "contest-uuid",
            "election_id": "election-uuid",
            "external_id": "president-contest",
            "max_votes": 1,
            "winning_candidates_num": 1,
            "voting_type": "non-preferential",
            "counting_algorithm": "plurality-at-large",
            "min_votes": 0,
            "is_encrypted": true,
            "annotations": {
                "miru:contest-code": "C-1",
                "ivr:i18n": "{\"en\":{\"prompt\":\"President\"}}"
            },
            "tally_configuration": {"tie_breaking_policy": "random"},
            "presentation": {
                "i18n": {"en": {"name": "President"}},
                "columns": null,
                "max_selections_per_type": null,
                "enable_checkable_lists": "allow-selecting-candidates"
            }
        }],
        "candidates": [{
            "id": "candidate-uuid",
            "contest_id": "contest-uuid",
            "external_id": "ada",
            "annotations": {"miru:candidate-code": "001"},
            "presentation": {"i18n": {"en": {"name": "Ada"}}}
        }],
        "area_contests": [
            {"area_id": "north-uuid", "contest_id": "contest-uuid"}
        ]
    })
}

#[test]
fn a_blank_translation_is_no_translation() {
    let read = plan_from_event(&awkward()).expect("reads");
    assert_eq!(
        read.plan.name.by_language.keys().collect::<Vec<_>>(),
        ["en"],
        "the blank Spanish name is not a name"
    );
    assert_eq!(
        read.plan
            .description
            .by_language
            .get("fr")
            .map(String::as_str),
        Some("Tous")
    );
}

#[test]
fn telephone_annotations_nobody_could_parse_are_no_telephone_configuration() {
    let read = plan_from_event(&awkward()).expect("reads");
    assert!(read.plan.ivr.is_none());
}

#[test]
fn an_area_whose_parent_is_not_in_the_export_comes_back_without_one() {
    let read = plan_from_event(&awkward()).expect("reads");
    assert_eq!(read.plan.areas.len(), 2);
    assert!(read.plan.areas[1].parent_external_id.is_none());
    assert!(read
        .report
        .problems
        .iter()
        .any(|problem| problem.message.contains("`south` names a parent")));
}

#[test]
fn a_contests_description_falls_back_to_the_flat_column() {
    let read = plan_from_event(&awkward()).expect("reads");
    let contest = &read.plan.elections[0].contests[0];
    assert_eq!(
        contest
            .description
            .by_language
            .get("en")
            .map(String::as_str),
        Some("Elects the president")
    );
}

// -- what travels beside the document ---------------------------------------

fn filled(
    beside: &Beside,
) -> (Blueprint, Report, crate::election_config::sources::Sources) {
    let document = awkward();
    let mut read = plan_from_event(&document).expect("reads");
    let mut report = Report::default();
    let sources =
        fill_from_archive(&mut read.plan, &document, beside, &mut report);
    (read.plan, report, sources)
}

#[test]
fn a_photograph_the_archive_lacks_is_named_and_the_rest_are_matched() {
    let (plan, report, _) = filled(&Beside {
        voters: None,
        files: vec![
            // The platform's tempfile prefix, which is why the match is unanchored.
            (
                "images/enGgihs9azd5document_photo-alice_alice.jpg".to_string(),
                vec![1, 2, 3],
            ),
            // The right marker in the wrong folder is not a photograph.
            ("elsewhere/document_photo-bob_bob.jpg".to_string(), vec![4]),
        ],
    });

    let candidates = &plan.elections[0].contests[0].candidates;
    let alice = candidates[0].image.as_ref().expect("alice's photograph");
    assert_eq!(alice.file_name, "alice.jpg");
    assert_eq!(alice.bytes, vec![1, 2, 3]);
    assert!(candidates[1].image.is_none());

    let said = report
        .problems
        .iter()
        .find(|problem| problem.path == "elections")
        .expect("the missing one is named");
    assert!(said.message.contains("a candidate"), "{}", said.message);
    assert!(said.message.contains("bob"), "{}", said.message);
}

#[test]
fn several_missing_photographs_are_counted() {
    let (_, report, _) = filled(&Beside::default());
    let said = report
        .problems
        .iter()
        .find(|problem| problem.path == "elections")
        .expect("both are named");
    assert!(said.message.contains("2 candidates"), "{}", said.message);
    assert!(said.message.contains("alice, bob"), "{}", said.message);
}

#[test]
fn support_material_is_read_with_its_file_or_named_as_missing() {
    let (plan, report, _) = filled(&Beside {
        voters: None,
        files: vec![(
            "export_S3_files/xyz_document_doc-guide_guide.pdf".to_string(),
            b"%PDF".to_vec(),
        )],
    });

    assert_eq!(
        plan.materials.len(),
        2,
        "the row that is not one is skipped"
    );
    let guide = &plan.materials[0];
    assert_eq!(guide.external_id, "guide");
    assert_eq!(guide.file_name, "guide.pdf");
    assert_eq!(guide.bytes, b"%PDF".to_vec());
    assert_eq!(guide.kind, "PDF");
    assert!(guide.is_hidden);
    assert_eq!(
        guide.title.by_language.get("en").map(String::as_str),
        Some("Voter guide")
    );
    let faq = &plan.materials[1];
    assert_eq!(faq.file_name, "");
    assert!(faq.bytes.is_empty());
    assert!(!faq.is_hidden);

    let said = report
        .problems
        .iter()
        .find(|problem| problem.path == "materials")
        .expect("the missing one is named");
    assert!(said.message.ends_with(": faq"), "{}", said.message);
}

#[test]
fn a_census_that_cannot_be_read_leaves_the_plan_with_nobody_and_says_so() {
    for (csv, fragment) in [
        ("", "could not be read"),
        ("email,first_name\na@b.org,Ada\n", "username"),
    ] {
        let (_, report, sources) = filled(&Beside {
            voters: Some(csv.to_string()),
            files: Vec::new(),
        });
        assert!(sources.census.is_none(), "{csv:?}");
        assert!(
            report
                .problems
                .iter()
                .any(|problem| problem.path == "voters"
                    && problem.message.contains(fragment)),
            "{csv:?}: {report}"
        );
    }
}

#[test]
fn a_census_from_the_export_resolves_areas_by_name_and_keeps_its_own_columns() {
    let (_, _, sources) = filled(&Beside {
        voters: Some(
            "username,email,area_name,id,branch\nada,a@b.org,North,7,west\ngrace,,Atlantis,8,\n"
                .to_string(),
        ),
        files: Vec::new(),
    });
    let census = sources.census.expect("a census");
    census.rewind().unwrap();
    let voters = census.next_batch(10).unwrap();
    assert_eq!(voters.len(), 2);
    assert_eq!(voters[0].area_external_id, "north");
    assert_eq!(
        voters[0].extra.get("branch").map(String::as_str),
        Some("west")
    );
    assert!(!voters[0].extra.contains_key("id"));
    // Kept as written so validation can point at it.
    assert_eq!(voters[1].area_external_id, "Atlantis");
    assert!(voters[1].extra.is_empty(), "a blank cell is not a value");
}

#[test]
fn a_realm_profile_in_an_unexpected_shape_is_nothing_to_compare_with() {
    let census = "username,branch_code\nada,B-14\n";
    let with_config = |config: Value| {
        serde_json::json!({
            "keycloak_event_realm": {
                "components": {
                    "org.keycloak.userprofile.UserProfileProvider": [
                        {"config": {"kc.user.profile.config": config}}
                    ]
                }
            }
        })
    };
    let said = |document: &Value, csv: &str| {
        let mut report = Report::default();
        check_census_against_profile(document, csv, &mut report);
        report.problems.len()
    };

    // A bare string rather than a one-element list is read the same way.
    let profile =
        serde_json::json!({"attributes": [{"name": "other"}]}).to_string();
    assert_eq!(said(&with_config(Value::String(profile)), census), 1);
    // Anything else is not a profile.
    assert_eq!(said(&with_config(serde_json::json!(42)), census), 0);
    // Nor is a string that is not JSON.
    assert_eq!(said(&with_config(serde_json::json!("{nope")), census), 0);
    // And an unreadable census is not this check's to report.
    let profile = serde_json::json!({"attributes": []}).to_string();
    assert_eq!(said(&with_config(Value::String(profile)), ""), 0);
}

#[test]
fn two_columns_the_realm_never_declared_are_named_together() {
    let profile = serde_json::json!({"attributes": []}).to_string();
    let document = serde_json::json!({
        "keycloak_event_realm": {
            "components": {
                "org.keycloak.userprofile.UserProfileProvider": [
                    {"config": {"kc.user.profile.config": profile}}
                ]
            }
        }
    });
    let mut report = Report::default();
    check_census_against_profile(
        &document,
        "username,branch,seniority\nada,w,3\n",
        &mut report,
    );
    let said = &report.problems[0].message;
    assert!(said.contains("columns"), "{said}");
    assert!(said.contains("dropping them: branch, seniority"), "{said}");
}

fn first_contest(plan: &Blueprint) -> &PlannedContest {
    &plan.elections[0].contests[0]
}

fn annotation<'a>(
    annotations: &'a BTreeMap<String, String>,
    key: &str,
) -> Option<&'a str> {
    annotations.get(key).map(String::as_str)
}

/// A contest names the area by the identifier `areas()` derived.
///
/// **Reported as "Contest area unknown — nothing has the identifier ''".** The
/// areas got a derived identifier and the contests were linked through the
/// export's own, which an Admin Portal export never writes — so every contest
/// served an area called nothing.
#[test]
fn a_contest_serves_the_area_by_its_derived_identifier() {
    let read = plan_from_event(&admin_export()).expect("a readable export");
    assert_eq!(first_contest(&read.plan).areas, vec!["north-region"]);
}

/// A `null` in a contest's presentation does not wipe out its other rules.
///
/// An Admin Portal export writes `columns: null` and
/// `max_selections_per_type: null`, which no `Layout` accepts — and one refused
/// key used to turn the whole contest into the defaults, so a random tie-break
/// came back as external-procedure and checkable lists came back disabled.
#[test]
fn a_null_in_a_contest_keeps_the_rules_beside_it() {
    let read = plan_from_event(&admin_export()).expect("a readable export");
    let overrides = &first_contest(&read.plan).overrides;
    assert_eq!(
        overrides.tally.tie_breaking_policy.as_deref(),
        Some("random")
    );
    assert_eq!(
        overrides.layout.enable_checkable_lists.as_deref(),
        Some("allow-selecting-candidates")
    );
}

/// A contest's ballot rules come back, under the names the export gives them.
///
/// The export writes `over_vote_policy`; `Policies` calls the field
/// `over_vote`. Read as one bag, the rule was ignored and every imported contest
/// came back on the defaults.
#[test]
fn a_contests_ballot_rules_come_back() {
    let mut document = admin_export();
    document["contests"][0]["presentation"]["over_vote_policy"] =
        serde_json::json!("allowed");
    document["contests"][0]["presentation"]["candidates_order"] =
        serde_json::json!("random");

    let read = plan_from_event(&document).expect("a readable export");
    let policies = &first_contest(&read.plan).overrides.policies;
    assert_eq!(
        policies.over_vote,
        Some(super::super::policy::OverVote::Allowed)
    );
    assert_eq!(
        policies.candidates_order,
        Some(super::super::policy::CandidatesOrder::Random)
    );
}

/// A tie-break override alone survives saving the plan.
///
/// `TallyPatch::is_empty` did not look at it, so `skip_serializing_if` dropped
/// a contest's overrides whenever the tie-break was the only one.
#[test]
fn a_tie_break_override_alone_survives_saving_the_plan() {
    let contest = PlannedContest {
        external_id: "c".to_string(),
        overrides: Overrides {
            tally: super::super::policy::TallyPatch {
                tie_breaking_policy: Some("random".to_string()),
                ..Default::default()
            },
            ..Default::default()
        },
        ..PlannedContest::default()
    };
    let saved = serde_json::to_value(&contest).unwrap();
    let back: PlannedContest = serde_json::from_value(saved).unwrap();
    assert_eq!(
        back.overrides.tally.tie_breaking_policy.as_deref(),
        Some("random")
    );
}

/// Every entity's annotations come back, except the ones the plan models.
///
/// COMELEC's Miru transmission reads `miru:*` keys, and nothing in a plan
/// carried them. The IVR keys stay out because the plan already has fields for
/// them and writes them again.
#[test]
fn annotations_come_back_on_every_entity() {
    let read = plan_from_event(&admin_export()).expect("a readable export");
    let plan = &read.plan;
    let contest = first_contest(plan);

    assert_eq!(
        annotation(&plan.annotations, "miru:event-code"),
        Some("PQ-2026")
    );
    assert!(!plan.annotations.contains_key("ivr:phone-number"));
    assert_eq!(
        annotation(&plan.elections[0].annotations, "miru:election-code"),
        Some("E-1")
    );
    assert_eq!(
        annotation(&contest.annotations, "miru:contest-code"),
        Some("C-1")
    );
    assert!(!contest.annotations.contains_key("ivr:i18n"));
    assert_eq!(
        annotation(&contest.candidates[0].annotations, "miru:candidate-code"),
        Some("001")
    );
    assert_eq!(
        annotation(&plan.areas[0].annotations, "miru:area-code"),
        Some("N-1")
    );
    assert!(plan.areas[1].annotations.is_empty());
}

/// The fields a rebuild used to reset to the template's values.
#[test]
fn the_protocol_and_the_titles_come_back() {
    let read = plan_from_event(&admin_export()).expect("a readable export");
    let plan = &read.plan;
    assert_eq!(plan.encryption_protocol.as_deref(), Some("WBRAID"));
    assert_eq!(plan.areas[0].description, "Northern precincts");
    assert_eq!(plan.elections[0].start_screen_title_policy, "election");
    assert_eq!(plan.materials_activated, Some(true));
    assert_eq!(
        plan.i18n
            .get("en")
            .and_then(|keys| keys.get("common.next"))
            .map(String::as_str),
        Some("Onward")
    );
    // The event's name is a field of its own, not a wording override.
    assert!(!plan
        .i18n
        .get("en")
        .is_some_and(|keys| keys.contains_key("name")));
}

/// The export's event row and realm become the plan's base export.
///
/// That is what carries the presentation rules the plan has no field for and
/// the realm's own flows and locales, through the mechanism `build` already has
/// for a base export. What the plan *does* model is left out of it, so an edit
/// made in the wizard is not quietly undone by the base.
#[test]
fn the_export_becomes_the_plans_base() {
    let read = plan_from_event(&admin_export()).expect("a readable export");
    let base = read.plan.base_export.expect("a base export");

    assert_eq!(
        base.pointer("/keycloak_event_realm/authenticationFlows/0/alias"),
        Some(&serde_json::json!("scanovate"))
    );
    assert_eq!(
        base.pointer(
            "/election_event/presentation/receipts/checks_period_policy"
        ),
        Some(&serde_json::json!("enabled"))
    );
    // Kept, because `build_realm` swaps it out of the realm's URLs.
    assert_eq!(
        base.pointer("/election_event/id"),
        Some(&serde_json::json!("event-uuid"))
    );
    assert_eq!(
        base.get("version"),
        Some(&serde_json::json!("v11.0.0-rc.3"))
    );
    assert!(base.pointer("/election_event/annotations").is_none());
    assert!(base.pointer("/election_event/description").is_none());
    assert!(base.pointer("/election_event/presentation/i18n").is_none());
    // Per-entity rows are not a base: `build` would spread the first of each
    // over all of them.
    assert!(base.get("contests").is_none());
}

/// What a plan read from an Admin Portal export builds back into.
///
/// The round trip the report was about: import, rebuild, re-import. Built the
/// way `compile_plan` builds, minus the plan validator — an export carries no
/// trustees or contacts, and that is said elsewhere.
#[test]
fn an_admin_export_rebuilds_with_what_it_carried() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    let plan = plan_from_event(&admin_export())
        .expect("a readable export")
        .plan;
    let sources = Sources::from_plan(&plan);
    let workbook = super::super::architect::to_workbook(&plan, &sources)
        .expect("the plan compiles to rows");
    let options = BuildOptions {
        base_export: plan.base_export.clone(),
        ..BuildOptions::default()
    };
    let bundle = match build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &options,
        &sources,
    ) {
        Ok(bundle) => bundle,
        Err(report) => panic!("expected a clean build, got:\n{report}"),
    };
    let export = &bundle.export;
    let at = |pointer: &str| export.pointer(pointer).cloned();
    let said = |text: &str| Some(serde_json::json!(text));

    let event = "/election_event";
    assert_eq!(at(&format!("{event}/encryption_protocol")), said("WBRAID"));
    assert_eq!(
        at(&format!("{event}/annotations/miru:event-code")),
        said("PQ-2026")
    );
    // The IVR key went through its own field and came back as itself.
    assert_eq!(
        at(&format!("{event}/annotations/ivr:phone-number")),
        said("+15550100")
    );
    for (path, value) in [
        ("audio_instructions_policy", "recorded-or-synthesized"),
        // The event's own value, not the template's default.
        ("screen_capture_policy", "warn"),
        ("batch_anonymity_policy", "enabled"),
        ("receipts/checks_period_policy", "enabled"),
        ("voter_accessibility_settings_policy", "enabled"),
        ("materials/policy", "show-on-start"),
        ("i18n/en/common.next", "Onward"),
    ] {
        assert_eq!(
            at(&format!("{event}/presentation/{path}")),
            said(value),
            "{path}"
        );
    }
    assert_eq!(
        at(&format!("{event}/presentation/materials/activated")),
        Some(serde_json::json!(true))
    );

    // The platform that exported it can import it back.
    assert_eq!(at("/version"), said("v11.0.0-rc.3"));

    assert_eq!(
        at("/elections/0/annotations/miru:election-code"),
        said("E-1")
    );
    assert_eq!(
        at("/elections/0/presentation/start_screen_title_policy"),
        said("election")
    );

    assert_eq!(at("/contests/0/annotations/miru:contest-code"), said("C-1"));
    assert_eq!(
        at("/contests/0/annotations/ivr:i18n"),
        said("{\"en\":{\"prompt\":\"President\"}}")
    );
    assert_eq!(
        at("/contests/0/tally_configuration/tie_breaking_policy"),
        said("random")
    );
    assert_eq!(
        at("/contests/0/presentation/enable_checkable_lists"),
        said("allow-selecting-candidates")
    );

    assert_eq!(
        at("/candidates/0/annotations/miru:candidate-code"),
        said("001")
    );

    assert_eq!(at("/areas/0/annotations/miru:area-code"), said("N-1"));
    assert_eq!(at("/areas/0/description"), said("Northern precincts"));
    // The contest is linked to the area the export linked it to.
    let north = at("/areas/0/id");
    assert!(north.is_some());
    assert_eq!(at("/area_contests/0/area_id"), north);

    // The realm is the export's, patched rather than replaced.
    assert_eq!(
        at("/keycloak_event_realm/authenticationFlows/0/alias"),
        said("scanovate")
    );
    // The login page's languages follow the event's, as on any build.
    assert_eq!(
        at("/keycloak_event_realm/supportedLocales"),
        Some(serde_json::json!(["en", "fil"]))
    );
}

/// A caller already holding an authorized export must not lose its credential.
#[test]
fn the_supplied_liveness_secret_is_preserved_without_diagnostic_values() {
    let export = scanovate_export("synthetic-secret-not-for-diagnostics");
    let read = plan_from_event(&export).expect("a readable export");
    assert_eq!(
        read.plan.base_export.as_ref().unwrap()["keycloak_event_realm"],
        export["keycloak_event_realm"]
    );
    assert!(
        !format!("{:?}", read).contains("synthetic-secret-not-for-diagnostics")
    );
    assert!(!read
        .report
        .to_string()
        .contains("synthetic-secret-not-for-diagnostics"));
    assert!(read
        .report
        .problems
        .iter()
        .any(|problem| problem.id.as_deref()
            == Some("scanovate.credentials-included")));
}

fn scanovate_export(secret: &str) -> Value {
    let mut export = admin_export();
    export["keycloak_event_realm"] = serde_json::json!({
        "realm": "tenant-test-event-event-uuid",
        "authenticationFlows": [{"authenticationExecutions": [{
            "authenticator": "scanovate-authenticator",
            "authenticatorConfig": "custom-enrollment"
        }]}],
        "authenticatorConfig": [{"id": "config-id", "alias": "custom-enrollment", "config": {
            "liveness-secret": secret,
            "liveness-url": "https://biometric.example.test/event-uuid/biometric",
            "face-match-url": "https://match.example.test/event-uuid",
            "face-match-min-similarity": "{\"passport\":0.81}",
            "document-liveness-url": "https://document.example.test/event-uuid",
            "document-liveness-pipelines": "default-sr,default-dm",
            "document-liveness-calibration": "REGULAR",
            "document-liveness-min-probability": "0.75",
            "ocr-types": "{\"passport\":\"passport\"}",
            "attributes-to-validate": "{\"passport\":[]}",
            "attributes-to-store": "{\"passport\":[]}",
            "max-attempts": "4",
            "holding-photo": "NONE",
            "liveness-result-wait-seconds": "21",
            "video-seconds": "7",
            "doc-id-type": "sequent.read-only.id-card-type",
            "user-status": "sequent.read-only.id-card-number-validated",
            "future-setting": "event-uuid"
        }}],
        "clients": [{"clientId": "voting-portal", "rootUrl": "https://vote.example.test/event-uuid"}]
    });
    export
}

#[test]
fn masked_scanovate_exports_are_refused_without_printing_settings() {
    for mask in ["*****", "**********", "  **********  "] {
        let mut export = scanovate_export(mask);
        export["keycloak_event_realm"]["authenticatorConfig"][0]["config"]
            ["future-setting"] =
            serde_json::json!("synthetic-secret-not-for-diagnostics");
        let report = plan_from_event(&export).unwrap_err();
        assert!(report.problems.iter().any(|problem| problem.id.as_deref()
            == Some("file.masked-integration-secret")));
        assert!(!report
            .to_string()
            .contains("synthetic-secret-not-for-diagnostics"));
    }
}

#[cfg(feature = "election_config_xlsx")]
#[test]
fn all_scanovate_settings_survive_an_actual_excel_round_trip() {
    use crate::election_config::{
        architect::to_workbook,
        build::{build, BuildOptions},
        plan_from_workbook::plan_from_workbook,
        render::TemplateSet,
        sources::Sources,
        xlsx::read_xlsx,
        xlsx_write::write_xlsx,
    };
    for secret in [
        "  synthetic-secret-event-uuid  ",
        "000123",
        "true",
        "{\"k\":1}",
        "=not-a-formula",
    ] {
        let mut export = scanovate_export(secret);
        // A nonstandard realm name cannot supply the original event identifier.
        // The companion Parameters row must retain that provenance instead.
        export["keycloak_event_realm"]["realm"] =
            serde_json::json!("custom-realm");
        // Exercise continuation columns with non-BMP text, not just ASCII bytes.
        export["keycloak_event_realm"]["localizationTexts"] =
            serde_json::json!({"en": {"large": "🗳".repeat(20_000)}});
        let read = plan_from_event(&export).unwrap();
        let workbook = to_workbook(&read.plan, &Sources::default()).unwrap();
        let bytes = write_xlsx(&workbook).unwrap();
        let workbook = read_xlsx(&bytes).unwrap();
        let reopened = plan_from_workbook(&workbook).unwrap();
        let rebuilt = to_workbook(&reopened.plan, &Sources::default()).unwrap();
        let bundle = build(
            &rebuilt,
            &TemplateSet::builtin().unwrap(),
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap();
        let realm = &bundle.export["keycloak_event_realm"];
        assert!(bundle.export["election_event"]["annotations"]
            .get("janitor.param.event.keycloak_event_realm_source_event_id")
            .is_none());
        assert_eq!(
            realm["authenticatorConfig"][0]["config"],
            export["keycloak_event_realm"]["authenticatorConfig"][0]["config"]
        );
        assert_eq!(
            realm["localizationTexts"],
            export["keycloak_event_realm"]["localizationTexts"]
        );
        assert_ne!(
            realm["clients"][0]["rootUrl"],
            export["keycloak_event_realm"]["clients"][0]["rootUrl"]
        );
        for printed in [
            format!("{workbook:?}"),
            format!("{bundle:?}"),
            format!("{:?}", bundle.warnings),
        ] {
            assert!(!printed.contains("synthetic-secret-event-uuid"));
        }
    }
}

/// An export with no realm and an otherwise empty event gives no base.
#[test]
fn a_bare_export_gives_no_base() {
    let read = plan_from_event(&serde_json::json!({"election_event": {}}))
        .expect("a readable export");
    assert!(read.plan.base_export.is_none());
}

#[cfg(all(
    feature = "election_config_archive",
    feature = "election_config_xlsx"
))]
fn restriction_archive(document: &Value, csv: &str) -> Vec<u8> {
    use crate::election_config::archive::{zip, Artifact};
    zip(&[
        Artifact {
            name: "export_election_event-legacy.json".into(),
            bytes: serde_json::to_vec(document).unwrap(),
        },
        Artifact {
            name: "export_voters-legacy.csv".into(),
            bytes: csv.as_bytes().to_vec(),
        },
    ])
    .unwrap()
}

#[cfg(all(
    feature = "election_config_archive",
    feature = "election_config_xlsx"
))]
#[test]
fn legacy_restriction_archive_normalizes_uuids_without_losing_unknown_ids() {
    let mut document = awkward();
    document["elections"][0]["id"] =
        serde_json::json!("d25f0506-5e34-4eca-9368-2ee2f32915d0");
    document["contests"][0]["election_id"] =
        document["elections"][0]["id"].clone();
    // Old builds emitted UUIDs here; canonical external IDs and unknown values
    // must also survive mixed archives without widening any voter's access.
    let bytes = restriction_archive(&document, "username,area_name,authorized-election-ids\nlegacy,North,d25f0506-5e34-4eca-9368-2ee2f32915d0\ncanonical,North,officers\nmixed,North,d25f0506-5e34-4eca-9368-2ee2f32915d0|unknown-election\nblank,North,\n");
    let opened = crate::election_config::open::open(&bytes).unwrap();
    let people = opened
        .sources
        .census
        .as_ref()
        .unwrap()
        .next_batch(10)
        .unwrap();
    assert_eq!(people[0].extra["authorized-election-ids"], "officers");
    assert_eq!(people[1].extra["authorized-election-ids"], "officers");
    assert_eq!(
        people[2].extra["authorized-election-ids"],
        "officers|unknown-election"
    );
    assert!(!people[3].extra.contains_key("authorized-election-ids"));

    let workbook = crate::election_config::architect::to_workbook(
        &opened.plan,
        &opened.sources,
    )
    .unwrap();
    let report = crate::election_config::build::build(
        &workbook,
        &crate::election_config::render::TemplateSet::builtin().unwrap(),
        &crate::election_config::build::BuildOptions::default(),
        &opened.sources,
    )
    .unwrap_err();
    assert!(report
        .errors()
        .any(|problem| problem.code == Code::DanglingReference
            && problem.message.contains("unknown-election")));
    assert!(!report
        .errors()
        .any(|problem| problem.code == Code::DanglingReference
            && problem.message.contains("d25f0506")));
}

#[cfg(all(
    feature = "election_config_archive",
    feature = "election_config_xlsx"
))]
#[test]
fn legacy_restriction_archive_rejects_ambiguous_election_identifiers() {
    for second in [
        serde_json::json!({"id": "e1", "external_id": "other"}),
        serde_json::json!({"id": "e2", "external_id": "e1"}),
    ] {
        let mut document = awkward();
        document["elections"].as_array_mut().unwrap().push(second);
        let bytes = restriction_archive(
            &document,
            "username,area_name,authorized-election-ids\nada,North,e1\n",
        );
        let report = crate::election_config::open::open(&bytes).unwrap_err();
        assert!(report
            .errors()
            .any(|problem| problem.code == Code::DuplicateId
                && problem.path.contains("authorized-election-ids")));
    }
}

#[cfg(all(
    feature = "election_config_archive",
    feature = "election_config_xlsx"
))]
#[test]
fn legacy_restriction_archive_rejects_malformed_lists_before_normalizing() {
    for raw in ["||", "officers|", "|officers", "officers||"] {
        let bytes = restriction_archive(
            &awkward(),
            &format!(
                "username,area_name,authorized-election-ids\nada,North,{raw}\n"
            ),
        );
        let report = crate::election_config::open::open(&bytes).unwrap_err();
        assert!(
            report
                .errors()
                .any(|problem| problem.code == Code::InvalidValue
                    && problem.path.contains("authorized-election-ids")),
            "{raw}: {report:?}"
        );
    }
}

/// A reopened event keeps the identity mode it was created with. One that
/// names none predates the setting and is voter-id, as the platform reads it;
/// the pseudonym default is only for new configurations.
#[test]
fn a_reopened_event_keeps_its_ballot_identity() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    for (named, expected) in [
        (Some("voter-id"), "voter-id"),
        (Some("pseudonym"), "pseudonym"),
        (None, "voter-id"),
    ] {
        let mut export = admin_export();
        if let Some(named) = named {
            export["election_event"]["presentation"]["ballot_identity"] =
                serde_json::json!(named);
        }
        let plan = plan_from_event(&export).expect("a readable export").plan;
        let sources = Sources::from_plan(&plan);
        let workbook = super::super::architect::to_workbook(&plan, &sources)
            .expect("the plan compiles to rows");
        let options = BuildOptions {
            base_export: plan.base_export.clone(),
            ..BuildOptions::default()
        };
        let bundle = build(
            &workbook,
            &TemplateSet::builtin().unwrap(),
            &options,
            &sources,
        )
        .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
        assert_eq!(
            bundle.export["election_event"]["presentation"]["ballot_identity"],
            serde_json::json!(expected),
            "{named:?}"
        );
    }
}

/// A reopened event keeps its screen-capture deterrents, and one that names
/// none predates them and stays without: the template's default is only for
/// new configurations.
#[test]
fn a_reopened_event_keeps_its_screen_capture_policy() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    for (named, expected) in [
        (Some(serde_json::json!("warn")), "warn"),
        (Some(serde_json::json!("warn-and-mask")), "warn-and-mask"),
        (Some(serde_json::json!("disabled")), "disabled"),
        (Some(serde_json::json!(null)), "disabled"),
        (Some(serde_json::json!("  ")), "disabled"),
        (None, "disabled"),
    ] {
        let mut export = admin_export();
        let presentation = export["election_event"]["presentation"]
            .as_object_mut()
            .expect("the export's presentation");
        presentation.remove("screen_capture_policy");
        if let Some(named) = named.clone() {
            presentation.insert("screen_capture_policy".to_string(), named);
        }
        let plan = plan_from_event(&export).expect("a readable export").plan;
        assert_eq!(
            plan.columns["presentation.screen_capture_policy"],
            serde_json::json!(expected),
            "{named:?}"
        );
        for base_export in [plan.base_export.clone(), None] {
            let sources = Sources::from_plan(&plan);
            let workbook =
                super::super::architect::to_workbook(&plan, &sources)
                    .expect("the plan compiles to rows");
            let options = BuildOptions {
                base_export,
                ..BuildOptions::default()
            };
            let bundle = build(
                &workbook,
                &TemplateSet::builtin().unwrap(),
                &options,
                &sources,
            )
            .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
            assert_eq!(
                bundle.export["election_event"]["presentation"]
                    ["screen_capture_policy"],
                serde_json::json!(expected),
                "{named:?}"
            );
        }
    }
}

/// The author can still change a reopened legacy event's mode on purpose.
#[test]
fn a_plan_column_outranks_a_reopened_legacy_events_ballot_identity() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    let mut plan = plan_from_event(&admin_export())
        .expect("a readable export")
        .plan;
    plan.columns.insert(
        "presentation.ballot_identity".to_string(),
        serde_json::json!("pseudonym"),
    );
    let sources = Sources::from_plan(&plan);
    let workbook = super::super::architect::to_workbook(&plan, &sources)
        .expect("the plan compiles to rows");
    let options = BuildOptions {
        base_export: plan.base_export.clone(),
        ..BuildOptions::default()
    };
    let bundle = build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &options,
        &sources,
    )
    .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
    assert_eq!(
        bundle.export["election_event"]["presentation"]["ballot_identity"],
        serde_json::json!("pseudonym")
    );
}

/// A reopened event states its mode on the plan itself, so the mode survives
/// a trip through a workbook, which carries no base export.
#[test]
fn a_reopened_event_states_its_ballot_identity_without_the_base() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;
    use crate::election_config::sources::Sources;

    for (named, expected) in [
        (None, "voter-id"),
        (Some(serde_json::json!(null)), "voter-id"),
        (Some(serde_json::json!("pseudonym")), "pseudonym"),
    ] {
        let mut export = admin_export();
        if let Some(named) = named.clone() {
            export["election_event"]["presentation"]["ballot_identity"] = named;
        }
        let mut plan =
            plan_from_event(&export).expect("a readable export").plan;
        assert_eq!(
            plan.columns["presentation.ballot_identity"],
            serde_json::json!(expected),
            "{named:?}"
        );
        plan.base_export = None;
        let sources = Sources::from_plan(&plan);
        let workbook = super::super::architect::to_workbook(&plan, &sources)
            .expect("the plan compiles to rows");
        let bundle = build(
            &workbook,
            &TemplateSet::builtin().unwrap(),
            &BuildOptions::default(),
            &sources,
        )
        .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
        assert_eq!(
            bundle.export["election_event"]["presentation"]["ballot_identity"],
            serde_json::json!(expected),
            "{named:?}"
        );
    }
}

#[cfg(feature = "election_config_xlsx")]
use crate::election_config::{
    architect::Blueprint, paths::Cell, sheet::Sheet, sources::Sources,
};

/// A legacy event reopened, saved as a real .xlsx and opened again, carries
/// its voter-id mode: through the plan, through the workbook's bytes, and
/// into the build. `parameter` adds a `key`/`value` row to the Parameters
/// sheet, as a hand edit would.
#[cfg(feature = "election_config_xlsx")]
fn legacy_reopened_as_xlsx(parameter: Option<(&str, &str)>) -> Blueprint {
    legacy_reopened_as_xlsx_with(parameter, false)
}

/// `pre_patch` drops the event's `presentation.ballot_identity` column, as a
/// workbook written before the plan stated its mode would lack it.
#[cfg(feature = "election_config_xlsx")]
fn legacy_reopened_as_xlsx_with(
    parameter: Option<(&str, &str)>,
    pre_patch: bool,
) -> Blueprint {
    use crate::election_config::sheet::Workbook;
    let plan = plan_from_event(&admin_export())
        .expect("a readable export")
        .plan;
    let sources = Sources::from_plan(&plan);
    let mut sheets = super::super::architect::to_workbook(&plan, &sources)
        .expect("the plan compiles to rows")
        .sheets()
        .to_vec();
    if pre_patch {
        let event = sheets
            .iter_mut()
            .find(|sheet| sheet.key == "electionevent")
            .expect("an ElectionEvent sheet");
        event
            .headers
            .retain(|header| header != "presentation.ballot_identity");
        for row in &mut event.rows {
            row.cells
                .retain(|(header, _)| header != "presentation.ballot_identity");
        }
        assert!(
            sheets.iter().any(|sheet| sheet.key == "parameters"
                && sheet.rows.iter().any(|row| row.text("key")
                    == Some("keycloak_event_realm_source_event_id"))),
            "the reopened workbook carries the source event marker"
        );
    }
    if let Some((key, value)) = parameter {
        let text = |value: &serde_json::Value| match value {
            serde_json::Value::String(text) => Cell::text(text.clone()),
            other => Cell::text(other.to_string()),
        };
        let mut grid: Vec<Vec<Cell>> =
            vec![vec![Cell::text("key"), Cell::text("value")]];
        if let Some(at) =
            sheets.iter().position(|sheet| sheet.name == "Parameters")
        {
            let existing = sheets.remove(at);
            grid = vec![existing
                .headers
                .iter()
                .map(|h| Cell::text(h.clone()))
                .collect()];
            for row in &existing.rows {
                grid.push(
                    existing
                        .headers
                        .iter()
                        .map(|header| {
                            row.get(header).map(text).unwrap_or(Cell::Blank)
                        })
                        .collect(),
                );
            }
        }
        let headers: Vec<String> = grid[0]
            .iter()
            .map(|cell| match cell {
                Cell::Text(text) => text.clone(),
                _ => String::new(),
            })
            .collect();
        grid.push(
            headers
                .iter()
                .map(|header| match header.as_str() {
                    "key" => Cell::text(key),
                    "value" => Cell::text(value),
                    _ => Cell::Blank,
                })
                .collect(),
        );
        sheets.push(Sheet::from_grid("Parameters", &grid).unwrap());
    }
    let bytes = crate::election_config::xlsx_write::write_xlsx(
        &Workbook::new(sheets).unwrap(),
    )
    .expect("an .xlsx");
    crate::election_config::open::open_named(&bytes, Some("reopened.xlsx"))
        .unwrap_or_else(|report| panic!("the .xlsx opens:\n{report}"))
        .plan
}

#[cfg(feature = "election_config_xlsx")]
#[test]
fn a_legacy_event_keeps_voter_id_through_a_real_xlsx_round_trip() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;

    let plan = legacy_reopened_as_xlsx(None);
    assert_eq!(
        plan.columns.get("presentation.ballot_identity"),
        Some(&serde_json::json!("voter-id"))
    );
    let sources = Sources::from_plan(&plan);
    let workbook = super::super::architect::to_workbook(&plan, &sources)
        .expect("the plan compiles to rows");
    let bundle = build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &sources,
    )
    .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
    assert_eq!(
        bundle.export["election_event"]["presentation"]["ballot_identity"],
        serde_json::json!("voter-id")
    );
}

/// A hand-edited workbook the writer refuses carries none of its other
/// unread columns, but it still carries the event's identity mode.
#[cfg(feature = "election_config_xlsx")]
#[test]
fn a_workbook_the_writer_refuses_still_keeps_the_events_identity() {
    // The writer refuses an empty field in a dotted realm path.
    let plan = legacy_reopened_as_xlsx(Some((
        "keycloak_event_realm.realm.",
        "source",
    )));
    assert!(
        super::super::architect::to_workbook(&plan, &Sources::from_plan(&plan))
            .is_err(),
        "the fixture must make the writer refuse the plan"
    );
    assert_eq!(
        plan.columns.get("presentation.ballot_identity"),
        Some(&serde_json::json!("voter-id"))
    );
}

/// A workbook written from a reopened legacy event before the plan stated its
/// mode has no identity column and no base export. Its source event marker
/// keeps it voter-id: it is an existing event, not a new configuration.
#[cfg(feature = "election_config_xlsx")]
#[test]
fn a_workbook_written_before_the_mode_was_stated_stays_voter_id() {
    use crate::election_config::build::{build, BuildOptions};
    use crate::election_config::render::TemplateSet;

    let plan = legacy_reopened_as_xlsx_with(None, true);
    assert_eq!(plan.columns.get("presentation.ballot_identity"), None);
    let sources = Sources::from_plan(&plan);
    let workbook = super::super::architect::to_workbook(&plan, &sources)
        .expect("the plan compiles to rows");
    let bundle = build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &sources,
    )
    .unwrap_or_else(|report| panic!("a clean build:\n{report}"));
    assert_eq!(
        bundle.export["election_event"]["presentation"]["ballot_identity"],
        serde_json::json!("voter-id")
    );
}
