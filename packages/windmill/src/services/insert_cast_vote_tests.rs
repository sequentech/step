// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;

fn election_event(annotations: Option<serde_json::Value>) -> ElectionEvent {
    ElectionEvent {
        id: "event".to_string(),
        created_at: None,
        updated_at: None,
        labels: None,
        annotations,
        tenant_id: "tenant".to_string(),
        description: None,
        presentation: None,
        bulletin_board_reference: None,
        is_archived: false,
        voting_channels: None,
        status: None,
        user_boards: None,
        encryption_protocol: "protocol".to_string(),
        is_audit: None,
        audit_election_event_id: None,
        public_key: None,
        statistics: None,
        external_id: None,
    }
}

#[test]
fn malformed_presentation_is_an_internal_error_instead_of_default_policy() {
    assert!(matches!(
        parse_election_presentation(Some(json!({"grace_period_secs": "invalid"}))),
        Err(CastVoteError::CheckStatusInternalFailed(message))
            if message.contains("Failed to deserialize election presentation")
    ));
}

#[test]
fn missing_and_valid_presentation_remain_supported() {
    assert!(parse_election_presentation(None).is_ok());
    let presentation =
        parse_election_presentation(Some(json!({"grace_period_secs": 120}))).unwrap();
    assert_eq!(presentation.grace_period_secs, Some(120));
}

#[test]
fn scheduled_close_is_checked_at_each_submission_without_stale_acceptance() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let status = ElectionStatus {
        voting_status: VotingStatus::OPEN,
        ..Default::default()
    };
    for offset in [-30, -1, 0, 1, 30] {
        let result = check_status_with_loaded_election(
            close + Duration::seconds(offset),
            close - Duration::minutes(1),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates {
                start_date: None,
                end_date: Some("2026-01-01T12:00:00Z".into()),
            },
            &status,
            &ElectionPresentation::default(),
            "election",
        );
        // Preserve existing boundary semantics: at the deadline is accepted.
        assert_eq!(result.is_ok(), offset <= 0, "offset={offset}");
    }
}

#[test]
fn administrative_pause_is_not_hidden_by_a_future_scheduled_close() {
    let now = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    for voting_status in [
        VotingStatus::NOT_STARTED,
        VotingStatus::PAUSED,
        VotingStatus::CLOSED,
    ] {
        let status = ElectionStatus {
            voting_status,
            ..Default::default()
        };
        assert!(check_status_with_loaded_election(
            now,
            now - Duration::minutes(1),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates {
                start_date: None,
                end_date: Some("2026-01-02T12:00:00Z".into())
            },
            &status,
            &ElectionPresentation::default(),
            "election",
        )
        .is_err());
    }
}

#[test]
fn ordinary_events_accept_valid_ballots_without_async_processing() {
    let status = initial_ballot_status(&election_event(None)).unwrap();
    assert_eq!(status, BallotStatus::Valid);
}

#[test]
fn configured_datafix_events_accept_pending_ballots() {
    let annotations = json!({
        "datafix:id": "external-event",
        "datafix:password_policy": r#"{"base":"password-only","size":6,"characters":"numeric"}"#,
        "datafix:voterview_request": r#"{"url":"https://example.invalid","usr":"user","psw":"secret","county_mun":"county"}"#
    });
    let status = initial_ballot_status(&election_event(Some(annotations))).unwrap();
    assert_eq!(status, BallotStatus::Pending);
}

#[test]
fn malformed_datafix_configuration_fails_closed() {
    let annotations = json!({"datafix:id": "external-event"});
    assert!(matches!(
        initial_ballot_status(&election_event(Some(annotations))),
        Err(CastVoteError::InvalidDatafixConfiguration(_))
    ));
}

#[test]
fn refusals_by_the_ballot_box_are_final_and_other_errors_are_retried() {
    assert!(matches!(
        skip_or_propagate(CastVoteError::InsertFailedExceedsAllowedRevotes),
        Ok(InsertCastVoteResult::SkipRetryFailure(
            CastVoteError::InsertFailedExceedsAllowedRevotes
        ))
    ));
    assert!(matches!(
        skip_or_propagate(CastVoteError::CheckVotesInOtherAreasFailed("area".into())),
        Ok(InsertCastVoteResult::SkipRetryFailure(_))
    ));
    assert!(matches!(
        skip_or_propagate(CastVoteError::CheckStatusFailed("closed".into())),
        Ok(InsertCastVoteResult::SkipRetryFailure(_))
    ));
    assert!(matches!(
        skip_or_propagate(CastVoteError::InsertFailed("database".into())),
        Err(CastVoteError::InsertFailed(_))
    ));
}

