// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use sequent_core::ballot::TYPES_VERSION;
use serde_json::json;
use strand::context::Ctx;
use strand::elgamal::{PrivateKey, PublicKey};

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

fn encrypted_contest(contest_id: &str) -> HashableBallotContest<RistrettoCtx> {
    let ctx = RistrettoCtx;
    let mut rng = ctx.get_rng();
    let secret_key = PrivateKey::gen(&ctx);
    let public_key = PublicKey::from_element(secret_key.pk_element(), &ctx);
    let (ciphertext, proof, _) = public_key
        .encrypt_and_pok(&ctx.rnd(&mut rng), &DEFAULT_PLAINTEXT_LABEL)
        .unwrap();
    HashableBallotContest {
        contest_id: contest_id.to_string(),
        ciphertext,
        proof,
    }
}

/// The contests of `input`, as the only style published for its area.
fn styles_of(input: &InsertCastVoteInput) -> Vec<HashSet<String>> {
    let signed: SignedHashableBallot = deserialize_str(&input.content).unwrap();
    let hashable = HashableBallot::try_from(&signed).unwrap();
    vec![hashable
        .deserialize_contests::<RistrettoCtx>()
        .unwrap()
        .into_iter()
        .map(|contest| contest.contest_id)
        .collect()]
}

fn cast_input(
    election_id: Uuid,
    issue_date: &str,
    contests: Vec<HashableBallotContest<RistrettoCtx>>,
) -> InsertCastVoteInput {
    let hashable_ballot = HashableBallot {
        version: TYPES_VERSION,
        issue_date: issue_date.to_string(),
        contests: HashableBallot::serialize_contests(&contests).unwrap(),
        config: "style".to_string(),
        ballot_style_hash: "style-hash".to_string(),
    };
    let signed_hashable_ballot = SignedHashableBallot {
        version: hashable_ballot.version,
        issue_date: hashable_ballot.issue_date.clone(),
        contests: hashable_ballot.contests.clone(),
        config: hashable_ballot.config.clone(),
        ballot_style_hash: hashable_ballot.ballot_style_hash.clone(),
        voter_signing_pk: None,
        voter_ballot_signature: None,
    };
    InsertCastVoteInput {
        ballot_id: hash_ballot(&hashable_ballot).unwrap(),
        election_id,
        content: serde_json::to_string(&signed_hashable_ballot).unwrap(),
    }
}

#[test]
fn contest_ciphertext_moved_into_another_ballot_keeps_its_fingerprint() {
    let election_id = Uuid::new_v4();
    let original = encrypted_contest("contest");
    let moved = HashableBallotContest {
        contest_id: "other-contest".to_string(),
        ..original.clone()
    };
    let first = cast_input(election_id, "2026-01-01", vec![original]);
    let second = cast_input(
        election_id,
        "2026-01-02",
        vec![encrypted_contest("contest"), moved],
    );
    assert_ne!(first.ballot_id, second.ballot_id);

    let (_, _, _, first_fingerprints) =
        deserialize_and_check_ballot(&first, "first", &styles_of(&first)).unwrap();
    let (_, _, _, second_fingerprints) =
        deserialize_and_check_ballot(&second, "second", &styles_of(&second)).unwrap();

    assert_eq!(first_fingerprints.len(), 1);
    assert_eq!(second_fingerprints.len(), 2);
    assert!(second_fingerprints.contains(&first_fingerprints[0]));
}

#[test]
fn ciphertext_repeated_within_a_ballot_is_fingerprinted_once() {
    let election_id = Uuid::new_v4();
    let repeated = encrypted_contest("contest");
    let input = cast_input(
        election_id,
        "2026-01-01",
        vec![
            repeated.clone(),
            HashableBallotContest {
                contest_id: "other-contest".to_string(),
                ..repeated
            },
        ],
    );

    let (_, _, _, fingerprints) =
        deserialize_and_check_ballot(&input, "voter", &styles_of(&input)).unwrap();

    assert_eq!(fingerprints.len(), 1);
}

