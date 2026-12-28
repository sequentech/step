// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the protected actions sign, without a database.

use super::configuration::{
    ballots_change, canonical_text, publication_refusal, CHANGED, FIRST_VERSION, NO_CHANGES,
};
use super::design::design_refusal;
use super::initialize::{is_initialization, tally_refusal};
use super::voter::{approval_log_details, choose_post, registry_line, VoterApprovalSubject};
use super::voting::{action_of, plan, transitioned, VotingSubject};
use super::{refuse, EffectProgress, EffectRefused, SignedActionTask};
use crate::domain::tally_ceremony::TallyValidationError;
use crate::postgres::signing_actions::AreaElection;
use crate::services::ballot_styles::ballot_publication::BallotPublicationValidationError;
use crate::services::signing::requests::{execution_failure, execution_refusal};
use crate::services::signing::{InvalidReason, SigningError};
use sequent_core::ballot::{ElectionStatus, VotingStatus, VotingStatusChannel};
use sequent_core::signing::SigningAction;
use sequent_core::types::hasura::core::Election;
use serde_json::json;
use uuid::Uuid;

fn reason<T: std::fmt::Debug>(result: Result<T, SigningError>) -> InvalidReason {
    match result {
        Err(SigningError::Invalid { reason, .. }) => reason,
        other => panic!("expected an invalid input, got {other:?}"),
    }
}

#[test]
fn only_opening_and_closing_are_protected_status_changes() {
    assert_eq!(
        action_of(&VotingStatus::OPEN),
        Some(SigningAction::OpenVoting)
    );
    assert_eq!(
        action_of(&VotingStatus::CLOSED),
        Some(SigningAction::CloseVoting)
    );
    assert_eq!(action_of(&VotingStatus::PAUSED), None);
    assert_eq!(action_of(&VotingStatus::NOT_STARTED), None);
}

#[test]
fn a_status_change_signs_its_channels_sorted_with_their_status_before() {
    let subject = VotingSubject::new(&[
        (VotingStatusChannel::TELEPHONE, VotingStatus::OPEN),
        (VotingStatusChannel::ONLINE, VotingStatus::PAUSED),
        (VotingStatusChannel::TELEPHONE, VotingStatus::OPEN),
    ]);
    assert_eq!(
        serde_json::to_value(&subject).unwrap(),
        json!({"channels": ["ONLINE", "TELEPHONE"], "from": ["ONLINE=PAUSED", "TELEPHONE=OPEN"]})
    );
    assert_eq!(subject.key(), "ONLINE,TELEPHONE");
    assert_eq!(
        subject.pairs().unwrap(),
        vec![
            (VotingStatusChannel::ONLINE, VotingStatus::PAUSED),
            (VotingStatusChannel::TELEPHONE, VotingStatus::OPEN),
        ]
    );
    let malformed = VotingSubject {
        channels: vec!["ONLINE".into()],
        from: vec!["ONLINE".into()],
    };
    assert!(malformed.pairs().is_err());
    assert!(transitioned(&json!({"channels": ["ONLINE"]})));
    assert!(!transitioned(&json!({"channels": []})));
}

#[test]
fn a_status_change_is_planned_only_when_every_channel_may_change() {
    let election: Election = serde_json::from_value(
        json!({"id": "p", "tenant_id": "t", "election_event_id": "e",
            "presentation": {"voting_period_end": "allowed"}}),
    )
    .unwrap();
    let status = ElectionStatus {
        voting_status: VotingStatus::OPEN,
        ..Default::default()
    };
    assert_eq!(
        plan(
            &election,
            &status,
            &[VotingStatusChannel::ONLINE],
            &VotingStatus::CLOSED
        )
        .unwrap(),
        vec![(VotingStatusChannel::ONLINE, VotingStatus::OPEN)]
    );
    for (channels, target) in [
        (vec![], VotingStatus::CLOSED),
        // Already open.
        (vec![VotingStatusChannel::ONLINE], VotingStatus::OPEN),
        // Kiosk never started: it can't close.
        (vec![VotingStatusChannel::KIOSK], VotingStatus::CLOSED),
    ] {
        assert_eq!(
            reason(plan(&election, &status, &channels, &target)),
            InvalidReason::Transition,
            "{channels:?} {target:?}"
        );
    }
}