#[test]
fn accepted_ballots_report_their_status_as_cast_vote_statuses() {
    let vote = |status| CastVote {
        id: "id".into(),
        tenant_id: "tenant".into(),
        election_id: None,
        area_id: None,
        created_at: None,
        last_updated_at: None,
        content: None,
        voter_id_string: None,
        election_event_id: "event".into(),
        ballot_id: None,
        cast_ballot_signature: None,
        status: cast_vote_status(status),
    };
    assert!(matches!(
        classify_inserted_cast_vote(vote(BallotStatus::Valid)),
        Ok(InsertCastVoteResult::Success(_))
    ));
    assert!(matches!(
        classify_inserted_cast_vote(vote(BallotStatus::Pending)),
        Ok(InsertCastVoteResult::PendingDatafix(_))
    ));
    assert!(classify_inserted_cast_vote(vote(BallotStatus::Rejected)).is_err());
}

#[test]
fn online_votes_in_open_early_voting_areas_use_early_voting_channel() {
    let election_status = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        ..Default::default()
    };

    assert_eq!(
        effective_voting_channel_for_status(VotingStatusChannel::ONLINE, true, &election_status,),
        VotingStatusChannel::EARLY_VOTING
    );
}

#[test]
fn early_vote_is_accepted_until_the_scheduled_close() {
    let close = ISO8601::to_date("2026-01-02T00:00:00Z").unwrap();
    let dates = || VotingPeriodDates {
        start_date: None,
        end_date: Some("2026-01-02T00:00:00Z".to_string()),
    };
    let early_voting = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        ..Default::default()
    };
    let grace = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    let check = |status: &ElectionStatus,
                 early_area: bool,
                 presentation: &ElectionPresentation,
                 secs: i64| {
        let now = close + Duration::seconds(secs);
        check_status_with_loaded_election(
            now,
            now - Duration::minutes(1),
            VotingStatusChannel::ONLINE,
            early_area,
            dates(),
            status,
            presentation,
            "election-id",
        )
    };

    for presentation in [&ElectionPresentation::default(), &grace] {
        // Before and at the scheduled close, an early vote is accepted and
        // labelled as such.
        for secs in [-3600, 0] {
            assert_eq!(
                check(&early_voting, true, presentation, secs).unwrap(),
                VotingStatusChannel::EARLY_VOTING,
                "secs={secs}"
            );
        }
        // After it, the grace period doesn't extend early voting.
        assert!(check(&early_voting, true, presentation, 60).is_err());
        // Areas without early voting, or early voting not open, still wait for Online.
        assert!(check(&early_voting, false, presentation, -3600).is_err());
        for early_voting_status in [
            VotingStatus::NOT_STARTED,
            VotingStatus::PAUSED,
            VotingStatus::CLOSED,
        ] {
            let status = ElectionStatus {
                early_voting_status,
                ..early_voting.clone()
            };
            assert!(check(&status, true, presentation, -3600).is_err());
        }
    }
}

#[test]
fn accepted_early_vote_without_online_close_date_is_labelled_early_voting() {
    let election_status = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        ..Default::default()
    };
    let now = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let auth_time = ISO8601::to_date("2026-01-01T11:00:00Z").unwrap();

    let channel = check_status_with_loaded_election(
        now,
        auth_time,
        VotingStatusChannel::ONLINE,
        true,
        VotingPeriodDates::default(),
        &election_status,
        &ElectionPresentation::default(),
        "election-id",
    )
    .unwrap();

    assert_eq!(channel, VotingStatusChannel::EARLY_VOTING);
}

#[test]
fn early_voting_area_does_not_overwrite_transport_channels() {
    let election_status = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        kiosk_voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        telephone_voting_status: VotingStatus::NOT_STARTED,
        ..Default::default()
    };

    for channel in [VotingStatusChannel::KIOSK, VotingStatusChannel::TELEPHONE] {
        assert_eq!(
            effective_voting_channel_for_status(channel, true, &election_status,),
            channel
        );
    }
}

