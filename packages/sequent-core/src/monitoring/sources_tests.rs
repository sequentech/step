// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use strum::IntoEnumIterator;

#[test]
fn only_sources_whose_facts_the_platform_records_are_connected() {
    use DataSourceId::*;
    let producer = |source: DataSourceId| source.spec().producer;
    for source in [
        VoterTurnout,
        TestVoting,
        EnrollmentDecisions,
        PollStatus,
        FinalTestingLockdown,
        CountingTransmission,
        VotingEnrollmentActivity,
        AccessSecurity,
    ] {
        assert_eq!(producer(source), Producer::Available, "{source}");
    }
    let interim = [
        (VotingCredentials, InterimRule::CredentialsAtPasswordSet),
        (AttackDetections, InterimRule::DetectionsBySignInRules),
        (Helpdesk, InterimRule::IssuesRecordedInStep),
    ];
    for (source, rule) in interim {
        assert_eq!(producer(source), Producer::Interim(rule), "{source}");
    }
    assert!(
        DataSourceId::iter().all(|source| producer(source).counts()),
        "no source is left pending"
    );
    assert_eq!(DataSourceId::iter().count(), 11);
}

/// Attack detections are counted by Step's sign-in rules until a detection
/// feed exists, by category, for the whole event.
#[test]
fn attack_detections_are_counted_by_sign_in_rules_until_a_feed_exists() {
    let rule = InterimRule::DetectionsBySignInRules;
    let spec = DataSourceId::AttackDetections.spec();
    assert_eq!(spec.producer, Producer::Interim(rule));
    assert_eq!(rule.stands_in_for(), PendingProducer::AttackDetectionFeed);
    assert_eq!(rule.notice(), Notice::DetectionsBySignInRules);
    assert_eq!(spec.counting_unit, CountingUnit::Detections);
    assert_eq!(spec.measures, [Measure::Detections]);
    assert!(spec.counts_per_hour(Measure::Detections));
    assert!(spec.may_group_by("category"));
    for dimension in ["region", "post", "country"] {
        assert!(!spec.may_group_by(dimension), "{dimension}");
    }
    assert_eq!(
        DetectionCategory::iter()
            .map(|category| (category.to_string(), category.label()))
            .collect::<Vec<_>>(),
        [
            ("brute_force".to_string(), "Brute force"),
            ("credential_stuffing".to_string(), "Credential stuffing"),
            ("otp_abuse".to_string(), "OTP abuse"),
        ]
    );
    assert_eq!(
        "otp_abuse".parse::<DetectionCategory>(),
        Ok(DetectionCategory::OtpAbuse)
    );
    assert!("bot_traffic".parse::<DetectionCategory>().is_err());
}

/// Helpdesk issues are the ones recorded in Step until a helpdesk system is
/// connected; an issue is pending until it is resolved.
#[test]
fn helpdesk_issues_are_recorded_in_step_until_a_helpdesk_is_connected() {
    let rule = InterimRule::IssuesRecordedInStep;
    let spec = DataSourceId::Helpdesk.spec();
    assert_eq!(spec.producer, Producer::Interim(rule));
    assert_eq!(rule.stands_in_for(), PendingProducer::HelpdeskIntegration);
    assert_eq!(rule.notice(), Notice::IssuesRecordedInStep);
    assert_eq!(spec.counting_unit, CountingUnit::ReportedIssues);
    assert_eq!(spec.measures, [Measure::Issues, Measure::PendingIssues]);
    assert!(spec.counts_per_hour(Measure::Issues));
    for dimension in ["region", "post", "category"] {
        assert!(spec.may_group_by(dimension), "{dimension}");
    }
    use HelpdeskIssueStatus as S;
    assert_eq!(
        S::iter()
            .map(|status| status.to_string())
            .collect::<Vec<_>>(),
        ["OPEN", "IN_PROGRESS", "RESOLVED"]
    );
    assert!(S::Open.is_pending());
    assert!(S::InProgress.is_pending());
    assert!(!S::Resolved.is_pending());
    assert_eq!("IN_PROGRESS".parse::<S>(), Ok(S::InProgress));
    assert!("CLOSED".parse::<S>().is_err());
}

