// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn grace_applies_only_to_voting_open_at_the_scheduled_close() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    // Offsets in minutes from the scheduled close.
    let dates = |started: Option<i64>, paused: Option<i64>, stopped: Option<i64>| {
        let at = |m: i64| (close + Duration::minutes(m)).with_timezone(&chrono::Utc);
        PeriodDates {
            last_started_at: started.map(at),
            last_paused_at: paused.map(at),
            last_stopped_at: stopped.map(at),
            ..Default::default()
        }
    };
    let open_at_close =
        |status: VotingStatus, d: PeriodDates| was_open_at_scheduled_close(&status, &d, close);

    // Still open, or started and closed by the scheduled end at or after the
    // close, also after a pause it was resumed from before the close.
    assert!(open_at_close(VotingStatus::OPEN, dates(None, None, None)));
    assert!(open_at_close(
        VotingStatus::OPEN,
        dates(Some(-30), Some(-60), None)
    ));
    assert!(open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-120), None, Some(0))
    ));
    assert!(open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-120), None, Some(1))
    ));
    assert!(open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-30), Some(-60), Some(0))
    ));
    // Closed by hand before the scheduled close.
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-120), None, Some(-60))
    ));
    // Paused at the close, then closed by the scheduled end.
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-120), Some(-60), Some(0))
    ));
    // Never started: not started, or closed without a start.
    assert!(!open_at_close(
        VotingStatus::NOT_STARTED,
        dates(None, None, None)
    ));
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(None, None, Some(0))
    ));
    // Closed with no stop time, or paused now.
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(Some(-120), None, None)
    ));
    assert!(!open_at_close(
        VotingStatus::PAUSED,
        dates(Some(-120), Some(-1), None)
    ));
    // Paused before the close and resumed after it, still open or closed
    // again; or started only after the close.
    assert!(!open_at_close(
        VotingStatus::OPEN,
        dates(Some(1), Some(-60), None)
    ));
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(Some(1), Some(-60), Some(2))
    ));
    assert!(!open_at_close(
        VotingStatus::OPEN,
        dates(Some(1), None, None)
    ));
    assert!(!open_at_close(
        VotingStatus::CLOSED,
        dates(Some(1), None, Some(2))
    ));

    // Without a scheduled close, grace extends only voting running when it
    // was closed: not voting paused before an event-wide or manual close.
    assert!(was_running_until_stopped(&dates(Some(-120), None, Some(0))));
    assert!(was_running_until_stopped(&dates(
        Some(-30),
        Some(-60),
        Some(0)
    )));
    assert!(!was_running_until_stopped(&dates(
        Some(-120),
        Some(-60),
        Some(0)
    )));
    assert!(!was_running_until_stopped(&dates(None, None, Some(0))));
}