#[path = "insert_cast_vote_database_tests.rs"]
mod database;

#[test]
fn jwt_auth_time_is_seconds_since_the_unix_epoch() {
    let parsed = parse_voter_auth_time(Some(1_767_268_800)).unwrap();
    assert_eq!(parsed, ISO8601::to_date("2026-01-01T12:00:00Z").unwrap());
}

#[test]
fn jwt_auth_time_keeps_only_pre_close_sessions_eligible_during_grace() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    // Closed by the scheduled end.
    status.voting_period_dates.last_started_at = Some((close - Duration::hours(2)).into());
    status.voting_period_dates.last_stopped_at = Some(close.into());
    let presentation = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    for (claim, allowed) in [(1_767_268_799, true), (1_767_268_801, false)] {
        let result = check_status_with_loaded_election(
            close + Duration::seconds(30),
            parse_voter_auth_time(Some(claim)).unwrap(),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates {
                start_date: None,
                end_date: Some("2026-01-01T12:00:00Z".into()),
            },
            &status,
            &presentation,
            "election",
        );
        if allowed {
            assert!(matches!(result, Ok(VotingStatusChannel::ONLINE)));
        } else {
            assert!(
                matches!(result, Err(CastVoteError::CheckStatusFailed(message))
                if message == "Cannot vote outside grace period")
            );
        }
    }
}

#[test]
fn jwt_auth_time_preserves_invalid_and_missing_claim_errors() {
    assert!(
        matches!(parse_voter_auth_time(None), Err(CastVoteError::CheckStatusFailed(message))
        if message == "auth_time is not a valid integer")
    );
    for claim in [i64::MIN, i64::MAX] {
        assert!(
            matches!(parse_voter_auth_time(Some(claim)), Err(CastVoteError::CheckStatusFailed(message))
            if message == "Invalid auth_time timestamp")
        );
    }
}

#[test]
fn jwt_auth_time_keeps_only_pre_close_sessions_eligible_after_manual_close() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    status.voting_period_dates.last_started_at =
        Some((close - Duration::hours(2)).with_timezone(&chrono::Utc));
    status.voting_period_dates.last_stopped_at = Some(close.with_timezone(&chrono::Utc));
    let presentation = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    for (claim, allowed) in [
        (1_767_268_799, true),
        (1_767_268_800, false),
        (1_767_268_801, false),
    ] {
        let result = check_status_with_loaded_election(
            close + Duration::seconds(30),
            parse_voter_auth_time(Some(claim)).unwrap(),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates {
                start_date: None,
                end_date: None,
            },
            &status,
            &presentation,
            "election",
        );
        if allowed {
            assert!(matches!(result, Ok(VotingStatusChannel::ONLINE)));
        } else {
            assert!(
                matches!(result, Err(CastVoteError::CheckStatusFailed(message))
                if message == "Voting Status for voting_channel=ONLINE is CLOSED")
            );
        }
    }
}

#[test]
fn signed_channel_deadlines_do_not_wait_for_the_scheduler() {
    let due = "2026-10-03T12:00:00+00:00";
    let at = ISO8601::to_date(due).unwrap();
    for channel in [
        VotingStatusChannel::KIOSK,
        VotingStatusChannel::EARLY_VOTING,
        VotingStatusChannel::TELEPHONE,
    ] {
        assert!(
            check_signed_channel_deadline(at - Duration::seconds(1), channel, Some(due)).is_ok()
        );
        assert!(matches!(
            check_signed_channel_deadline(at, channel, Some(due)),
            Err(CastVoteError::CheckStatusFailed(_))
        ));
        assert!(
            check_signed_channel_deadline(at + Duration::seconds(1), channel, Some(due)).is_err()
        );
        assert!(check_signed_channel_deadline(at, channel, None).is_ok());
    }
    // ONLINE keeps its existing date/grace checker with the merged signed bound.
    assert!(check_signed_channel_deadline(at, VotingStatusChannel::ONLINE, Some(due)).is_ok());
    assert!(matches!(
        check_signed_channel_deadline(at, VotingStatusChannel::KIOSK, Some("invalid")),
        Err(CastVoteError::CheckStatusInternalFailed(_))
    ));
}

