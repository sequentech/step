// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::approval_matrix::evaluate::MatrixSource;
use crate::services::approval_matrix::{ApprovalMatrix, RuleOutcome};
use serde_json::json;

const SEARCH: &str = "firstName,middleName,lastName,dateOfBirth,embassy";

fn annotations(identity: Option<&str>) -> ApplicationAnnotations {
    serde_json::from_value(json!({
        "session_id": null,
        "credentials": null,
        "verified_by": null,
        "rejection_reason": null,
        "rejection_message": null,
        "search-attributes": SEARCH,
        "unset-attributes": "email",
        "update-attributes": "email",
        "identity-method": identity,
        "mismatches": null,
        "fields_match": null,
        "manual_verify_reason": null,
    }))
    .unwrap()
}

fn applicant(card_type: Option<&str>) -> HashMap<String, String> {
    let mut data: HashMap<String, String> = [
        ("firstName", "Juan Carlos"),
        ("middleName", "Santos"),
        ("lastName", "Dela Cruz"),
        ("dateOfBirth", "1990-01-01"),
        ("embassy", "Tokyo PE"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()))
    .collect();
    if let Some(card_type) = card_type {
        data.insert(ID_CARD_TYPE_FIELD.to_string(), card_type.to_string());
    }
    data
}

fn registry_voter(id: &str, changes: &[(&str, &str)]) -> User {
    let mut values = applicant(None);
    for (key, value) in changes {
        values.insert(key.to_string(), value.to_string());
    }
    let attributes = ["middleName", "dateOfBirth", "embassy"]
        .iter()
        .filter_map(|key| Some((key.to_string(), vec![values.get(*key)?.clone()])))
        .collect();
    User {
        id: Some(id.to_string()),
        email: values.get("email").cloned(),
        username: Some(format!("voter-{id}")),
        first_name: values.get("firstName").cloned(),
        last_name: values.get("lastName").cloned(),
        attributes: Some(attributes),
        ..Default::default()
    }
}

fn built_in() -> MatrixVersion {
    MatrixVersion::built_in(SEARCH.split(',').map(str::to_string).collect())
}

fn verify(
    users: Vec<User>,
    matrix: &MatrixVersion,
    identity: Option<&str>,
    card_type: Option<&str>,
) -> (ApplicationVerificationResult, DecisionRecord) {
    automatic_verification(users, matrix, &annotations(identity), &applicant(card_type)).unwrap()
}

#[test]
fn a_voter_whose_fields_match_is_accepted() {
    let (result, decision) = verify(
        vec![registry_voter("a", &[("firstName", "JUAN-CARLOS")])],
        &built_in(),
        None,
        Some("philippinePassport"),
    );

    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(result.application_type, ApplicationType::AUTOMATIC);
    assert_eq!(result.user_id, Some("a".to_string()));
    assert_eq!(result.username, "voter-a");
    assert_eq!(result.mismatches, Some(0));
    assert_eq!(result.rejection_reason, None);
    assert_eq!(result.manual_verify_reason, None);
    assert_eq!(decision.rule, Some(3));
    assert_eq!(decision.matrix_version, 1);
    assert_eq!(decision.matrix_source, MatrixSource::BUILT_IN);
    assert_eq!(
        decision.inputs.valid_id.as_deref(),
        Some("philippinePassport")
    );
}

#[test]
fn one_mismatch_goes_to_manual_review_with_its_field() {
    let (result, decision) = verify(
        vec![registry_voter("a", &[("dateOfBirth", "1991-01-01")])],
        &built_in(),
        None,
        None,
    );

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(result.application_type, ApplicationType::MANUAL);
    assert_eq!(result.user_id, None);
    assert_eq!(result.username, "");
    assert_eq!(result.mismatches, Some(1));
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::NO_VOTER)
    );
    assert_eq!(
        result.manual_verify_reason.as_deref(),
        Some("Mismatch at Date Of Birth")
    );
    assert_eq!(
        result.fields_match.unwrap().get("dateOfBirth"),
        Some(&false)
    );
    assert_eq!(decision.rule, Some(5));
}

/// The registry voter with one more attribute.
fn with_attribute(mut voter: User, name: &str, value: &str) -> User {
    voter
        .attributes
        .get_or_insert_with(HashMap::new)
        .insert(name.to_string(), vec![value.to_string()]);
    voter
}

fn assert_rejected_as_already_enrolled(
    result: ApplicationVerificationResult,
    decision: DecisionRecord,
) {
    assert_eq!(result.application_status, ApplicationStatus::REJECTED);
    assert_eq!(result.application_type, ApplicationType::AUTOMATIC);
    assert_eq!(result.user_id, Some("a".to_string()));
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::ALREADY_APPROVED)
    );
    assert_eq!(decision.rule, Some(1));
    assert!(decision.inputs.already_enrolled);
}