#[test]
fn event_close_date_is_the_end_that_closed_voting() {
    let (tenant, event) = ("tenant", "event");
    let end_schedule = |election_id: Option<&str>, created_min: i64, date: &str| ScheduledEvent {
        id: format!("{election_id:?}-{date}"),
        tenant_id: Some(tenant.to_string()),
        election_event_id: Some(event.to_string()),
        created_at: Some(
            ISO8601::to_date("2026-01-01T00:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc)
                + Duration::minutes(created_min),
        ),
        stopped_at: None,
        archived_at: None,
        labels: None,
        annotations: None,
        event_processor: Some(EventProcessors::END_VOTING_PERIOD),
        cron_config: Some(CronConfig {
            cron: None,
            scheduled_date: Some(date.to_string()),
        }),
        event_payload: Some(serde_json::json!({ "election_id": election_id })),
        task_id: Some(generate_manage_date_task_name(
            tenant,
            event,
            election_id,
            &EventProcessors::END_VOTING_PERIOD,
        )),
    };
    let at = |time: &str| ISO8601::to_date(&format!("2026-01-01T{time}Z")).unwrap();
    let stopped_at = |time: Option<&str>| PeriodDates {
        last_stopped_at: time.map(|time| at(time).with_timezone(&chrono::Utc)),
        ..Default::default()
    };
    // Two event-wide ENDs, at 12:00 and a newer one at 13:00: each one runs.
    let noon = end_schedule(None, 0, "2026-01-01T12:00:00Z");
    let one = end_schedule(None, 10, "2026-01-01T13:00:00Z");
    for schedules in [
        vec![noon.clone(), one.clone()],
        vec![one.clone(), noon.clone()],
    ] {
        let close = |stopped| event_close_date(&schedules, tenant, event, &stopped_at(stopped));
        // Stopped by the 12:00 or the 13:00 END: that one is the close.
        assert_eq!(close(Some("12:00:02")), Some(at("12:00:00")));
        assert_eq!(close(Some("13:00:02")), Some(at("13:00:00")));
        // Stopped by hand before both, or not stopped: the earliest.
        assert_eq!(close(Some("11:59:30")), Some(at("12:00:00")));
        assert_eq!(close(None), Some(at("12:00:00")));
    }
    // An election's own close isn't the event's.
    let own = end_schedule(Some("election"), 20, "2026-01-01T11:00:00Z");
    assert_eq!(
        event_close_date(&[own], tenant, event, &stopped_at(None)),
        None
    );
    assert_eq!(
        event_close_date(&[], tenant, event, &stopped_at(None)),
        None
    );
}

#[test]
fn event_close_decides_the_grace_of_a_closed_election_without_its_own() {
    let close = ISO8601::to_date("2026-01-01T12:00:00Z").unwrap();
    let at = |s: i64| close + Duration::seconds(s);
    let dates = |started: Option<i64>, paused: Option<i64>, stopped: i64| PeriodDates {
        last_started_at: started.map(|s| at(s).with_timezone(&chrono::Utc)),
        last_paused_at: paused.map(|s| at(s).with_timezone(&chrono::Utc)),
        last_stopped_at: Some(at(stopped).with_timezone(&chrono::Utc)),
        ..Default::default()
    };
    let grace = Duration::seconds(120);
    let applies = |now: i64, d: &PeriodDates, event_close: bool| {
        unscheduled_grace_applies(at(now), at(-300), d, event_close.then_some(close), grace)
    };

    // Closed by hand 30 seconds before the event's close: the stop-time grace
    // would accept a cast 30 seconds after it, the event's close doesn't.
    let by_hand = dates(Some(-7200), None, -30);
    assert!(applies(30, &by_hand, false));
    assert!(!applies(-10, &by_hand, true));
    assert!(!applies(30, &by_hand, true));
    // Closed by the event's close: grace until the close plus the grace.
    let by_the_event = dates(Some(-7200), None, 0);
    assert!(applies(30, &by_the_event, true));
    assert!(!applies(121, &by_the_event, true));
    // Paused at the event's close, or resumed after it: no grace.
    assert!(!applies(30, &dates(Some(-7200), Some(-60), 0), true));
    assert!(!applies(30, &dates(Some(10), Some(-60), 20), true));
}

/// The contests of a cast ballot have to be exactly those of a ballot style
/// published for the voter's area and election.
mod ballot_style_contests {
    use super::*;
    use sequent_core::ballot::Contest;
    use sequent_core::encrypt::{encrypt_decoded_contest, encrypt_decoded_multi_contest};
    use sequent_core::fixtures::ballot_codec::{
        get_test_contest, get_test_decoded_vote_contest, get_writein_ballot_style,
    };

    const VOTER_ID: &str = "voter";
    const OTHER_CONTEST_ID: &str = "8d5b1c4e-2a3f-4e6b-9c7d-0e1f2a3b4c5d";

    /// The ballot style of the fixture ballots, which has a single contest.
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

    /// A ballot that encrypts each contest of the fixture ballot style on its own.
    fn single_ballot() -> HashableBallot {
        let auditable = encrypt_decoded_contest::<RistrettoCtx>(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &ballot_style(),
        )
        .unwrap();
        HashableBallot::try_from(&auditable).unwrap()
    }

    /// The fixture ballot as it arrives in a cast request.
    fn single_content() -> String {
        serde_json::to_string(&single_ballot()).unwrap()
    }

    /// A ballot that carries one copy of the encrypted contest for each of
    /// the given ids.
    fn single_content_with_contest_ids(ids: &[&str]) -> String {
        let ballot = single_ballot();
        let contest = ballot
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
        serde_json::to_string(&HashableBallot {
            contests: HashableBallot::serialize_contests::<RistrettoCtx>(&contests).unwrap(),
            ..ballot
        })
        .unwrap()
    }

    /// A ballot that encrypts all the contests of the fixture ballot style together.
    fn multi_ballot() -> HashableMultiBallot {
        let auditable = encrypt_decoded_multi_contest::<RistrettoCtx>(
            &RistrettoCtx,
            &vec![get_test_decoded_vote_contest()],
            &ballot_style(),
        )
        .unwrap();
        HashableMultiBallot::try_from(&auditable).unwrap()
    }

    /// The fixture multi ballot as it arrives in a cast request.
    fn multi_content() -> String {
        serde_json::to_string(&multi_ballot()).unwrap()
    }

    /// A multi ballot that lists exactly the given contest ids.
    fn multi_content_with_contest_ids(ids: &[&str]) -> String {
        let ballot = multi_ballot();
        let mut contests = ballot.deserialize_contests::<RistrettoCtx>().unwrap();
        contests.contest_ids = ids.iter().map(|id| id.to_string()).collect();
        serde_json::to_string(&HashableMultiBallot {
            contests: HashableMultiBallot::serialize_contests::<RistrettoCtx>(&contests).unwrap(),
            ..ballot
        })
        .unwrap()
    }

    /// A ballot with each contest of the published style is accepted.
    #[test]
    fn ballot_with_every_style_contest_is_accepted() {
        assert!(
            deserialize_and_check_ballot(&single_content(), VOTER_ID, &published_styles()).is_ok()
        );
    }

    /// A ballot that lacks a contest of the style is rejected, and the error names it.
    #[test]
    fn ballot_missing_a_style_contest_is_rejected() {
        let published = vec![contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_ballot(&single_content(), VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A ballot with no contests is rejected when the style has one.
    #[test]
    fn ballot_without_contests_is_rejected() {
        let content = single_content_with_contest_ids(&[]);

        assert!(matches!(
            deserialize_and_check_ballot(&content, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A ballot with a contest that the style does not have is rejected, and the error
    /// names it.
    #[test]
    fn ballot_with_a_contest_outside_the_style_is_rejected() {
        let content = single_content_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);

        assert!(matches!(
            deserialize_and_check_ballot(&content, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A ballot that repeats a contest is rejected, even when it has every contest of
    /// the style.
    #[test]
    fn ballot_repeating_a_style_contest_is_rejected() {
        let contest_id = get_test_contest().id;
        let content = single_content_with_contest_ids(&[&contest_id, &contest_id]);

        assert!(matches!(
            deserialize_and_check_ballot(&content, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(&contest_id)
        ));
    }

    /// No ballot is accepted for an area and election without a published ballot style.
    #[test]
    fn ballot_is_rejected_when_no_ballot_style_is_published() {
        assert!(matches!(
            deserialize_and_check_ballot(&single_content(), VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A ballot with no contests does not match an empty list of published styles
    /// either.
    #[test]
    fn ballot_without_contests_is_rejected_when_no_ballot_style_is_published() {
        let content = single_content_with_contest_ids(&[]);

        assert!(matches!(
            deserialize_and_check_ballot(&content, VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// A style without contests has nothing to encrypt, so it matches a ballot with
    /// no contests.
    #[test]
    fn ballot_without_contests_is_accepted_for_a_style_without_contests() {
        let content = single_content_with_contest_ids(&[]);

        assert!(deserialize_and_check_ballot(&content, VOTER_ID, &[HashSet::new()]).is_ok());
    }

    /// A ballot is accepted when it matches any one of the published styles.
    #[test]
    fn ballot_matching_any_published_style_is_accepted() {
        let published = vec![contest_ids(&[OTHER_CONTEST_ID]), style_contest_ids()];

        assert!(deserialize_and_check_ballot(&single_content(), VOTER_ID, &published).is_ok());
    }

    /// The contests of two published styles cannot be combined in one ballot.
    #[test]
    fn ballot_cannot_combine_the_contests_of_different_published_styles() {
        let content = single_content_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);
        let published = vec![style_contest_ids(), contest_ids(&[OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_ballot(&content, VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// The fixture ballot with its contest ciphertext also cast under
    /// `OTHER_CONTEST_ID`, as a voter copying it into another contest would.
    fn content_repeating_ciphertext_of(original: &HashableBallot) -> String {
        let contest = original
            .deserialize_contests::<RistrettoCtx>()
            .unwrap()
            .remove(0);
        let contests = vec![
            contest.clone(),
            HashableBallotContest {
                contest_id: OTHER_CONTEST_ID.to_string(),
                ..contest
            },
        ];
        serde_json::to_string(&HashableBallot {
            contests: HashableBallot::serialize_contests::<RistrettoCtx>(&contests).unwrap(),
            ..original.clone()
        })
        .unwrap()
    }

    /// A ciphertext copied into another ballot has the fingerprint of the
    /// original, and a ciphertext repeated within a ballot is fingerprinted once.
    #[test]
    fn copied_ciphertext_keeps_its_fingerprint() {
        let original = single_ballot();
        let (_, _, original_fingerprints) = deserialize_and_check_ballot(
            &serde_json::to_string(&original).unwrap(),
            VOTER_ID,
            &published_styles(),
        )
        .unwrap();
        let copy = content_repeating_ciphertext_of(&original);
        let published = vec![contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])];
        let (_, _, copy_fingerprints) =
            deserialize_and_check_ballot(&copy, "other-voter", &published).unwrap();

        assert_eq!(original_fingerprints.len(), 1);
        assert_eq!(copy_fingerprints, original_fingerprints);
        assert_ne!(
            deserialize_and_check_ballot(&single_content(), VOTER_ID, &published_styles())
                .unwrap()
                .2,
            original_fingerprints
        );
    }

    /// A multi ballot has one ciphertext, so one fingerprint.
    #[test]
    fn multi_ballot_has_one_fingerprint() {
        let (_, _, fingerprints) =
            deserialize_and_check_multi_ballot(&multi_content(), VOTER_ID, &published_styles())
                .unwrap();

        assert_eq!(fingerprints.len(), 1);
    }

    /// The insert error is mapped by the message the cast_vote trigger raises.
    #[test]
    fn ciphertext_already_cast_message_matches_the_trigger() {
        assert_eq!(
            CastVoteError::CiphertextAlreadyCast.to_string(),
            "ciphertext_already_cast"
        );
    }

    /// A multi ballot with each contest of the published style is accepted.
    #[test]
    fn multi_ballot_with_every_style_contest_is_accepted() {
        assert!(deserialize_and_check_multi_ballot(
            &multi_content(),
            VOTER_ID,
            &published_styles()
        )
        .is_ok());
    }

    /// A multi ballot that lacks a contest of the style is rejected, and the error names
    /// it.
    #[test]
    fn multi_ballot_missing_a_style_contest_is_rejected() {
        let published = vec![contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])];

        assert!(matches!(
            deserialize_and_check_multi_ballot(&multi_content(), VOTER_ID, &published),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A multi ballot that lists a contest the style does not have is rejected, and the
    /// error names it.
    #[test]
    fn multi_ballot_with_a_contest_outside_the_style_is_rejected() {
        let content = multi_content_with_contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID]);

        assert!(matches!(
            deserialize_and_check_multi_ballot(&content, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(OTHER_CONTEST_ID)
        ));
    }

    /// A multi ballot that lists a contest twice is rejected, even when it has every
    /// contest of the style.
    #[test]
    fn multi_ballot_repeating_a_style_contest_is_rejected() {
        let contest_id = get_test_contest().id;
        let content = multi_content_with_contest_ids(&[&contest_id, &contest_id]);

        assert!(matches!(
            deserialize_and_check_multi_ballot(&content, VOTER_ID, &published_styles()),
            Err(CastVoteError::BallotStyleMismatch(message)) if message.contains(&contest_id)
        ));
    }

    /// No multi ballot is accepted for an area and election without a published ballot
    /// style.
    #[test]
    fn multi_ballot_is_rejected_when_no_ballot_style_is_published() {
        assert!(matches!(
            deserialize_and_check_multi_ballot(&multi_content(), VOTER_ID, &[]),
            Err(CastVoteError::BallotStyleMismatch(_))
        ));
    }

    /// Every contest of a ballot style is required from the ballot.
    #[test]
    fn every_contest_of_a_published_style_is_required_from_the_ballot() {
        let other_contest = Contest {
            id: OTHER_CONTEST_ID.to_string(),
            ..get_test_contest()
        };
        let style = BallotStyle {
            contests: vec![get_test_contest(), other_contest],
            ..ballot_style()
        };

        assert_eq!(
            votable_contest_ids(&serde_json::to_string(&style).unwrap()).unwrap(),
            contest_ids(&[&get_test_contest().id, OTHER_CONTEST_ID])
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

    /// The contests of a readable published style are the contests of its EML.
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