#[test]
fn kiosk_and_telephone_use_their_own_status_and_ignore_online_schedule() {
    let now = ISO8601::to_date("2026-01-01T12:01:00Z").unwrap();
    for channel in [VotingStatusChannel::KIOSK, VotingStatusChannel::TELEPHONE] {
        for state in [
            VotingStatus::OPEN,
            VotingStatus::NOT_STARTED,
            VotingStatus::PAUSED,
            VotingStatus::CLOSED,
        ] {
            let status = ElectionStatus {
                voting_status: VotingStatus::CLOSED,
                kiosk_voting_status: state.clone(),
                telephone_voting_status: state.clone(),
                ..Default::default()
            };
            let result = check_status_with_loaded_election(
                now,
                now - Duration::minutes(2),
                channel,
                false,
                VotingPeriodDates {
                    start_date: None,
                    end_date: Some("2026-01-01T12:00:00Z".into()),
                },
                &status,
                &ElectionPresentation::default(),
                "election",
            );
            if state == VotingStatus::OPEN {
                assert_eq!(result.unwrap(), channel);
            } else {
                assert!(result.is_err(), "channel={channel:?}, status={state:?}");
            }
        }
    }
}

#[test]
fn scheduled_grace_preserves_deadline_and_authentication_boundaries() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let presentation = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    for seconds_after_close in [-1, 0, 1, 119, 120, 121] {
        for auth_offset in [-1, 0, 1] {
            let mut status = ElectionStatus {
                voting_status: if seconds_after_close <= 0 {
                    VotingStatus::OPEN
                } else {
                    VotingStatus::CLOSED
                },
                ..Default::default()
            };
            if seconds_after_close > 0 {
                // Closed by the scheduled end.
                status.voting_period_dates.last_started_at =
                    Some((close - Duration::hours(2)).into());
                status.voting_period_dates.last_stopped_at = Some(close.into());
            }
            let result = check_status_with_loaded_election(
                close + Duration::seconds(seconds_after_close),
                close + Duration::seconds(auth_offset),
                VotingStatusChannel::ONLINE,
                false,
                VotingPeriodDates {
                    start_date: None,
                    end_date: Some("2026-01-01T12:00:00Z".into()),
                },
                &status,
                &presentation,
                "election",
            );
            assert_eq!(
                result.is_ok(),
                seconds_after_close <= 120 && auth_offset <= 0,
                "submission={seconds_after_close}, authentication={auth_offset}"
            );
        }
    }
}

#[test]
fn manual_grace_preserves_strict_stop_and_authentication_boundaries() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    status.voting_period_dates.last_started_at = Some((close - Duration::hours(2)).into());
    status.voting_period_dates.last_stopped_at = Some(close.into());
    let presentation = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    for offset in [0, 1, 119, 120, 121] {
        for auth_offset in [-1, 0, 1] {
            let result = check_status_with_loaded_election(
                close + Duration::seconds(offset),
                close + Duration::seconds(auth_offset),
                VotingStatusChannel::ONLINE,
                false,
                VotingPeriodDates::default(),
                &status,
                &presentation,
                "election",
            );
            assert_eq!(
                result.is_ok(),
                offset < 120 && auth_offset < 0,
                "submission={offset}, authentication={auth_offset}"
            );
        }
    }
}