#[test]
fn a_voter_whose_identity_enrollment_verified_is_rejected_and_named() {
    let voter = with_attribute(registry_voter("a", &[]), VALIDATE_ID_ATTR_NAME, "VERIFIED");
    let (result, decision) = verify(vec![voter], &built_in(), None, None);

    assert_rejected_as_already_enrolled(result, decision);
}

#[test]
fn a_voter_with_an_accepted_application_is_rejected_and_named() {
    let enrolled = HashSet::from(["a".to_string()]);
    let (result, decision) = decide_enrollment(
        vec![registry_voter("a", &[])],
        &enrolled,
        &built_in(),
        &annotations(None),
        &applicant(None),
    )
    .unwrap();

    assert_rejected_as_already_enrolled(result, decision);
}

#[test]
fn contact_details_an_election_manager_typed_do_not_make_a_voter_enrolled() {
    // An email and a mobile number are attributes enrollment fills in, but
    // an election manager can type them on a voter who never enrolled.
    let voter = with_attribute(
        registry_voter("a", &[("email", "juan@example.com")]),
        "sequent.read-only.mobile-number",
        "+639171234567",
    );
    let (result, decision) = verify(vec![voter], &built_in(), None, None);

    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(result.user_id, Some("a".to_string()));
    assert_eq!(result.rejection_reason, None);
    assert!(!decision.inputs.already_enrolled);
}

#[test]
fn an_enrollment_marker_that_says_no_does_not_make_a_voter_enrolled() {
    for value in ["", "  ", "false", "FALSE", "no", "0"] {
        let voter = with_attribute(registry_voter("a", &[]), VALIDATE_ID_ATTR_NAME, value);
        let (result, decision) = verify(vec![voter], &built_in(), None, None);

        assert_eq!(
            result.application_status,
            ApplicationStatus::ACCEPTED,
            "{value:?}"
        );
        assert!(!decision.inputs.already_enrolled, "{value:?}");
    }
}

#[test]
fn another_voters_accepted_application_does_not_make_a_voter_enrolled() {
    let enrolled = HashSet::from(["b".to_string()]);
    let (result, decision) = decide_enrollment(
        vec![registry_voter("a", &[])],
        &enrolled,
        &built_in(),
        &annotations(None),
        &applicant(None),
    )
    .unwrap();

    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert!(!decision.inputs.already_enrolled);
}

#[test]
fn an_enrolled_voter_whose_details_differ_more_is_not_named() {
    // Rule 1 asks for at most one differing field: with two, the voter
    // enrolled is not the applicant.
    let voter = with_attribute(
        registry_voter("a", &[("dateOfBirth", "1991-01-01"), ("lastName", "Reyes")]),
        VALIDATE_ID_ATTR_NAME,
        "VERIFIED",
    );
    let (result, decision) = verify(vec![voter], &built_in(), None, None);

    assert_ne!(
        result.rejection_reason,
        Some(ApplicationRejectReason::ALREADY_APPROVED)
    );
    assert_ne!(decision.rule, Some(1));
    assert!(decision.inputs.already_enrolled);
}

#[test]
fn no_registry_voter_is_rejected_under_the_reject_policy() {
    // COMELEC Annex B row 3: an identity no voter of the census has is
    // disapproved, with a notice, never sent to manual review.
    let mut with_policy = annotations(None);
    with_policy.no_matching_voter_policy = Some(NoMatchingVoterPolicy::REJECT);
    let (result, decision) =
        automatic_verification(vec![], &built_in(), &with_policy, &applicant(None)).unwrap();

    assert_eq!(result.application_status, ApplicationStatus::REJECTED);
    assert_eq!(result.application_type, ApplicationType::AUTOMATIC);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::NO_VOTER)
    );
    assert_eq!(decision.decision, ApplicationStatus::REJECTED);
}

#[test]
fn no_registry_voter_is_rejected_with_every_field_differing() {
    let (result, decision) = verify(vec![], &built_in(), None, None);

    assert_eq!(result.application_status, ApplicationStatus::REJECTED);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::NO_VOTER)
    );
    assert_eq!(result.mismatches, Some(5));
    let fields_match = result.fields_match.unwrap();
    assert_eq!(fields_match.len(), 5);
    assert!(fields_match.values().all(|is_match| !is_match));
    assert_eq!(result.attributes_unset, None);
    assert_eq!(result.manual_verify_reason, None);
    assert_eq!(decision.rule, None);
    assert!(!decision.inputs.voter_found);
}