#[test]
fn canonical_text_orders_keys_and_keeps_array_order() {
    let value = json!({"b": [{"z": 1, "a": 2}, {"c": 0}], "a": null});
    assert_eq!(
        canonical_text(&value),
        r#"{"a":null,"b":[{"a":2,"z":1},{"c":0}]}"#
    );
    // Candidate order matters: arrays are not sorted.
    assert_ne!(
        canonical_text(&json!(["second", "first"])),
        canonical_text(&json!(["first", "second"]))
    );
}

#[test]
fn the_ballots_change_compares_the_two_sides_of_the_diff() {
    let side = |styles| json!({"ballot_publication_id": "x", "ballot_styles": styles});
    assert_eq!(
        ballots_change(&json!({"current": side(json!([1])), "previous": null})),
        FIRST_VERSION
    );
    assert_eq!(
        ballots_change(
            &json!({"current": side(json!([{"a": 1, "b": 2}])), "previous": side(json!([{"b": 2, "a": 1}]))})
        ),
        NO_CHANGES
    );
    assert_eq!(
        ballots_change(
            &json!({"current": side(json!([{"a": 2}])), "previous": side(json!([{"a": 1}]))})
        ),
        CHANGED
    );
}

#[test]
fn a_registry_record_reads_last_first_and_username() {
    assert_eq!(
        registry_line(Some("Garcia"), Some("Ramon"), Some("rgarcia"), "id"),
        "Garcia, Ramon (rgarcia)"
    );
    assert_eq!(registry_line(Some("Garcia"), None, None, "id"), "Garcia");
    assert_eq!(
        registry_line(Some(" "), None, Some("rgarcia"), "id"),
        "rgarcia"
    );
    assert_eq!(registry_line(None, None, Some(""), "id"), "id");
}

fn approval_subject(application_id: &str) -> VoterApprovalSubject {
    VoterApprovalSubject {
        application_id: application_id.into(),
        applicant_registry_id: "user-ramon".into(),
        decision: sequent_core::signing::ApplicationDecision::Approve,
        rejection_reason: None,
        rejection_message: None,
        status: "PENDING".into(),
        submitted_at: "2028-03-02".into(),
        reason: "Passport renewed after the registry record".into(),
        registry_record: "Garcia, Ramon (rgarcia)".into(),
    }
}

/// The reference Keycloak's `SupportReference` gives the same application
/// (its test vector), so support can find the approval's entries by it.
#[test]
fn a_voter_approval_logs_its_application_and_support_reference() {
    let application = "7f0c2a9e-1b3d-4c5e-8f60-123456789abc";
    assert_eq!(
        serde_json::Value::Object(approval_log_details(&approval_subject(application))),
        json!({"application_id": application, "decision": "approve", "support_reference": "65SR-MSSD"})
    );
    // An application id that isn't a UUID has no reference to log.
    assert_eq!(
        serde_json::Value::Object(approval_log_details(&approval_subject("not-a-uuid"))),
        json!({"application_id": "not-a-uuid", "decision": "approve"})
    );
}

fn election(id: Uuid, label: Option<&str>) -> AreaElection {
    AreaElection {
        id,
        permission_label: label.map(str::to_string),
    }
}

#[test]
fn an_application_votes_in_one_post_or_its_label_says_which() {
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    assert_eq!(choose_post(&[election(a, None)], None).unwrap(), a);
    assert_eq!(
        choose_post(&[election(a, Some("x"))], Some("y")).unwrap(),
        a
    );
    // Two Posts on one area: the label picks one.
    let two = [election(a, Some("rome")), election(b, Some("paris"))];
    assert_eq!(choose_post(&two, Some("paris")).unwrap(), b);
    assert_eq!(
        reason(choose_post(&two, None)),
        InvalidReason::AmbiguousPost
    );
    assert_eq!(
        reason(choose_post(&two, Some("oslo"))),
        InvalidReason::AmbiguousPost
    );
    assert_eq!(reason(choose_post(&[], None)), InvalidReason::Input);
}