/// Credentials are counted by a stand-in until DEV-ENROLLMENT's event
/// exists: the rule names the producer it stands in for and the notice its
/// figures carry, so replacing it is one change to the source's contract.
#[test]
fn credentials_are_counted_at_the_password_until_their_event_exists() {
    let rule = InterimRule::CredentialsAtPasswordSet;
    assert_eq!(
        DataSourceId::VotingCredentials.spec().producer,
        Producer::Interim(rule)
    );
    assert_eq!(rule.stands_in_for(), PendingProducer::CredentialIssuedEvent);
    assert_eq!(rule.notice(), Notice::CredentialsIssuedWhenPasswordSet);
    assert!(Producer::Interim(rule).counts());
    assert!(Producer::Available.counts());
    assert!(!Producer::Pending(rule.stands_in_for()).counts());
    let spec = DataSourceId::VotingCredentials.spec();
    assert_eq!(spec.counting_unit, CountingUnit::ApprovedVoters);
    assert!(spec.counts_per_hour(Measure::CredentialsIssued));
}

/// Test voting counts the pre-enrolled voters who cast a ballot in an ERT
/// test twin, each once, and puts the test votes in hours; its Posts are
/// the official ones the twins copy.
#[test]
fn test_voting_counts_pre_enrolled_voters_who_cast_a_test_ballot() {
    let spec = DataSourceId::TestVoting.spec();
    assert_eq!(spec.producer, Producer::Available);
    assert_eq!(spec.counting_unit, CountingUnit::DistinctPreEnrolledVoters);
    assert_eq!(spec.measures, [Measure::PreEnrolled, Measure::TestVoted]);
    assert!(spec.counts_per_hour(Measure::TestVoted));
    assert!(!spec.counts_per_hour(Measure::PreEnrolled));
    for dimension in ["region", "post", "country"] {
        assert!(spec.may_group_by(dimension), "{dimension}");
    }
    assert_eq!(spec.voter_dimensions, VoterDimensions::Configured);
}

/// Final testing and lockdown counts Posts: each is not tested, tested or
/// locked down, and a locked down Post was tested.
#[test]
fn final_testing_counts_posts_tested_and_locked_down() {
    use PostState as S;
    let spec = DataSourceId::FinalTestingLockdown.spec();
    assert_eq!(spec.producer, Producer::Available);
    assert_eq!(spec.counting_unit, CountingUnit::PostsInScope);
    assert_eq!(
        spec.measures,
        [Measure::Posts, Measure::Tested, Measure::LockedDown]
    );
    assert_eq!(spec.states, [S::NotTested, S::Tested, S::LockedDown]);
    let reached = |state: PostState| {
        spec.measures
            .iter()
            .filter(|measure| state.has_reached(**measure))
            .copied()
            .collect::<Vec<_>>()
    };
    assert_eq!(reached(S::NotTested), [Measure::Posts]);
    assert_eq!(reached(S::Tested), [Measure::Posts, Measure::Tested]);
    assert_eq!(
        reached(S::LockedDown),
        [Measure::Posts, Measure::Tested, Measure::LockedDown]
    );
}

/// Failed sign-ins split by whether the username named an account, and
/// forgot-password requests beside completed resets: all attempts.
#[test]
fn sign_in_failures_split_by_account_and_reset_requests_are_counted() {
    let spec = DataSourceId::AccessSecurity.spec();
    assert_eq!(spec.counting_unit, CountingUnit::Attempts);
    for measure in [
        Measure::LoginFailuresValidUser,
        Measure::LoginFailuresUnregistered,
        Measure::PasswordResetRequests,
    ] {
        assert!(spec.has_measure(measure), "{measure}");
        assert!(spec.counts_per_hour(measure), "{measure}");
    }
    assert_eq!(
        Measure::LoginFailuresValidUser.to_string(),
        "login_failures_valid_user"
    );
}