#[test]
fn a_manual_entry_goes_to_manual_review_even_when_everything_matches() {
    let (result, decision) = verify(
        vec![registry_voter("a", &[])],
        &built_in(),
        Some("MANUAL_ENTRY"),
        None,
    );

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::IDENTITY_NOT_VERIFIED)
    );
    assert_eq!(result.user_id, None);
    assert_eq!(decision.rule, Some(2));
    assert_eq!(decision.inputs.identity, Some(IdentityMethod::MANUAL_ENTRY));
}

/// The applicant data of an identity document of `card_type`, with its
/// first and middle names.
fn document_applicant(
    card_type: &str,
    first_name: &str,
    middle_name: &str,
) -> HashMap<String, String> {
    let mut data = applicant(Some(card_type));
    data.insert("firstName".to_string(), first_name.to_string());
    data.insert("middleName".to_string(), middle_name.to_string());
    data
}

fn verify_document(
    users: Vec<User>,
    data: &HashMap<String, String>,
) -> (ApplicationVerificationResult, DecisionRecord) {
    automatic_verification(users, &built_in(), &annotations(Some("VERIFIED")), data).unwrap()
}

/// The ID documents enrollment knows, as the applicant data names them.
const ID_DOCUMENTS: [&str; 5] = [
    "philippinePassport",
    "philSysID",
    "seamanBook",
    "driversLicense",
    "iBP",
];

#[test]
fn every_id_document_compares_the_first_and_middle_names_apart() {
    for card_type in ID_DOCUMENTS {
        let (result, decision) = verify_document(
            vec![registry_voter("a", &[])],
            &document_applicant(card_type, "Juan Carlos", "Santos"),
        );

        assert_eq!(
            result.application_status,
            ApplicationStatus::ACCEPTED,
            "{card_type}"
        );
        assert_eq!(decision.rule, Some(3), "{card_type}");
        let fields_match = result.fields_match.unwrap();
        assert_eq!(fields_match.get("firstName"), Some(&true), "{card_type}");
        assert_eq!(fields_match.get("middleName"), Some(&true), "{card_type}");
        assert_eq!(
            fields_match.get("firstName.middleName"),
            None,
            "{card_type}"
        );
        assert_eq!(
            decision.inputs.fields.get("middleName"),
            Some(&FieldMatch::MATCHES),
            "{card_type}"
        );
    }
}

#[test]
fn a_census_middle_name_the_enrollment_lacks_is_one_difference_for_every_id_document() {
    // The census has a middle name, the enrollment has none: one detail
    // differs, so the rules send it to review (rule 5), never accept it as
    // all details matching (rule 3).
    for card_type in ID_DOCUMENTS {
        let (result, decision) = verify_document(
            vec![registry_voter("a", &[])],
            &document_applicant(card_type, "Juan Carlos", ""),
        );

        assert_eq!(
            result.application_status,
            ApplicationStatus::PENDING,
            "{card_type}"
        );
        assert_eq!(result.mismatches, Some(1), "{card_type}");
        assert_eq!(decision.rule, Some(5), "{card_type}");
        assert_eq!(
            decision.inputs.fields.get("firstName"),
            Some(&FieldMatch::MATCHES),
            "{card_type}"
        );
        assert_eq!(
            decision.inputs.fields.get("middleName"),
            Some(&FieldMatch::DIFFERS),
            "{card_type}"
        );
        assert_eq!(
            result.manual_verify_reason.as_deref(),
            Some("Mismatch at Middle Name"),
            "{card_type}"
        );
    }
}

/// A passport read by Scanovate without viz-ocr: the given names of its
/// machine-readable zone in the first name, and no middle name.
fn passport_applicant(given_names: &str) -> HashMap<String, String> {
    let mut data = applicant(Some("philippinePassport"));
    data.insert("firstName".to_string(), given_names.to_string());
    data.remove("middleName");
    data
}

fn verify_passport(
    users: Vec<User>,
    given_names: &str,
) -> (ApplicationVerificationResult, DecisionRecord) {
    verify_document(users, &passport_applicant(given_names))
}

#[test]
fn a_passport_without_the_census_middle_name_is_not_accepted_as_all_matching() {
    // The registry voter has a middle name; the passport's given names are
    // the first name alone. That used to match on the first name alone.
    let (result, decision) = verify_passport(vec![registry_voter("a", &[])], "JUAN CARLOS");

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(result.application_type, ApplicationType::MANUAL);
    assert_eq!(result.mismatches, Some(1));
    assert_eq!(decision.rule, Some(5));
    assert_eq!(decision.matrix_version, 1);
    assert_eq!(
        decision.inputs.fields.get("firstName"),
        Some(&FieldMatch::MATCHES)
    );
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::DIFFERS)
    );
    assert_eq!(decision.inputs.differing, 1);
}