#[test]
fn grace_cannot_override_pause_disabled_policy_or_other_channels() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    for scheduled in [false, true] {
        for channel in [
            VotingStatusChannel::ONLINE,
            VotingStatusChannel::KIOSK,
            VotingStatusChannel::TELEPHONE,
        ] {
            for paused in [false, true] {
                for enabled in [false, true] {
                    let state = if paused {
                        VotingStatus::PAUSED
                    } else {
                        VotingStatus::CLOSED
                    };
                    let mut status = ElectionStatus {
                        voting_status: state.clone(),
                        kiosk_voting_status: state.clone(),
                        telephone_voting_status: state,
                        ..Default::default()
                    };
                    status.voting_period_dates.last_started_at =
                        Some((close - Duration::hours(2)).into());
                    status.voting_period_dates.last_stopped_at = Some(close.into());
                    status.kiosk_voting_period_dates.last_stopped_at = Some(close.into());
                    status.telephone_voting_period_dates.last_stopped_at = Some(close.into());
                    let presentation = ElectionPresentation {
                        grace_period_policy: Some(if enabled {
                            EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT
                        } else {
                            EGracePeriodPolicy::NO_GRACE_PERIOD
                        }),
                        grace_period_secs: Some(120),
                        ..Default::default()
                    };
                    let result = check_status_with_loaded_election(
                        close + Duration::seconds(1),
                        close - Duration::seconds(1),
                        channel,
                        false,
                        VotingPeriodDates {
                            start_date: None,
                            end_date: scheduled.then(|| "2026-01-01T12:00:00Z".into()),
                        },
                        &status,
                        &presentation,
                        "election",
                    );
                    assert_eq!(result.is_ok(), enabled && !paused && channel == VotingStatusChannel::ONLINE,
                        "scheduled={scheduled}, channel={channel:?}, paused={paused}, enabled={enabled}");
                }
            }
        }
    }
}