/// "First valid vote or approval per voter": credentials are issued by a
/// producer that does not exist yet, so the activity source must not offer
/// them — a connected source would show a count it never made.
#[test]
fn activity_counts_first_votes_and_approvals_only() {
    let spec = DataSourceId::VotingEnrollmentActivity.spec();
    assert_eq!(spec.counting_unit, CountingUnit::FirstEventPerVoter);
    assert_eq!(spec.measures, [Measure::Approved, Measure::Voted]);
}

#[test]
fn a_connected_source_offers_no_measure_only_a_pending_producer_counts() {
    let pending_only = [Measure::CredentialsIssued];
    for source in DataSourceId::iter() {
        let spec = source.spec();
        if spec.producer != Producer::Available {
            continue;
        }
        for measure in pending_only {
            assert!(!spec.has_measure(measure), "{source} offers {measure}");
        }
    }
}

#[test]
fn every_source_can_be_queried_and_post_sources_say_how_posts_stand() {
    for source in DataSourceId::iter() {
        let spec = source.spec();
        assert!(!spec.measures.is_empty(), "{source}");
        assert!(spec.has_template(QueryTemplate::Summary), "{source}");
        let counts_posts = spec.counting_unit == CountingUnit::PostsInScope;
        assert_eq!(
            spec.has_template(QueryTemplate::ByPost),
            counts_posts,
            "{source}"
        );
        assert_eq!(!spec.states.is_empty(), counts_posts, "{source}");
    }
}

#[test]
fn a_milestone_stays_reached_but_a_pause_or_failure_only_lasts() {
    use Measure as M;
    use PostState as S;
    assert!(S::Closed.has_reached(M::Opened));
    assert!(S::Closed.has_reached(M::Initialized));
    assert!(!S::Closed.has_reached(M::Paused));
    assert!(S::Paused.has_reached(M::Opened));
    assert!(!S::NotInitialized.has_reached(M::Initialized));
    assert!(S::TransmissionFailed.has_reached(M::Tallied));
    assert!(!S::TransmissionFailed.has_reached(M::Transmitted));
    assert!(S::LockedDown.has_reached(M::Tested));
    // Every Post-counting source: each state is a Post, and each milestone
    // measure is reached by at least one of its states.
    for source in DataSourceId::iter() {
        let spec = source.spec();
        if spec.states.is_empty() {
            continue;
        }
        for measure in spec.measures {
            assert!(
                spec.states.iter().any(|state| state.has_reached(*measure)),
                "{source}: no state reaches {measure}"
            );
        }
    }
}

/// Helpdesk issues and attack detections come in categories, which a
/// widget breaks them down by.
#[test]
fn issues_and_detections_can_be_broken_down_by_category() {
    for source in [DataSourceId::Helpdesk, DataSourceId::AttackDetections] {
        assert!(source.spec().may_group_by("category"), "{source}");
        assert!(
            source.spec().has_template(QueryTemplate::ByGroup),
            "{source}"
        );
    }
    assert!(!DataSourceId::VoterTurnout.spec().may_group_by("category"));
}

/// A measure a source counts per hour is one it counts at all; each source
/// that offers the timeseries template counts at least one per hour, and one
/// that does not counts none.
#[test]
fn series_measures_are_measures_of_a_source_with_a_timeseries() {
    for source in DataSourceId::iter() {
        let spec = source.spec();
        for measure in spec.series_measures {
            assert!(spec.has_measure(*measure), "{source}: {measure}");
        }
        assert_eq!(
            spec.has_template(QueryTemplate::Timeseries),
            !spec.series_measures.is_empty(),
            "{source}"
        );
    }
    let turnout = DataSourceId::VoterTurnout.spec();
    assert!(turnout.counts_per_hour(Measure::Voted));
    assert!(!turnout.counts_per_hour(Measure::Registered));
    assert!(!turnout.counts_per_hour(Measure::PreEnrolled));
    // The numerator of a share of the pre-enrolled, not a series of its own.
    assert!(!turnout.counts_per_hour(Measure::VotedPreEnrolled));
}