#[test]
fn a_different_middle_name_goes_to_review_for_every_id_document() {
    for card_type in ID_DOCUMENTS {
        let (result, decision) = verify_document(
            vec![registry_voter("a", &[])],
            &document_applicant(card_type, "Juan Carlos", "Reyes"),
        );

        assert_eq!(
            result.application_status,
            ApplicationStatus::PENDING,
            "{card_type}"
        );
        assert_eq!(decision.rule, Some(5), "{card_type}");
        assert_eq!(
            decision.inputs.fields.get("middleName"),
            Some(&FieldMatch::DIFFERS),
            "{card_type}"
        );
    }
}

#[test]
fn no_middle_name_on_either_side_matches_for_every_id_document() {
    for card_type in ID_DOCUMENTS {
        let mut without = registry_voter("a", &[]);
        without.attributes.as_mut().unwrap().remove("middleName");
        for voter in [registry_voter("a", &[("middleName", "")]), without] {
            let (result, decision) = verify_document(
                vec![voter],
                &document_applicant(card_type, "Juan Carlos", ""),
            );

            assert_eq!(
                result.application_status,
                ApplicationStatus::ACCEPTED,
                "{card_type}"
            );
            assert_eq!(decision.rule, Some(3), "{card_type}");
            assert_eq!(
                decision.inputs.fields.get("middleName"),
                Some(&FieldMatch::MATCHES),
                "{card_type}"
            );
        }
    }

    let (result, _) = verify_passport(
        vec![registry_voter("a", &[("middleName", "N/A")])],
        "JUAN CARLOS",
    );
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
}

#[test]
fn a_middle_name_ignores_case_accents_hyphens_and_dots() {
    assert!(middle_names_match(Some("Ana-Maria"), Some("ANA MARIA")));
    assert!(middle_names_match(Some("dela-cruz"), Some("DELA CRUZ")));
    assert!(middle_names_match(Some("Sta. Ana"), Some("STA ANA")));
    assert!(middle_names_match(Some("ibañez"), Some("IBANEZ")));
    assert!(middle_names_match(Some("N.A."), Some("")));
    assert!(!middle_names_match(Some("Ana-Maria"), Some("ANA")));

    for card_type in ["seamanBook", "driversLicense", "philippinePassport"] {
        let (result, decision) = verify_document(
            vec![registry_voter("a", &[("middleName", "IBANEZ SANTOS")])],
            &document_applicant(card_type, "juan-carlos", "ibáñez-santos"),
        );

        assert_eq!(
            result.application_status,
            ApplicationStatus::ACCEPTED,
            "{card_type}"
        );
        assert_eq!(
            decision.inputs.fields.get("middleName"),
            Some(&FieldMatch::MATCHES),
            "{card_type}"
        );
    }
}

#[test]
fn given_names_together_in_the_first_name_are_not_split() {
    // Every given name in the first name and no middle name: the first name
    // differs from the census first name, and the middle name from the
    // census middle name.
    for card_type in ["seamanBook", "driversLicense", "philippinePassport"] {
        let (result, decision) = verify_document(
            vec![registry_voter("a", &[])],
            &document_applicant(card_type, "Juan Carlos Santos", ""),
        );

        assert_ne!(
            result.application_status,
            ApplicationStatus::ACCEPTED,
            "{card_type}"
        );
        assert_eq!(result.mismatches, Some(2), "{card_type}");
        let fields_match = result.fields_match.unwrap();
        assert_eq!(fields_match.get("firstName"), Some(&false), "{card_type}");
        assert_eq!(fields_match.get("middleName"), Some(&false), "{card_type}");
        assert_ne!(decision.rule, Some(3), "{card_type}");
    }
}

#[test]
fn the_middle_name_tells_apart_voters_who_differ_only_in_it() {
    let voters = || {
        vec![
            registry_voter("a", &[]),
            registry_voter("b", &[("middleName", "Reyes")]),
            registry_voter("c", &[("middleName", "")]),
        ]
    };

    let (result, decision) = verify_document(
        voters(),
        &document_applicant("driversLicense", "Juan Carlos", "Santos"),
    );
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(result.user_id.as_deref(), Some("a"));
    assert_eq!(decision.accepted_candidates, 1);

    // Without a middle name, only the voter without one matches.
    let (result, decision) = verify_passport(voters(), "JUAN CARLOS");
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(result.user_id.as_deref(), Some("c"));
    assert_eq!(decision.accepted_candidates, 1);
}

fn updates(data: serde_json::Value, update_attributes: &str) -> HashMap<String, Vec<String>> {
    let attributes: Vec<String> = update_attributes.split(',').map(str::to_string).collect();
    voter_updates(data.as_object().unwrap(), &attributes)
}