mod ballot_style_binding {
    use super::*;
    use base64::Engine;
    use cryptography::context::Context;
    use cryptography::utils::serialization::Serializable;
    use sequent_core::ballot::{AuditableBallot, PublicKeyConfig};
    use sequent_core::encrypt::{encrypt_decoded_contest, encrypt_decoded_multi_contest};
    use sequent_core::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest, get_writein_ballot_style,
    };
    use sequent_core::multi_ballot::AuditableMultiBallot;
    use sequent_core::serialization::base64::Base64Serialize;

    const VOTER_ID: &str = "voter";

    fn ballot_style() -> BallotStyle {
        BallotStyle {
            contests: vec![get_test_contest()],
            ..get_writein_ballot_style()
        }
    }

    fn style_with_other_public_key() -> BallotStyle {
        let public_key = RistrettoCtx::random_element();
        BallotStyle {
            public_key: Some(PublicKeyConfig {
                public_key: base64::engine::general_purpose::STANDARD_NO_PAD
                    .encode(public_key.ser()),
                is_demo: false,
                keys_ceremony_id: Some("10000000-0000-4000-8000-000000000001".into()),
                configuration_id: None,
            }),
            ..ballot_style()
        }
    }

    fn style_with_reordered_candidates() -> BallotStyle {
        let mut ballot_style = ballot_style();
        ballot_style.contests[0].candidates.reverse();
        ballot_style
    }

    fn published_style(ballot_style: &BallotStyle) -> PublishedBallotStyleHash {
        PublishedBallotStyleHash::from_ballot_eml(&serde_json::to_string(ballot_style).unwrap())
            .unwrap()
    }

    fn published_styles(ballot_style: &BallotStyle) -> Vec<PublishedBallotStyleHash> {
        vec![published_style(ballot_style)]
    }

    fn single_ballot(ballot_style: &BallotStyle) -> AuditableBallot {
        encrypt_decoded_contest(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            ballot_style,
        )
        .unwrap()
    }

    fn multi_ballot(ballot_style: &BallotStyle) -> AuditableMultiBallot {
        encrypt_decoded_multi_contest(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            ballot_style,
        )
        .unwrap()
    }

    fn single_input(ballot: &AuditableBallot) -> InsertCastVoteInput {
        let signed = SignedHashableBallot::try_from(ballot).unwrap();
        let hashable = HashableBallot::try_from(&signed).unwrap();
        InsertCastVoteInput {
            ballot_id: hash_ballot(&hashable).unwrap(),
            election_id: Uuid::new_v4(),
            content: serde_json::to_string(&signed).unwrap(),
        }
    }

    fn multi_input(ballot: &AuditableMultiBallot) -> InsertCastVoteInput {
        let signed = SignedHashableMultiBallot::try_from(ballot).unwrap();
        let hashable = HashableMultiBallot::try_from(&signed).unwrap();
        InsertCastVoteInput {
            ballot_id: hash_multi_ballot(&hashable).unwrap(),
            election_id: Uuid::new_v4(),
            content: serde_json::to_string(&signed).unwrap(),
        }
    }

    fn legacy_single_input() -> InsertCastVoteInput {
        let mut ballot = single_ballot(&ballot_style());
        ballot.version = LEGACY_TYPES_VERSION;
        single_input(&ballot)
    }

    fn check_single(
        input: &InsertCastVoteInput,
        policy: &BallotTrackerPolicy,
        published_ballot_styles: &[PublishedBallotStyleHash],
    ) -> Result<(), CastVoteError> {
        deserialize_and_check_ballot(input, VOTER_ID, policy, published_ballot_styles).map(|_| ())
    }

    fn check_multi(
        input: &InsertCastVoteInput,
        published_ballot_styles: &[PublishedBallotStyleHash],
    ) -> Result<(), CastVoteError> {
        deserialize_and_check_multi_ballot(
            input,
            VOTER_ID,
            &BallotTrackerPolicy::default(),
            published_ballot_styles,
        )
        .map(|_| ())
    }

    fn assert_style_mismatch(result: Result<(), CastVoteError>) {
        assert!(
            matches!(result, Err(CastVoteError::BallotStyleMismatch(_))),
            "expected a ballot style mismatch, got {result:?}"
        );
    }

    #[test]
    fn ballot_tracker_policy_defaults_to_style_bound() {
        assert_eq!(
            BallotTrackerPolicy::default(),
            BallotTrackerPolicy::STYLE_BOUND
        );
    }

    #[test]
    fn ballot_encrypted_with_the_published_style_is_accepted() {
        let ballot_style = ballot_style();
        let published = published_styles(&ballot_style);

        assert!(check_single(
            &single_input(&single_ballot(&ballot_style)),
            &BallotTrackerPolicy::default(),
            &published,
        )
        .is_ok());
        assert!(check_multi(&multi_input(&multi_ballot(&ballot_style)), &published).is_ok());
    }

    #[test]
    fn ballot_matching_any_published_style_is_accepted() {
        let ballot_style = ballot_style();
        let published = vec![
            published_style(&style_with_other_public_key()),
            published_style(&ballot_style),
        ];

        assert!(check_single(
            &single_input(&single_ballot(&ballot_style)),
            &BallotTrackerPolicy::default(),
            &published,
        )
        .is_ok());
    }

    #[test]
    fn ballot_encrypted_with_another_public_key_is_rejected() {
        let published = published_styles(&ballot_style());
        let other_style = style_with_other_public_key();

        assert_style_mismatch(check_single(
            &single_input(&single_ballot(&other_style)),
            &BallotTrackerPolicy::default(),
            &published,
        ));
        assert_style_mismatch(check_multi(
            &multi_input(&multi_ballot(&other_style)),
            &published,
        ));
    }

    #[test]
    fn ballot_encrypted_with_reordered_candidates_is_rejected() {
        let published = published_styles(&ballot_style());
        let other_style = style_with_reordered_candidates();

        assert_style_mismatch(check_single(
            &single_input(&single_ballot(&other_style)),
            &BallotTrackerPolicy::default(),
            &published,
        ));
        assert_style_mismatch(check_multi(
            &multi_input(&multi_ballot(&other_style)),
            &published,
        ));
    }

    #[test]
    fn ballot_without_a_published_style_is_rejected() {
        let ballot_style = ballot_style();

        assert_style_mismatch(check_single(
            &single_input(&single_ballot(&ballot_style)),
            &BallotTrackerPolicy::default(),
            &[],
        ));
        assert_style_mismatch(check_multi(&multi_input(&multi_ballot(&ballot_style)), &[]));
    }

    #[test]
    fn legacy_ballot_is_rejected_by_default() {
        let published = published_styles(&ballot_style());

        assert_style_mismatch(check_single(
            &legacy_single_input(),
            &BallotTrackerPolicy::default(),
            &published,
        ));
    }

    #[test]
    fn legacy_ballot_is_accepted_when_the_policy_allows_it() {
        assert!(check_single(
            &legacy_single_input(),
            &BallotTrackerPolicy::ALLOW_LEGACY,
            &[],
        )
        .is_ok());
    }

    #[test]
    fn current_ballot_is_checked_when_the_policy_allows_legacy() {
        let published = published_styles(&ballot_style());

        assert_style_mismatch(check_single(
            &single_input(&single_ballot(&style_with_other_public_key())),
            &BallotTrackerPolicy::ALLOW_LEGACY,
            &published,
        ));
    }
}

fn grace_presentation() -> ElectionPresentation {
    ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    }
}