#[test]
fn an_official_and_a_test_election_are_one_post_scoped_to_the_official() {
    let mut ids = [Uuid::new_v4(), Uuid::new_v4()];
    ids.sort();
    for (official, test) in [(ids[0], ids[1]), (ids[1], ids[0])] {
        // TEST labelled `<LABEL>-TEST`: the official election, by label.
        let post = [
            election(official, Some("rome")),
            election(test, Some("rome-TEST")),
        ];
        assert_eq!(choose_post(&post, Some("rome")).unwrap(), official);
        assert_eq!(choose_post(&post, None).unwrap(), official);
        assert_eq!(choose_post(&post, Some("rome-TEST")).unwrap(), test);
        // A shared label (or none): the first by id, the same every time.
        for label in [Some("rome"), None] {
            let post = [election(official, label), election(test, label)];
            assert_eq!(choose_post(&post, label).unwrap(), ids[0]);
            assert_eq!(choose_post(&post, None).unwrap(), ids[0]);
        }
    }
    // Another Post's TEST election on the area is still another Post.
    let (rome, paris_test) = (Uuid::new_v4(), Uuid::new_v4());
    let mixed = [
        election(rome, Some("rome")),
        election(paris_test, Some("paris-TEST")),
    ];
    assert_eq!(
        reason(choose_post(&mixed, None)),
        InvalidReason::AmbiguousPost
    );
    assert_eq!(choose_post(&mixed, Some("rome")).unwrap(), rome);
}

#[test]
fn only_initialization_report_tallies_initialize_voting() {
    assert!(is_initialization("INITIALIZATION_REPORT"));
    assert!(!is_initialization("ELECTORAL_RESULTS"));
    assert!(!is_initialization("initialization-report"));
}

#[test]
fn a_refusal_keeps_its_code_and_the_point_of_no_return_is_marked_once_passed() {
    let error = refuse("state-changed", "The Post changed.");
    assert_eq!(
        error
            .downcast_ref::<EffectRefused>()
            .map(|r| r.code.as_str()),
        Some("state-changed")
    );
    assert_eq!(error.to_string(), "state-changed: The Post changed.");
    let progress = EffectProgress::default();
    assert!(!progress.reached_outside());
    progress.reach_outside();
    assert!(progress.reached_outside());
}

/// meta#15797: a Post's publication refused after both signatures said only
/// "The action could not run.", and the reasons were in no log anyone found.
#[test]
fn a_refused_publication_keeps_each_validation_reason_in_its_result() {
    let reasons = vec![
        "the ballot of CANBERRA in center:01010008:context:CANBERRA PE:test is not the approved design: its digest is 1f, and the signed configuration says 2e".to_string(),
        "the ballot of SYDNEY in center:01010008:context:CANBERRA PE:test is not in the signed configuration".to_string(),
    ];
    let error = publication_refusal(BallotPublicationValidationError::new(reasons.clone()).into());
    let refused = error
        .downcast_ref::<EffectRefused>()
        .expect("a refused publication");
    assert_eq!(refused.code, "publication-invalid");
    assert_eq!(
        execution_refusal(&refused.code, &refused.reasons),
        json!({"error": {
            "code": "publication-invalid",
            "message": "The action could not run.",
            "reasons": reasons,
        }})
    );

    // Other failures read as before.
    assert!(
        publication_refusal(anyhow::anyhow!("the database went away"))
            .downcast_ref::<EffectRefused>()
            .is_none()
    );
    let plain = refuse("state-changed", "The Post changed.");
    let plain = plain.downcast_ref::<EffectRefused>().expect("a refusal");
    assert_eq!(
        execution_refusal(&plain.code, &plain.reasons),
        execution_failure("state-changed")
    );
}