#[test]
fn approving_a_passport_keeps_the_registry_first_and_middle_names() {
    // The passport gives the given names of its machine-readable zone, with
    // or without the middle name: the voter keeps the registry's.
    for given_names in ["JUAN CARLOS", "JUAN CARLOS SANTOS"] {
        let written = updates(
            json!({
                "firstName": given_names,
                "middleName": "",
                "lastName": "DELA CRUZ",
                "email": "voter@example.com",
                ID_CARD_TYPE_FIELD: "philippinePassport",
            }),
            "firstName,middleName,lastName,email",
        );
        assert_eq!(written.get("firstName"), None);
        assert_eq!(written.get("middleName"), None);
        assert_eq!(
            written.get("lastName"),
            Some(&vec!["DELA CRUZ".to_string()])
        );
        assert_eq!(
            written.get("email"),
            Some(&vec!["voter@example.com".to_string()])
        );
    }
}

#[test]
fn approving_an_enrollment_never_blanks_the_registry_middle_name() {
    let written = updates(
        json!({"firstName": "Juan Carlos", "middleName": " ", ID_CARD_TYPE_FIELD: "philSysID"}),
        "firstName,middleName",
    );
    assert_eq!(written.get("middleName"), None);
    assert_eq!(
        written.get("firstName"),
        Some(&vec!["Juan Carlos".to_string()])
    );
    // A middle name the document gives apart is written as before.
    let written = updates(
        json!({"middleName": "Santos", ID_CARD_TYPE_FIELD: "philSysID"}),
        "middleName",
    );
    assert_eq!(written.get("middleName"), Some(&vec!["Santos".to_string()]));
}

#[test]
fn the_default_enrollment_flow_never_writes_the_names() {
    // The enrollment flows' `update-attributes` leave the names out, so the
    // registry voter keeps them whatever the document read.
    let written = updates(
        json!({
            "firstName": "JUAN CARLOS",
            "middleName": "",
            "lastName": "DELA CRUZ",
            ID_CARD_TYPE_FIELD: "philippinePassport",
            "sequent.read-only.id-card-number": "P1234567A",
        }),
        "sequent.read-only.id-card-number-validated,email,sequent.read-only.mobile-number,\
         sequent.read-only.id-card-number,sequent.read-only.id-card-type",
    );
    let mut keys: Vec<&String> = written.keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "sequent.read-only.id-card-number",
            "sequent.read-only.id-card-type"
        ]
    );
}

#[test]
fn the_lookup_never_searches_the_middle_name() {
    // A missing or different middle name must still find the census voter,
    // whose middle name then differs; it is never a reason to find no voter.
    for data in [
        passport_applicant("JUAN CARLOS"),
        document_applicant("philippinePassport", "Juan Carlos", "Santos"),
        document_applicant("driversLicense", "Juan Carlos", "Reyes"),
        document_applicant("seamanBook", "Juan Carlos", ""),
        document_applicant("philSysID", "Juan Carlos", "Santos"),
    ] {
        let filter = get_filter_from_applicant_data(
            "tenant".to_string(),
            Some("event".to_string()),
            None,
            None,
            "realm".to_string(),
            None,
            &SEARCH.split(',').map(str::to_string).collect::<Vec<_>>(),
            &data,
        )
        .unwrap();

        assert!(filter.first_name.is_some());
        assert!(filter.last_name.is_some());
        assert_eq!(
            filter.attributes,
            Some(HashMap::from([(
                "dateOfBirth".to_string(),
                "1990-01-01".to_string()
            )])),
            "{data:?}"
        );
    }
}

#[test]
fn several_matching_voters_go_to_manual_review() {
    let (result, decision) = verify(
        vec![registry_voter("b", &[]), registry_voter("a", &[])],
        &built_in(),
        None,
        None,
    );

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(result.user_id, None);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::OTHER)
    );
    assert_eq!(
        result.manual_verify_reason.as_deref(),
        Some(SEVERAL_VOTERS_MATCH_REASON)
    );
    assert_eq!(decision.accepted_candidates, 2);
}