fn scheduled_close_dates() -> VotingPeriodDates {
    VotingPeriodDates {
        start_date: None,
        end_date: Some("2026-01-01T12:00:00Z".into()),
    }
}

#[test]
fn grace_rejects_voting_closed_by_hand_before_the_scheduled_close() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    status.voting_period_dates.last_started_at = Some((close - Duration::hours(2)).into());
    status.voting_period_dates.last_stopped_at = Some((close - Duration::hours(1)).into());

    let result = check_status_with_loaded_election(
        close + Duration::seconds(30),
        close - Duration::hours(2),
        VotingStatusChannel::ONLINE,
        false,
        scheduled_close_dates(),
        &status,
        &grace_presentation(),
        "election",
    );

    assert!(matches!(result, Err(CastVoteError::CheckStatusFailed(_))));
}

#[test]
fn grace_rejects_voting_that_never_opened() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let status = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        ..Default::default()
    };

    let result = check_status_with_loaded_election(
        close + Duration::seconds(30),
        close - Duration::minutes(1),
        VotingStatusChannel::ONLINE,
        false,
        scheduled_close_dates(),
        &status,
        &grace_presentation(),
        "election",
    );

    assert!(matches!(result, Err(CastVoteError::CheckStatusFailed(_))));
}

#[test]
fn grace_accepts_voting_still_open_after_the_scheduled_close() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let status = ElectionStatus {
        voting_status: VotingStatus::OPEN,
        ..Default::default()
    };

    let result = check_status_with_loaded_election(
        close + Duration::seconds(30),
        close - Duration::minutes(1),
        VotingStatusChannel::ONLINE,
        false,
        scheduled_close_dates(),
        &status,
        &grace_presentation(),
        "election",
    );

    assert_eq!(result.unwrap(), VotingStatusChannel::ONLINE);
}

fn grace_result(status: &ElectionStatus) -> Result<VotingStatusChannel, CastVoteError> {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    check_status_with_loaded_election(
        close + Duration::seconds(30),
        close - Duration::hours(3),
        VotingStatusChannel::ONLINE,
        false,
        scheduled_close_dates(),
        status,
        &grace_presentation(),
        "election",
    )
}

fn closed_at_the_scheduled_close(started: Option<i64>, paused: Option<i64>) -> ElectionStatus {
    // Offsets in minutes from the scheduled close; the stop is the close.
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    let dates = &mut status.voting_period_dates;
    dates.last_started_at = started.map(|m| (close + Duration::minutes(m)).into());
    dates.last_paused_at = paused.map(|m| (close + Duration::minutes(m)).into());
    dates.last_stopped_at = Some(close.into());
    status
}

#[test]
fn grace_rejects_voting_paused_at_the_scheduled_close() {
    // Paused by hand, then closed by the scheduled end.
    let status = closed_at_the_scheduled_close(Some(-120), Some(-60));
    assert!(matches!(
        grace_result(&status),
        Err(CastVoteError::CheckStatusFailed(_))
    ));
}

#[test]
fn grace_rejects_voting_closed_by_the_schedule_without_starting() {
    let status = closed_at_the_scheduled_close(None, None);
    assert!(matches!(
        grace_result(&status),
        Err(CastVoteError::CheckStatusFailed(_))
    ));
}

#[test]
fn grace_accepts_voting_resumed_before_the_scheduled_close() {
    let status = closed_at_the_scheduled_close(Some(-30), Some(-60));
    assert_eq!(grace_result(&status).unwrap(), VotingStatusChannel::ONLINE);
}

fn online_status(
    voting_status: VotingStatus,
    started: Option<i64>,
    paused: Option<i64>,
    stopped: Option<i64>,
) -> ElectionStatus {
    // Offsets in seconds from the scheduled close.
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let mut status = ElectionStatus {
        voting_status,
        ..Default::default()
    };
    let at = |s: i64| (close + Duration::seconds(s)).into();
    let dates = &mut status.voting_period_dates;
    dates.last_started_at = started.map(at);
    dates.last_paused_at = paused.map(at);
    dates.last_stopped_at = stopped.map(at);
    status
}