/// meta#15840: Initialize voting on a Post without a keys ceremony was
/// refused as "The action could not run.", and only the service's log said
/// why.
#[test]
fn a_refused_initialization_keeps_its_reason_in_its_result() {
    let reason = "The selected elections have no keys ceremony";
    let error = tally_refusal(TallyValidationError::new(reason).into());
    let refused = error
        .downcast_ref::<EffectRefused>()
        .expect("a refused initialization");
    assert_eq!(refused.code, "tally-invalid");
    assert_eq!(
        execution_refusal(&refused.code, &refused.reasons),
        json!({"error": {
            "code": "tally-invalid",
            "message": "The action could not run.",
            "reasons": [reason],
        }})
    );

    // Other failures read as before.
    assert!(tally_refusal(anyhow::anyhow!("the database went away"))
        .downcast_ref::<EffectRefused>()
        .is_none());
}

#[test]
fn a_refused_design_publish_keeps_its_reason_in_its_result() {
    let reason = "Design Publish needs an event imported from a signed configuration; import a \
                  signed revision first";
    let error = design_refusal(anyhow::anyhow!(reason));
    let refused = error
        .downcast_ref::<EffectRefused>()
        .expect("a refused Design Publish");
    assert_eq!(refused.code, "design-not-approved");
    assert_eq!(
        execution_refusal(&refused.code, &refused.reasons),
        json!({"error": {
            "code": "design-not-approved",
            "message": "The action could not run.",
            "reasons": [reason],
        }})
    );
}

#[test]
fn a_task_reads_its_celery_arguments() {
    let ids: Vec<String> = (0..4).map(|_| Uuid::new_v4().to_string()).collect();
    let task = SignedActionTask::parse(&ids[0], &ids[1], &ids[2], &ids[3]).unwrap();
    assert_eq!(task.request_id.to_string(), ids[2]);
    assert!(SignedActionTask::parse(&ids[0], &ids[1], "not-a-uuid", &ids[3]).is_err());
}

/// rc.66: an initialization report whose manifest post found the key service
/// down failed for good (`effect-partial`) though its effect rolled back.
#[test]
fn a_report_release_the_key_service_could_not_sign_is_tried_again() {
    use super::{failure_code, EFFECT_PARTIAL};
    use electoral_log::signer::SignerUnavailable;
    use sequent_core::signing::SigningAction;

    let unavailable = || {
        anyhow::Error::new(SignerUnavailable::new("the key service is unreachable"))
            .context("Error posting the report's hash manifest to the electoral log")
    };
    let partial = Some((EFFECT_PARTIAL.to_owned(), Vec::new()));
    // A report release: left for the sweeper.
    assert_eq!(
        failure_code(&unavailable(), true, SigningAction::GenerateReports),
        None
    );
    assert_eq!(
        failure_code(&unavailable(), true, SigningAction::GenerateElectionReturns),
        None
    );
    // Any other failure after acting still fails it.
    assert_eq!(
        failure_code(
            &anyhow::anyhow!("Error uploading the signed report"),
            true,
            SigningAction::GenerateReports
        ),
        partial
    );
    // rc.66: closing voting whose board entry found the key service down
    // rolled back (the Post still open): left for the sweeper, as is opening.
    let close_unavailable = || {
        anyhow::Error::new(SignerUnavailable::new("the key service is unreachable"))
            .context("error posting to the electoral log")
    };
    assert_eq!(
        failure_code(&close_unavailable(), true, SigningAction::CloseVoting),
        None
    );
    assert_eq!(
        failure_code(&close_unavailable(), true, SigningAction::OpenVoting),
        None
    );
    // Closing voting that failed otherwise after acting still fails it.
    assert_eq!(
        failure_code(
            &anyhow::anyhow!("Error updating election voting status"),
            true,
            SigningAction::CloseVoting
        ),
        partial
    );
    // An action left out (approving a voter changes Keycloak outside the
    // transaction) keeps failing as before.
    assert_eq!(
        failure_code(&unavailable(), true, SigningAction::ApproveVoter),
        partial
    );
    assert_eq!(
        failure_code(&unavailable(), true, SigningAction::TransmitResults),
        partial
    );
    // Before acting, and refusals, are unchanged.
    assert_eq!(
        failure_code(&unavailable(), false, SigningAction::CloseVoting),
        None
    );
    assert_eq!(
        failure_code(
            &refuse("revision-changed", "changed"),
            true,
            SigningAction::GenerateReports
        ),
        Some(("revision-changed".to_owned(), Vec::new()))
    );
}