#[test]
fn a_saved_matrix_compares_its_own_fields() {
    let matrix: ApprovalMatrix = serde_json::from_value(json!({
        "compared_fields": ["firstName", "lastName", "dateOfBirth"],
        "rules": [
            {"when": {"already_enrolled": true}, "then": {"decision": "REJECTED", "reason": "ALREADY_APPROVED"}},
            {"when": {"identity": "MANUAL_ENTRY"}, "then": {"decision": "PENDING", "reason": "IDENTITY_NOT_VERIFIED"}},
            {"when": {"differing": "none"}, "then": {"decision": "ACCEPTED"}}
        ],
        "otherwise": {"decision": "PENDING", "reason": "NO_VOTER"}
    }))
    .unwrap();
    let association = MatrixVersion {
        version: 2,
        source: MatrixSource::SAVED,
        matrix,
    };

    // The Post and the middle name differ, but this matrix doesn't compare
    // them.
    let voter = registry_voter("a", &[("embassy", "Osaka PCG"), ("middleName", "Reyes")]);
    let (result, decision) = verify(vec![voter], &association, None, None);
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(result.mismatches, Some(0));
    assert_eq!(decision.matrix_version, 2);
    assert_eq!(decision.matrix_source, MatrixSource::SAVED);
    assert_eq!(decision.rule, Some(3));
    assert_eq!(decision.inputs.fields.len(), 3);

    let voter = registry_voter("a", &[("lastName", "Santos")]);
    let (result, decision) = verify(vec![voter], &association, None, None);
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(decision.rule, None);
}

#[test]
fn details_that_differ_go_to_review_with_their_own_reason() {
    let mut matrix = built_in();
    matrix.version = 2;
    matrix.source = MatrixSource::SAVED;
    for rule in matrix.matrix.rules[4..].iter_mut() {
        rule.then = RuleOutcome::pending(ApplicationRejectReason::DETAILS_DIFFER);
    }

    let voter = registry_voter("a", &[("middleName", "Reyes"), ("lastName", "Santos")]);
    let (result, decision) = verify(vec![voter], &matrix, None, None);

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(result.application_type, ApplicationType::MANUAL);
    assert_eq!(result.user_id, None);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::DETAILS_DIFFER)
    );
    let fields_match = result.fields_match.clone().unwrap();
    assert_eq!(fields_match.get("middleName"), Some(&false));
    assert_eq!(fields_match.get("lastName"), Some(&false));
    assert_eq!(decision.rule, Some(7));
    assert_eq!(
        decision.reason,
        Some(ApplicationRejectReason::DETAILS_DIFFER)
    );
    // Keycloak picks the finish page's and the notices' text by this name.
    assert_eq!(
        serde_json::to_value(&result).unwrap()["rejection_reason"],
        "DETAILS_DIFFER"
    );

    let stored: ApplicationAnnotations = serde_json::from_value(json!({
        "rejection_reason": result.rejection_reason,
        "decision": decision,
    }))
    .unwrap();
    let stored = serde_json::to_value(&stored).unwrap();
    assert_eq!(stored["rejection_reason"], "DETAILS_DIFFER");
    assert_eq!(stored["decision"]["reason"], "DETAILS_DIFFER");
}

#[test]
fn the_lookup_searches_the_compared_fields() {
    let filter = get_filter_from_applicant_data(
        "tenant".to_string(),
        Some("event".to_string()),
        None,
        None,
        "realm".to_string(),
        None,
        &[
            "firstName".to_string(),
            "dateOfBirth".to_string(),
            "embassy".to_string(),
        ],
        &applicant(None),
    )
    .unwrap();

    assert!(filter.first_name.is_some());
    assert!(filter.last_name.is_none());
    assert_eq!(
        filter.attributes,
        Some(HashMap::from([(
            "dateOfBirth".to_string(),
            "1990-01-01".to_string()
        )]))
    );
}

#[test]
fn the_decision_is_stored_with_the_application_annotations() {
    let (_, decision) = verify(vec![registry_voter("a", &[])], &built_in(), None, None);
    let mut stored = annotations(None);
    stored.decision = Some(decision);

    let value = serde_json::to_value(&stored).unwrap();

    assert_eq!(value["decision"]["matrix_version"], 1);
    assert_eq!(value["decision"]["rule"], 3);
    assert_eq!(value["decision"]["decision"], "ACCEPTED");
    assert_eq!(value["identity-method"], serde_json::Value::Null);
    let read: ApplicationAnnotations = serde_json::from_value(value).unwrap();
    assert_eq!(read.decision, stored.decision);
}

#[test]
fn annotations_without_a_decision_are_still_read() {
    let stored: ApplicationAnnotations = serde_json::from_value(json!({
        "search-attributes": SEARCH,
        "unset-attributes": "email",
    }))
    .unwrap();

    assert_eq!(stored.decision, None);
    assert_eq!(stored.identity_method, None);
    assert_eq!(
        search_attributes_list(&stored).unwrap(),
        SEARCH.split(',').collect::<Vec<_>>()
    );
}

#[test]
fn the_known_identity_documents_are_listed() {
    assert_eq!(
        id_card_types(),
        vec![
            "philippinePassport",
            "philSysID",
            "seamanBook",
            "driversLicense",
            "iBP"
        ]
    );
}