#[test]
fn grace_rejects_voting_resumed_or_started_after_the_scheduled_close() {
    // The cast is 30 seconds after the close. Paused before the close and
    // resumed 10 seconds after it, still open or closed again at 20 seconds;
    // or started only after the close.
    for (label, status) in [
        (
            "resumed, open",
            online_status(VotingStatus::OPEN, Some(10), Some(-60), None),
        ),
        (
            "resumed, closed",
            online_status(VotingStatus::CLOSED, Some(10), Some(-60), Some(20)),
        ),
        (
            "started late, open",
            online_status(VotingStatus::OPEN, Some(10), None, None),
        ),
        (
            "started late, closed",
            online_status(VotingStatus::CLOSED, Some(10), None, Some(20)),
        ),
    ] {
        assert!(
            matches!(
                grace_result(&status),
                Err(CastVoteError::CheckStatusFailed(_))
            ),
            "{label}"
        );
    }
}

#[test]
fn grace_accepts_open_voting_resumed_before_the_scheduled_close() {
    let status = online_status(VotingStatus::OPEN, Some(-1800), Some(-3600), None);
    assert_eq!(grace_result(&status).unwrap(), VotingStatusChannel::ONLINE);
}

#[test]
fn unscheduled_grace_rejects_voting_paused_before_it_was_closed() {
    // No scheduled close of the election: closed by hand or by an event-wide
    // schedule while paused.
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let cast = |status: &ElectionStatus| {
        check_status_with_loaded_election(
            close + Duration::seconds(30),
            close - Duration::hours(3),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates::default(),
            status,
            &grace_presentation(),
            "election",
        )
    };
    let paused = online_status(VotingStatus::CLOSED, Some(-7200), Some(-3600), Some(0));
    assert!(matches!(
        cast(&paused),
        Err(CastVoteError::CheckStatusFailed(_))
    ));
    let resumed = online_status(VotingStatus::CLOSED, Some(-1800), Some(-3600), Some(0));
    assert_eq!(cast(&resumed).unwrap(), VotingStatusChannel::ONLINE);
}

#[test]
fn early_voting_does_not_open_unstarted_kiosk_or_telephone_channels() {
    let election_status = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        kiosk_voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        telephone_voting_status: VotingStatus::NOT_STARTED,
        ..Default::default()
    };
    let now = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();

    for channel in [VotingStatusChannel::KIOSK, VotingStatusChannel::TELEPHONE] {
        let result = check_status_with_loaded_election(
            now,
            now - Duration::minutes(1),
            channel,
            true,
            VotingPeriodDates::default(),
            &election_status,
            &ElectionPresentation::default(),
            "election",
        );
        assert!(
            matches!(result, Err(CastVoteError::CheckStatusFailed(_))),
            "channel={channel:?}"
        );
    }
}

#[test]
fn the_demo_refusal_is_final_and_named() {
    assert!(matches!(
        skip_or_propagate(CastVoteError::DemoPublication),
        Ok(InsertCastVoteResult::SkipRetryFailure(
            CastVoteError::DemoPublication
        ))
    ));
    assert_eq!(
        serde_json::to_value(CastVoteError::DemoPublication).unwrap(),
        serde_json::json!("demo_publication")
    );
    assert_eq!(
        CastVoteError::DemoPublication.to_string(),
        "demo_publication"
    );
}

#[test]
fn early_vote_needs_early_voting_enabled_in_the_election() {
    let channels = |early_voting| VotingChannels {
        online: Some(true),
        early_voting,
        ..Default::default()
    };
    for early_voting in [None, Some(false)] {
        assert!(matches!(
            check_effective_channel_enabled(
                VotingStatusChannel::ONLINE,
                VotingStatusChannel::EARLY_VOTING,
                &channels(early_voting),
            ),
            Err(CastVoteError::VotingChannelNotEnabled(_))
        ));
    }
    assert_eq!(
        check_effective_channel_enabled(
            VotingStatusChannel::ONLINE,
            VotingStatusChannel::EARLY_VOTING,
            &channels(Some(true)),
        )
        .unwrap(),
        VotingStatusChannel::EARLY_VOTING
    );
    // A vote on its own channel was already checked against it.
    assert_eq!(
        check_effective_channel_enabled(
            VotingStatusChannel::ONLINE,
            VotingStatusChannel::ONLINE,
            &channels(None),
        )
        .unwrap(),
        VotingStatusChannel::ONLINE
    );
}