#[test]
fn ciphertext_already_cast_is_not_retried() {
    assert!(matches!(
        skip_or_propagate(CastVoteError::CiphertextAlreadyCast),
        Ok(InsertCastVoteResult::SkipRetryFailure(
            CastVoteError::CiphertextAlreadyCast
        ))
    ));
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
fn ordinary_events_insert_valid_votes_without_async_processing() {
    let status = initial_cast_vote_status(&election_event(None)).unwrap();
    assert_eq!(status, CastVoteStatus::Valid);
}

#[test]
fn configured_datafix_events_insert_pending_votes() {
    let annotations = json!({
        "datafix:id": "external-event",
        "datafix:password_policy": r#"{"base":"password-only","size":6,"characters":"numeric"}"#,
        "datafix:voterview_request": r#"{"url":"https://example.invalid","usr":"user","psw":"secret","county_mun":"county"}"#
    });
    let status = initial_cast_vote_status(&election_event(Some(annotations))).unwrap();
    assert_eq!(status, CastVoteStatus::InProgress);
}

#[test]
fn malformed_datafix_configuration_fails_closed() {
    let annotations = json!({"datafix:id": "external-event"});
    assert!(matches!(
        initial_cast_vote_status(&election_event(Some(annotations))),
        Err(CastVoteError::InvalidDatafixConfiguration(_))
    ));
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
pub(super) mod database;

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

#[test]
fn jwt_authentication_seconds_preserve_grace_eligibility() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let presentation = ElectionPresentation {
        grace_period_policy: Some(EGracePeriodPolicy::GRACE_PERIOD_WITHOUT_ALERT),
        grace_period_secs: Some(120),
        ..Default::default()
    };
    let mut status = ElectionStatus {
        voting_status: VotingStatus::CLOSED,
        ..Default::default()
    };
    status.voting_period_dates.last_started_at = Some((close - Duration::hours(2)).into());
    status.voting_period_dates.last_stopped_at = Some(close.into());
    for offset in [-1, 1] {
        let authenticated = close + Duration::seconds(offset);
        let parsed = voter_authentication_time(Some(authenticated.timestamp())).unwrap();
        assert_eq!(parsed, authenticated);
        for scheduled in [false, true] {
            let result = check_status_with_loaded_election(
                close + Duration::seconds(30),
                parsed,
                VotingStatusChannel::ONLINE,
                false,
                VotingPeriodDates {
                    start_date: None,
                    end_date: scheduled.then(|| "2026-01-01T12:00:00Z".into()),
                },
                &status,
                &presentation,
                "election",
            );
            assert_eq!(
                result.is_ok(),
                offset < 0,
                "scheduled={scheduled}, auth offset={offset}"
            );
        }
    }
    for invalid in [None, Some(i64::MAX), Some(i64::MIN)] {
        assert!(voter_authentication_time(invalid).is_err());
    }
}

#[test]
fn kiosk_votes_require_a_kiosk_attestation_under_the_attested_policy() {
    let presentation: ElectionEventPresentation =
        serde_json::from_value(json!({"kiosk_channel_authentication_policy": "attested"})).unwrap();
    for attested in [
        None,
        Some(VotingStatusChannel::ONLINE),
        Some(VotingStatusChannel::TELEPHONE),
    ] {
        assert!(matches!(
            check_voting_channel_attestation(
                Some(&presentation),
                VotingStatusChannel::KIOSK,
                attested
            ),
            Err(CastVoteError::VotingChannelNotEnabled(_))
        ));
    }
    assert!(check_voting_channel_attestation(
        Some(&presentation),
        VotingStatusChannel::KIOSK,
        Some(VotingStatusChannel::KIOSK)
    )
    .is_ok());
    for channel in [
        VotingStatusChannel::ONLINE,
        VotingStatusChannel::EARLY_VOTING,
        VotingStatusChannel::TELEPHONE,
    ] {
        assert!(check_voting_channel_attestation(Some(&presentation), channel, None).is_ok());
    }
}

#[test]
fn kiosk_votes_keep_client_identity_without_the_attested_policy() {
    let default_presentation = ElectionEventPresentation::default();
    for presentation in [None, Some(&default_presentation)] {
        assert!(
            check_voting_channel_attestation(presentation, VotingStatusChannel::KIOSK, None)
                .is_ok()
        );
    }
}

/// The contests of a cast ballot have to be exactly those of a ballot style
/// published for the voter's area and election.
mod ballot_style_contests {
    use super::*;
    use sequent_core::ballot::{BallotStyle, Contest};
    use sequent_core::encrypt::{encrypt_decoded_contest, encrypt_decoded_multi_contest};
    use sequent_core::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest, get_writein_ballot_style,
    };
    use std::collections::HashSet;

    const VOTER_ID: &str = "voter";
    const OTHER_CONTEST_ID: &str = "8d5b1c4e-2a3f-4e6b-9c7d-0e1f2a3b4c5d";

    /// The ballot style of the fixture ballots, which has a single votable contest.
    fn ballot_style() -> BallotStyle {
        BallotStyle {
            contests: vec![get_test_contest()],
            ..get_writein_ballot_style()
        }
    }

    /// A set of contest ids, as the lookup of a published style returns them.
    fn contest_ids(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// The contests of the fixture ballot style.
    fn style_contest_ids() -> HashSet<String> {
        contest_ids(&[get_test_contest().id.as_str()])
    }

    /// A published ballot style row with the given EML.
    fn published_style(ballot_eml: Option<String>) -> PublishedBallotStyle {
        PublishedBallotStyle {
            id: Uuid::new_v4().to_string(),
            tenant_id: Uuid::new_v4().to_string(),
            election_id: Uuid::new_v4().to_string(),
            area_id: Some(Uuid::new_v4().to_string()),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            ballot_eml,
            ballot_signature: None,
            status: None,
            election_event_id: Uuid::new_v4().to_string(),
            deleted_at: None,
            ballot_publication_id: Uuid::new_v4().to_string(),
        }
    }

    /// The published styles of an area that has only the fixture ballot style.
    fn published_styles() -> Vec<HashSet<String>> {
        vec![style_contest_ids()]
    }

    /// The cast input for a ballot, with the ballot id that matches its content.
    fn single_input(signed: &SignedHashableBallot) -> InsertCastVoteInput {
        let hashable = HashableBallot::try_from(signed).unwrap();
        InsertCastVoteInput {
            ballot_id: hash_ballot(&hashable).unwrap(),
            election_id: Uuid::new_v4(),
            content: serde_json::to_string(signed).unwrap(),
        }
    }

    /// A ballot that encrypts each contest of the fixture ballot style on its own.
    fn signed_single_ballot() -> SignedHashableBallot {
        let auditable = encrypt_decoded_contest::<RistrettoCtx>(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &ballot_style(),
        )
        .unwrap();
        SignedHashableBallot::try_from(&auditable).unwrap()
    }

    /// A ballot that carries one copy of the encrypted contest for each of
    /// the given ids.
    fn single_input_with_contest_ids(ids: &[&str]) -> InsertCastVoteInput {
        let signed = signed_single_ballot();
        let contest = signed
            .deserialize_contests::<RistrettoCtx>()
            .unwrap()
            .remove(0);
        let contests: Vec<HashableBallotContest<RistrettoCtx>> = ids
            .iter()
            .map(|id| HashableBallotContest {
                contest_id: id.to_string(),
                ..contest.clone()
            })
            .collect();
        single_input(&SignedHashableBallot {
            contests: SignedHashableBallot::serialize_contests::<RistrettoCtx>(&contests).unwrap(),
            ..signed
        })
    }

    /// A ballot that encrypts all the contests of the fixture ballot style together.
    fn signed_multi_ballot() -> SignedHashableMultiBallot {
        let auditable = encrypt_decoded_multi_contest::<RistrettoCtx>(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &ballot_style(),
        )
        .unwrap();
        SignedHashableMultiBallot::try_from(&auditable).unwrap()
    }

    /// The cast input for a multi ballot, with the ballot id that matches its content.
    fn multi_input(signed: &SignedHashableMultiBallot) -> InsertCastVoteInput {
        let hashable = HashableMultiBallot::try_from(signed).unwrap();
        InsertCastVoteInput {
            ballot_id: hash_multi_ballot(&hashable).unwrap(),
            election_id: Uuid::new_v4(),
            content: serde_json::to_string(signed).unwrap(),
        }
    }

    /// A multi ballot that lists exactly the given contest ids.
    fn multi_input_with_contest_ids(ids: &[&str]) -> InsertCastVoteInput {
        let signed = signed_multi_ballot();
        let mut contests = signed.deserialize_contests::<RistrettoCtx>().unwrap();
        contests.contest_ids = ids.iter().map(|id| id.to_string()).collect();
        multi_input(&SignedHashableMultiBallot {
            contests: SignedHashableMultiBallot::serialize_contests::<RistrettoCtx>(&contests)
                .unwrap(),
            ..signed
        })
    }

    /// A ballot with each contest of the published style is accepted.
    #[test]
    fn ballot_with_every_style_contest_is_accepted() {
        let input = single_input(&signed_single_ballot());

        assert!(deserialize_and_check_ballot(&input, VOTER_ID, &published_styles()).is_ok());
    }

    /// A ballot that lacks a contest of the style is rejected, and the error names it.
    #[test]
    fn ballot_missing_a_style_contest_is_rejected() {
        let input = single_input(&signed_single_ballot());
        let published = vec![contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A ballot with no contests is rejected when the style has one.
    #[test]
    fn ballot_without_contests_is_rejected() {
        let input = single_input_with_contest_ids(&[]);

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A ballot with a contest that the style does not have is rejected, and the error
    /// names it.
    #[test]
    fn ballot_with_a_contest_outside_the_style_is_rejected() {
        let input = single_input_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A ballot that repeats a contest is rejected, even when it has every contest of
    /// the style.
    #[test]
    fn ballot_repeating_a_style_contest_is_rejected() {
        let contest_id = get_test_contest().id;
        let input = single_input_with_contest_ids(&[&contest_id, &contest_id]);

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(&contest_id)
        ));
    }

    /// No ballot is accepted for an area and election without a published ballot style.
    #[test]
    fn ballot_is_rejected_when_no_ballot_style_is_published() {
        let input = single_input(&signed_single_ballot());

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A ballot with no contests does not match an empty list of published styles
    /// either.
    #[test]
    fn ballot_without_contests_is_rejected_when_no_ballot_style_is_published() {
        let input = single_input_with_contest_ids(&[]);

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A style whose contests are all acclaimed has nothing to encrypt, so it matches a
    /// ballot with no contests.
    #[test]
    fn ballot_without_contests_is_accepted_for_a_style_without_votable_contests() {
        let input = single_input_with_contest_ids(&[]);

        assert!(deserialize_and_check_ballot(&input, VOTER_ID, &[HashSet::new()]).is_ok());
    }

    /// A ballot is accepted when it matches any one of the published styles.
    #[test]
    fn ballot_matching_any_published_style_is_accepted() {
        let input = single_input(&signed_single_ballot());
        let published = vec![contest_ids(&[OTHER_CONTEST_ID]), style_contest_ids()];

        assert!(deserialize_and_check_ballot(&input, VOTER_ID, &published).is_ok());
    }

    /// The contests of two published styles cannot be combined in one ballot.
    #[test]
    fn ballot_cannot_combine_the_contests_of_different_published_styles() {
        let input = single_input_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);
        let published = vec![style_contest_ids(), contest_ids(&[OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_ballot(&input, VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A multi ballot with each contest of the published style is accepted.
    #[test]
    fn multi_ballot_with_every_style_contest_is_accepted() {
        let input = multi_input(&signed_multi_ballot());

        assert!(deserialize_and_check_multi_ballot(&input, VOTER_ID, &published_styles()).is_ok());
    }

    /// A multi ballot that lacks a contest of the style is rejected, and the error names
    /// it.
    #[test]
    fn multi_ballot_missing_a_style_contest_is_rejected() {
        let input = multi_input(&signed_multi_ballot());
        let published = vec![contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_multi_ballot(&input, VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A multi ballot that lists a contest the style does not have is rejected, and the
    /// error names it.
    #[test]
    fn multi_ballot_with_a_contest_outside_the_style_is_rejected() {
        let input = multi_input_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);

        assert!(matches!(
            deserialize_and_check_multi_ballot(&input, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A multi ballot that lists a contest twice is rejected, even when it has every
    /// contest of the style.
    #[test]
    fn multi_ballot_repeating_a_style_contest_is_rejected() {
        let contest_id = get_test_contest().id;
        let input = multi_input_with_contest_ids(&[&contest_id, &contest_id]);

        assert!(matches!(
            deserialize_and_check_multi_ballot(&input, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(&contest_id)
        ));
    }

    /// No multi ballot is accepted for an area and election without a published ballot
    /// style.
    #[test]
    fn multi_ballot_is_rejected_when_no_ballot_style_is_published() {
        let input = multi_input(&signed_multi_ballot());

        assert!(matches!(
            deserialize_and_check_multi_ballot(&input, VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// Acclaimed contests are never encoded, so a ballot does not have to carry them.
    #[test]
    fn acclaimed_contests_are_not_required_from_the_ballot() {
        let acclaimed = Contest {
            id: OTHER_CONTEST_ID.to_string(),
            is_acclaimed: Some(true),
            ..get_test_contest()
        };
        let style = BallotStyle {
            contests: vec![get_test_contest(), acclaimed],
            ..ballot_style()
        };

        assert_eq!(
            votable_contest_ids(&serde_json::to_string(&style).unwrap()).unwrap(),
            style_contest_ids()
        );
    }

    /// A published style that cannot be parsed is an internal error, not a mismatch of
    /// the ballot.
    #[test]
    fn malformed_published_ballot_style_is_an_internal_error() {
        assert!(matches!(
            votable_contest_ids("{\"contests\": 1}"),
            Err(CastVoteError::CheckStatusInternalFailed(_))
        ));
    }

    /// A published style that cannot be parsed fails the same way on every attempt, so
    /// it is final.
    #[test]
    fn malformed_published_ballot_style_is_not_retried() {
        let style = published_style(Some("{\"contests\": 1}".to_string()));

        assert!(matches!(
            read_style_contest_ids(&style),
            Err(PublishedStylesError::Unreadable(
                CastVoteError::CheckStatusInternalFailed(_)
            ))
        ));
    }

    /// A published style stored without its EML cannot be read on another attempt
    /// either, so it is final.
    #[test]
    fn published_ballot_style_without_eml_is_not_retried() {
        let style = published_style(None);

        assert!(matches!(
            read_style_contest_ids(&style),
            Err(PublishedStylesError::Unreadable(
                CastVoteError::CheckStatusInternalFailed(_)
            ))
        ));
    }

    /// The contests of a readable published style are the votable contests of its EML.
    #[test]
    fn published_ballot_style_is_read_from_its_eml() {
        let style = published_style(Some(serde_json::to_string(&ballot_style()).unwrap()));

        assert_eq!(read_style_contest_ids(&style).unwrap(), style_contest_ids());
    }

    /// An unreadable published style is returned as a final result, so the cast is not
    /// retried.
    #[test]
    fn unreadable_published_style_ends_the_cast_without_a_retry() {
        let error = PublishedStylesError::Unreadable(CastVoteError::CheckStatusInternalFailed(
            "unreadable".to_string(),
        ));

        assert!(matches!(
            error.into_cast_vote_result(),
            Ok(InsertCastVoteResult::SkipRetryFailure(
                CastVoteError::CheckStatusInternalFailed(_)
            ))
        ));
    }

    /// A failed lookup of the published styles is returned as an error, so the cast is
    /// retried.
    #[test]
    fn failed_published_styles_lookup_is_returned_for_a_retry() {
        let error = PublishedStylesError::lookup_failed(anyhow!("connection reset"));

        assert!(matches!(
            error.into_cast_vote_result(),
            Err(CastVoteError::CheckStatusInternalFailed(_))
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

fn event_close_result(
    status: &ElectionStatus,
    now_secs: i64,
    is_early_voting_area: bool,
) -> Result<VotingStatusChannel, CastVoteError> {
    // The election has no close of its own; its event closes at 12:00.
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    check_status_with_close_dates(
        close + Duration::seconds(now_secs),
        close - Duration::minutes(5),
        VotingStatusChannel::ONLINE,
        is_early_voting_area,
        VotingPeriodDates::default(),
        &["2026-01-01T12:00:00Z".to_string()],
        status,
        &grace_presentation(),
        "election",
    )
}

#[test]
fn event_close_refuses_grace_to_voting_closed_by_hand_before_it() {
    // Closed by hand 30 seconds before the event's close: the stop-time grace
    // would accept a cast 30 seconds after it, the event's close doesn't.
    let status = online_status(VotingStatus::CLOSED, Some(-7200), None, Some(-30));
    assert_eq!(
        check_status_with_loaded_election(
            ISO8601::to_date("2026-01-01T12:00:30Z").unwrap(),
            ISO8601::to_date("2026-01-01T11:55:00Z").unwrap(),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates::default(),
            &status,
            &grace_presentation(),
            "election",
        )
        .unwrap(),
        VotingStatusChannel::ONLINE
    );
    for now_secs in [-10, 30] {
        assert!(
            matches!(
                event_close_result(&status, now_secs, false),
                Err(CastVoteError::CheckStatusFailed(_))
            ),
            "cast at {now_secs}s"
        );
    }
}

#[test]
fn event_close_grants_grace_only_to_voting_open_at_it() {
    let closed_by_the_event = online_status(VotingStatus::CLOSED, Some(-7200), None, Some(0));
    assert_eq!(
        event_close_result(&closed_by_the_event, 30, false).unwrap(),
        VotingStatusChannel::ONLINE
    );
    assert!(event_close_result(&closed_by_the_event, 121, false).is_err());
    for (label, status) in [
        (
            "paused at the close",
            online_status(VotingStatus::CLOSED, Some(-7200), Some(-60), Some(0)),
        ),
        (
            "resumed after the close",
            online_status(VotingStatus::CLOSED, Some(10), Some(-60), Some(20)),
        ),
        (
            "never started",
            online_status(VotingStatus::CLOSED, None, None, Some(0)),
        ),
    ] {
        assert!(event_close_result(&status, 30, false).is_err(), "{label}");
    }
}

#[test]
fn event_close_leaves_early_voting_and_open_voting_as_they_were() {
    let early_voting = ElectionStatus {
        voting_status: VotingStatus::NOT_STARTED,
        early_voting_status: VotingStatus::OPEN,
        ..Default::default()
    };
    assert_eq!(
        event_close_result(&early_voting, -3600, true).unwrap(),
        VotingStatusChannel::EARLY_VOTING
    );
    let open = online_status(VotingStatus::OPEN, Some(-7200), None, None);
    for now_secs in [-60, 3600] {
        assert_eq!(
            event_close_result(&open, now_secs, false).unwrap(),
            VotingStatusChannel::ONLINE
        );
    }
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
fn event_close_is_the_end_that_closed_voting() {
    // Two event-wide ENDs, at 12:00 and 13:00, both run; grace lasts 120 s.
    let ends = [
        "2026-01-01T13:00:00Z".to_string(),
        "2026-01-01T12:00:00Z".to_string(),
    ];
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let cast = |status: &ElectionStatus, now_secs: i64, auth_secs: i64| {
        check_status_with_close_dates(
            close + Duration::seconds(now_secs),
            close + Duration::seconds(auth_secs),
            VotingStatusChannel::ONLINE,
            false,
            VotingPeriodDates::default(),
            &ends,
            status,
            &grace_presentation(),
            "election",
        )
    };

    // Closed by the 12:00 END: grace runs from 12:00, not from 13:00.
    let closed_at_noon = online_status(VotingStatus::CLOSED, Some(-7200), None, Some(2));
    assert!(cast(&closed_at_noon, 30, -300).is_ok());
    assert!(cast(&closed_at_noon, 121, -300).is_err());
    // Closed by hand before both: no grace.
    let closed_by_hand = online_status(VotingStatus::CLOSED, Some(-7200), None, Some(-30));
    assert!(cast(&closed_by_hand, 30, -300).is_err());
    // Reopened by hand at 12:30 and closed by the 13:00 END: grace runs from 13:00.
    let closed_at_one = online_status(VotingStatus::CLOSED, Some(1800), None, Some(3602));
    assert!(cast(&closed_at_one, 3630, 3300).is_ok());
    assert!(cast(&closed_at_one, 3721, 3300).is_err());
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