/// A matrix that only accepts a verified identity, for the identity method
/// tests.
fn requires_a_verified_identity() -> MatrixVersion {
    let matrix: ApprovalMatrix = serde_json::from_value(json!({
        "compared_fields": ["firstName", "lastName", "dateOfBirth"],
        "rules": [
            {"when": {"identity": "VERIFIED", "differing": "none"}, "then": {"decision": "ACCEPTED"}}
        ],
        "otherwise": {"decision": "PENDING", "reason": "IDENTITY_NOT_VERIFIED"}
    }))
    .unwrap();
    MatrixVersion {
        version: 2,
        source: MatrixSource::SAVED,
        matrix,
    }
}

#[test]
fn a_verified_identity_reaches_the_decision_and_is_stored_with_it() {
    let matrix = requires_a_verified_identity();
    let (result, decision) = verify(
        vec![registry_voter("a", &[])],
        &matrix,
        Some("VERIFIED"),
        None,
    );

    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(decision.matrix_version, 2);
    assert_eq!(decision.rule, Some(1));
    assert_eq!(decision.inputs.identity, Some(IdentityMethod::VERIFIED));

    let mut stored = annotations(Some("VERIFIED"));
    stored.decision = Some(decision);
    let value = serde_json::to_value(&stored).unwrap();
    assert_eq!(value["identity-method"], "VERIFIED");
    assert_eq!(value["decision"]["inputs"]["identity"], "VERIFIED");
    assert_eq!(value["decision"]["matrix_version"], 2);
    assert_eq!(value["decision"]["rule"], 1);
}

#[test]
fn without_an_identity_method_a_rule_for_verified_identities_does_not_apply() {
    let matrix = requires_a_verified_identity();
    let (result, decision) = verify(vec![registry_voter("a", &[])], &matrix, None, None);

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(
        result.rejection_reason,
        Some(ApplicationRejectReason::IDENTITY_NOT_VERIFIED)
    );
    assert_eq!(decision.rule, None);
    assert_eq!(decision.inputs.identity, None);
}

#[test]
fn a_manual_entry_does_not_meet_a_rule_for_verified_identities() {
    let matrix = requires_a_verified_identity();
    let (result, decision) = verify(
        vec![registry_voter("a", &[])],
        &matrix,
        Some("MANUAL_ENTRY"),
        None,
    );

    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(decision.rule, None);
    assert_eq!(decision.inputs.identity, Some(IdentityMethod::MANUAL_ENTRY));
}

/// Keycloak only sends the methods it knows; anything else is refused
/// instead of deciding without it.
#[test]
fn an_unknown_identity_method_is_refused() {
    for method in ["verified", "AUTOMATIC", ""] {
        let read: Result<ApplicationAnnotations, _> = serde_json::from_value(json!({
            "search-attributes": SEARCH,
            "unset-attributes": "email",
            "identity-method": method,
        }));
        assert!(read.is_err(), "{method}");
    }
}

// PQRI Annex A (Bid Bulletin No. 1, p. 87): the middle name is scored on its
// own. All values below are synthetic.

#[test]
fn equal_middle_names_match() {
    assert!(middle_names_match(Some("Santos"), Some("Santos")));
    assert!(!middle_names_match(Some("Santos"), Some("Reyes")));
}

#[test]
fn an_empty_middle_name_matches_a_registry_placeholder() {
    for placeholder in ["", "N/A", "NA", "-", "_", " n/a ", "na"] {
        assert!(
            middle_names_match(Some(""), Some(placeholder)),
            "{placeholder:?}"
        );
        assert!(
            middle_names_match(None, Some(placeholder)),
            "{placeholder:?}"
        );
    }
    assert!(middle_names_match(None, None));
    assert!(!middle_names_match(Some(""), Some("Santos")));
}

#[test]
fn a_middle_name_with_an_enye_matches_one_without() {
    assert!(middle_names_match(Some("Ibañez"), Some("IBANEZ")));
    assert!(middle_names_match(Some("PEÑA"), Some("Pena")));
}

#[test]
fn a_middle_name_ignores_case_and_extra_spaces() {
    assert!(middle_names_match(
        Some("  de los  santos "),
        Some("DE LOS SANTOS")
    ));
    assert_eq!(fold_middle_name(Some(" dela\tCruz ")), "DELA CRUZ");
}

#[test]
fn a_middle_name_differing_alone_goes_to_manual_review() {
    let (result, decision) = verify(
        vec![registry_voter("a", &[("middleName", "Reyes")])],
        &built_in(),
        Some("VERIFIED"),
        None,
    );
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::DIFFERS)
    );
}

#[test]
fn a_married_surname_change_goes_to_manual_review() {
    // Annex A row 2: middle and last name mismatched, e.g. married.
    let (result, decision) = verify(
        vec![registry_voter(
            "a",
            &[("middleName", "Dela Cruz"), ("lastName", "Garcia")],
        )],
        &built_in(),
        Some("VERIFIED"),
        None,
    );
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(result.application_type, ApplicationType::MANUAL);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::DIFFERS)
    );
    assert_eq!(
        decision.inputs.fields.get("lastName"),
        Some(&FieldMatch::DIFFERS)
    );
}

#[test]
fn a_middle_name_missing_on_one_side_goes_to_manual_review() {
    let (result, _) = verify(
        vec![registry_voter("a", &[("middleName", "N/A")])],
        &built_in(),
        Some("VERIFIED"),
        None,
    );
    assert_eq!(result.application_status, ApplicationStatus::PENDING);

    let mut data = applicant(None);
    data.insert("middleName".to_string(), "".to_string());
    let (result, _) = automatic_verification(
        vec![registry_voter("a", &[])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &data,
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
}

#[test]
fn all_five_fields_matching_is_accepted_with_a_folded_middle_name() {
    // Annex A row 1.
    let mut data = applicant(None);
    data.insert("middleName".to_string(), " santos ".to_string());
    let (result, decision) = automatic_verification(
        vec![registry_voter("a", &[("middleName", "SANTOS")])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &data,
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::MATCHES)
    );
}

/// A Philippine passport whose visual zone the viz-ocr service read.
fn ocr_passport(middle_name: &str, present: &str, tier: &str) -> HashMap<String, String> {
    let mut data = passport_applicant("Juan Carlos");
    data.insert("middleName".to_string(), middle_name.to_string());
    data.insert("middleNameOcrPresent".to_string(), present.to_string());
    data.insert("middleNameOcrTier".to_string(), tier.to_string());
    data
}

#[test]
fn a_passport_read_without_a_middle_name_matches_a_registry_placeholder() {
    let (result, decision) = automatic_verification(
        vec![registry_voter("a", &[("middleName", "N/A")])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &ocr_passport("", "false", "A"),
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::MATCHES)
    );
    assert_eq!(
        decision.inputs.fields.get("firstName"),
        Some(&FieldMatch::MATCHES)
    );
}

#[test]
fn a_passport_read_without_a_middle_name_goes_to_review_if_the_registry_has_one() {
    let (result, decision) = automatic_verification(
        vec![registry_voter("a", &[])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &ocr_passport("", "false", "A"),
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::DIFFERS)
    );
}

#[test]
fn a_passport_middle_name_read_by_ocr_is_compared_on_its_own() {
    let (result, decision) = automatic_verification(
        vec![registry_voter("a", &[])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &ocr_passport("SANTOS", "true", "A"),
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::ACCEPTED);
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::MATCHES)
    );
}

#[test]
fn a_passport_not_read_by_ocr_compares_the_middle_name_on_its_own() {
    // Tier C: the visual zone wasn't read. The enrollment has no middle
    // name, the census voter has one: it differs.
    let (result, decision) = automatic_verification(
        vec![registry_voter("a", &[])],
        &built_in(),
        &annotations(Some("VERIFIED")),
        &ocr_passport("", "false", "C"),
    )
    .unwrap();
    assert_eq!(result.application_status, ApplicationStatus::PENDING);
    assert_eq!(decision.rule, Some(5));
    assert_eq!(
        decision.inputs.fields.get("middleName"),
        Some(&FieldMatch::DIFFERS)
    );
}

#[test]
fn an_empty_census_middle_name_must_be_empty_on_the_passport_too() {
    // The passport's middle name read by viz-ocr, or typed by the voter when
    // the visual zone wasn't read (tier C).
    for (census, passport, middle_name, rule, status) in [
        (
            "",
            "Santos",
            FieldMatch::DIFFERS,
            5,
            ApplicationStatus::PENDING,
        ),
        ("", "", FieldMatch::MATCHES, 3, ApplicationStatus::ACCEPTED),
        (
            "Santos",
            "",
            FieldMatch::DIFFERS,
            5,
            ApplicationStatus::PENDING,
        ),
        (
            "Santos",
            "Santos",
            FieldMatch::MATCHES,
            3,
            ApplicationStatus::ACCEPTED,
        ),
    ] {
        let present = (!passport.is_empty()).to_string();
        for (source, data) in [
            ("read", ocr_passport(passport, &present, "A")),
            ("typed", ocr_passport(passport, "unknown", "C")),
        ] {
            let case = format!("census {census:?}, passport {passport:?} {source}");
            let (result, decision) =
                verify_document(vec![registry_voter("a", &[("middleName", census)])], &data);

            assert_eq!(
                decision.inputs.fields.get("middleName"),
                Some(&middle_name),
                "{case}"
            );
            assert_eq!(decision.rule, Some(rule), "{case}");
            assert_eq!(result.application_status, status, "{case}");
        }
    }
}
