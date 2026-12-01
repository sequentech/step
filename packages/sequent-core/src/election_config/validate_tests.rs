// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Unit-test code.
// Coverage exclusion: scripts/coverage/profiles.toml.

//! Tests for [`super::validate`].
//!
//! Each starts from a bundle that passes and breaks exactly one thing, so a
//! failure names the rule rather than a pile of unrelated problems. The builder
//! below is deliberately the smallest bundle that validates cleanly — if it ever
//! stops doing so, [`a_sound_bundle_has_no_errors`] fails first and says why.

use super::problem::{Code, Severity};
use super::schema::ImportElectionEventSchema;
use super::validate::{validate, COUNTING_ALGORITHMS, PREFERENTIAL_ALGORITHMS};
use crate::types::ceremonies::CountingAlgType;
use std::str::FromStr;

const TENANT: &str = "3f0c9d21-7b4e-4a55-9c3a-1d2e5f6a7b80";

/// A bundle that validates cleanly: one election, one contest with two
/// candidates, a parent area and a leaf that carries the ballot.
fn sound() -> ImportElectionEventSchema {
    let json = serde_json::json!({
        "tenant_id": TENANT,
        "keycloak_event_realm": null,
        "election_event": {
            "id": "e0000000-0000-5000-8000-000000000000",
            "tenant_id": TENANT,
            "is_archived": false,
            "encryption_protocol": "RSA256"
        },
        "elections": [{
            "id": "e1000000-0000-5000-8000-000000000000",
            "tenant_id": TENANT,
            "election_event_id": "e0000000-0000-5000-8000-000000000000",
            "external_id": "officers"
        }],
        "contests": [{
            "id": "c1000000-0000-5000-8000-000000000000",
            "tenant_id": TENANT,
            "election_event_id": "e0000000-0000-5000-8000-000000000000",
            "election_id": "e1000000-0000-5000-8000-000000000000",
            "external_id": "president",
            "min_votes": 0,
            "max_votes": 1,
            "winning_candidates_num": 1,
            "voting_type": "non-preferential",
            "counting_algorithm": "plurality-at-large"
        }],
        "candidates": [
            {
                "id": "d1000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": "e0000000-0000-5000-8000-000000000000",
                "contest_id": "c1000000-0000-5000-8000-000000000000",
                "external_id": "pres-a"
            },
            {
                "id": "d2000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": "e0000000-0000-5000-8000-000000000000",
                "contest_id": "c1000000-0000-5000-8000-000000000000",
                "external_id": "pres-b"
            }
        ],
        "areas": [
            {
                "id": "a1000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": "e0000000-0000-5000-8000-000000000000",
                "name": "North Region"
            },
            {
                "id": "a2000000-0000-5000-8000-000000000000",
                "tenant_id": TENANT,
                "election_event_id": "e0000000-0000-5000-8000-000000000000",
                "name": "North Local 1",
                "parent_id": "a1000000-0000-5000-8000-000000000000"
            }
        ],
        "area_contests": [{
            "id": "b1000000-0000-5000-8000-000000000000",
            "area_id": "a2000000-0000-5000-8000-000000000000",
            "contest_id": "c1000000-0000-5000-8000-000000000000"
        }],
        "scheduled_events": null,
        "reports": [],
        "keys_ceremonies": [],
        "applications": []
    });
    serde_json::from_value(json).expect("the sound fixture should deserialize")
}

/// Every error code the report carries, for terse assertions.
fn error_codes(bundle: &ImportElectionEventSchema) -> Vec<Code> {
    validate(bundle)
        .problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .map(|problem| problem.code)
        .collect()
}

#[test]
fn a_sound_bundle_has_no_errors() {
    let report = validate(&sound());
    assert!(
        !report.has_errors(),
        "the fixture should validate cleanly, but got:\n{report}"
    );
}

// -- identity ---------------------------------------------------------------

#[test]
fn a_malformed_tenant_id_is_reported_readably() {
    // The schema carries this as a String so the module stays WASM-safe; this is
    // the check that replaces the one a Uuid field used to do at parse time.
    let mut bundle = sound();
    bundle.tenant_id = "not-a-uuid".into();
    assert!(error_codes(&bundle).contains(&Code::InvalidValue));
}

#[test]
fn an_empty_tenant_id_is_reported_as_missing_not_malformed() {
    let mut bundle = sound();
    bundle.tenant_id = "  ".into();
    assert!(error_codes(&bundle).contains(&Code::MissingField));
}

#[test]
fn a_uuid_is_accepted_in_any_case() {
    let mut bundle = sound();
    bundle.tenant_id = TENANT.to_uppercase();
    assert!(!validate(&bundle).has_errors());
}

#[test]
fn an_event_with_no_elections_is_rejected() {
    let mut bundle = sound();
    bundle.elections.clear();
    bundle.contests.clear();
    bundle.candidates.clear();
    bundle.area_contests.clear();
    assert!(error_codes(&bundle).contains(&Code::MissingField));
}

#[test]
fn an_event_with_no_areas_is_a_warning_not_an_error() {
    // Reported: a bundle with no areas would not import. It is consistent and the
    // platform takes it; it just means nobody can be given a ballot yet.
    let mut bundle = sound();
    bundle.areas.clear();
    bundle.area_contests.clear();

    let report = validate(&bundle);
    assert!(!report.has_errors(), "expected no errors, got:\n{report}");
    assert!(report
        .warnings()
        .any(|problem| problem.code == Code::BallotCoverage
            && problem.path == "areas"));
    // And not as a missing field at any severity: areas are not required.
    assert!(!report
        .problems
        .iter()
        .any(|problem| problem.path == "areas"
            && problem.code == Code::MissingField));
}

// -- references -------------------------------------------------------------

#[test]
fn a_contest_pointing_at_no_election_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].election_id =
        "f0000000-0000-5000-8000-000000000000".into();
    assert!(error_codes(&bundle).contains(&Code::DanglingReference));
}

#[test]
fn a_candidate_pointing_at_no_contest_is_rejected() {
    let mut bundle = sound();
    bundle.candidates[0].contest_id =
        Some("f0000000-0000-5000-8000-000000000000".into());
    assert!(error_codes(&bundle).contains(&Code::DanglingReference));
}

#[test]
fn a_candidate_with_no_contest_at_all_is_rejected() {
    let mut bundle = sound();
    bundle.candidates[0].contest_id = None;
    assert!(error_codes(&bundle).contains(&Code::MissingField));
}

#[test]
fn a_problem_names_the_external_id_not_the_uuid() {
    // Import regenerates every UUID, so the id in the bundle means nothing to
    // whoever has to fix the source. The external_id is what they typed.
    let mut bundle = sound();
    bundle.contests[0].election_id =
        "f0000000-0000-5000-8000-000000000000".into();
    let report = validate(&bundle);
    let problem = report
        .problems
        .iter()
        .find(|problem| problem.code == Code::DanglingReference)
        .expect("expected a dangling reference");
    assert_eq!(problem.external_id.as_deref(), Some("president"));
    assert_eq!(problem.path, "contests[0].election_id");
}

// -- area tree --------------------------------------------------------------

#[test]
fn an_area_pointing_at_no_parent_is_rejected() {
    let mut bundle = sound();
    bundle.areas[1].parent_id =
        Some("f0000000-0000-5000-8000-000000000000".into());
    assert!(error_codes(&bundle).contains(&Code::DanglingReference));
}

#[test]
fn an_area_cycle_is_rejected() {
    // An infinite tree hangs the Admin Portal rather than failing the import.
    let mut bundle = sound();
    let leaf = bundle.areas[1].id.clone();
    bundle.areas[0].parent_id = Some(leaf);
    assert!(error_codes(&bundle).contains(&Code::AreaCycle));
}

#[test]
fn an_area_that_is_its_own_parent_is_rejected() {
    let mut bundle = sound();
    let own = bundle.areas[1].id.clone();
    bundle.areas[1].parent_id = Some(own);
    assert!(error_codes(&bundle).contains(&Code::AreaCycle));
}

// -- contest arithmetic -----------------------------------------------------

#[test]
fn min_votes_above_max_votes_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].min_votes = Some(2);
    assert!(error_codes(&bundle).contains(&Code::ContestArithmetic));
}

#[test]
fn a_contest_missing_a_vote_count_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].max_votes = None;
    assert!(error_codes(&bundle).contains(&Code::MissingField));
}

#[test]
fn electing_more_winners_than_there_are_candidates_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].winning_candidates_num = Some(5);
    bundle.contests[0].max_votes = Some(5);
    assert!(error_codes(&bundle).contains(&Code::ContestArithmetic));
}

#[test]
fn allowing_more_selections_than_there_are_candidates_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].max_votes = Some(9);
    assert!(error_codes(&bundle).contains(&Code::ContestArithmetic));
}

#[test]
fn a_negative_vote_count_is_refused() {
    for field in ["min_votes", "max_votes", "winning_candidates_num"] {
        let mut bundle = sound();
        match field {
            "min_votes" => bundle.contests[0].min_votes = Some(-1),
            "max_votes" => bundle.contests[0].max_votes = Some(-1),
            _ => bundle.contests[0].winning_candidates_num = Some(-1),
        }

        let report = validate(&bundle);
        assert!(
            report
                .errors()
                .any(|problem| problem.code == Code::InvalidValue
                    && problem.path.ends_with(field)),
            "a negative {field} should be reported as an invalid value"
        );

        // No wraparound either: i64 to usize would make -1 enormous and trip "more
        // winners than candidates" instead. That field only — a negative `max_votes`
        // legitimately trips `min_votes > max_votes` as well.
        if field == "winning_candidates_num" {
            assert!(!report
                .errors()
                .any(|problem| problem.code == Code::ContestArithmetic));
        }
    }
}

#[test]
fn zero_is_a_count_a_contest_may_legitimately_carry() {
    // The bound is negative, not "not positive": a contest a voter may abstain in has
    // `min_votes` 0.
    let mut bundle = sound();
    bundle.contests[0].min_votes = Some(0);
    assert!(!error_codes(&bundle).contains(&Code::InvalidValue));
}

#[test]
fn a_contest_with_no_candidates_is_a_warning_not_an_error() {
    // An event still being configured has these, and the platform's own export of
    // one has to re-import. See the round-trip test at the bottom.
    let mut bundle = sound();
    bundle.candidates.clear();
    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .warnings()
        .any(|problem| problem.code == Code::BallotCoverage));
}

// -- tally system -----------------------------------------------------------

#[test]
fn the_algorithm_list_is_the_enum_and_nothing_else() {
    // Fails if a variant's `strum` spelling ever differs from its `serde` one.
    for value in COUNTING_ALGORITHMS {
        assert!(
            CountingAlgType::from_str(value).is_ok(),
            "{value} is offered but the platform cannot parse it"
        );
    }
}

#[test]
fn the_preferential_list_matches_the_enum() {
    // Both directions: a variant wrongly listed, and one wrongly left out.
    for value in COUNTING_ALGORITHMS {
        let algorithm = CountingAlgType::from_str(value)
            .expect("every offered algorithm parses");
        assert_eq!(
            PREFERENTIAL_ALGORITHMS.contains(value),
            algorithm.is_preferential(),
            "{value}: the list and CountingAlgType::is_preferential disagree"
        );
    }
}

#[test]
fn an_unknown_counting_algorithm_is_rejected() {
    // single-transferable-vote is not a CountingAlgType variant, however
    // plausible it sounds.
    let mut bundle = sound();
    bundle.contests[0].counting_algorithm =
        Some("single-transferable-vote".into());
    assert!(error_codes(&bundle).contains(&Code::InvalidValue));
}

#[test]
fn an_unknown_voting_type_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].voting_type = Some("ranked".into());
    assert!(error_codes(&bundle).contains(&Code::InvalidValue));
}

#[test]
fn preferential_counted_by_plurality_is_rejected() {
    // Imports cleanly and then tallies wrongly: ballot encoding follows the
    // algorithm, so the rankings a voter entered are read as unordered picks.
    let mut bundle = sound();
    bundle.contests[0].voting_type = Some("preferential".into());
    assert!(error_codes(&bundle).contains(&Code::TallyMismatch));
}

#[test]
fn non_preferential_counted_by_irv_is_rejected() {
    let mut bundle = sound();
    bundle.contests[0].counting_algorithm = Some("instant-runoff".into());
    assert!(error_codes(&bundle).contains(&Code::TallyMismatch));
}

#[test]
fn every_preferential_algorithm_is_accepted_with_ranked_voting() {
    for algorithm in super::validate::PREFERENTIAL_ALGORITHMS {
        let mut bundle = sound();
        bundle.contests[0].voting_type = Some("preferential".into());
        bundle.contests[0].counting_algorithm = Some((*algorithm).into());
        assert!(
            !validate(&bundle).has_errors(),
            "{algorithm} should be valid for a preferential contest"
        );
    }
}

#[test]
fn every_non_preferential_algorithm_is_accepted_with_unranked_voting() {
    let preferential = super::validate::PREFERENTIAL_ALGORITHMS;
    for algorithm in super::validate::COUNTING_ALGORITHMS {
        if preferential.contains(algorithm) {
            continue;
        }
        let mut bundle = sound();
        bundle.contests[0].counting_algorithm = Some((*algorithm).into());
        assert!(
            !validate(&bundle).has_errors(),
            "{algorithm} should be valid for a non-preferential contest"
        );
    }
}

// -- ballot coverage --------------------------------------------------------

#[test]
fn a_contest_on_no_ballot_is_a_warning_not_an_error() {
    // Does not break the import; means nobody can vote in it.
    let mut bundle = sound();
    bundle.area_contests.clear();
    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .warnings()
        .any(|problem| problem.code == Code::BallotCoverage));
}

#[test]
fn a_leaf_area_with_no_ballot_is_a_warning_not_an_error() {
    let mut bundle = sound();
    let orphan = bundle.areas[1].clone();
    let mut orphan = orphan;
    orphan.id = "a3000000-0000-5000-8000-000000000000".into();
    orphan.name = Some("Nowhere".into());
    orphan.parent_id = None;
    bundle.areas.push(orphan);

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .warnings()
        .any(|problem| problem.code == Code::BallotCoverage
            && problem.message.contains("Nowhere")));
}

#[test]
fn a_parent_area_needs_no_ballot_of_its_own() {
    // A parent is a grouping; only leaves carry contests. The sound fixture has
    // one, so this is really asserting the fixture stays representative.
    assert!(!validate(&sound()).has_errors());
}

#[test]
fn an_area_inheriting_its_parents_contests_is_not_empty() {
    // The platform walks from the root down to each area and gathers every
    // `area_contest` on the way, so a child with no links of its own still gets
    // everything its parent votes on.
    //
    // This check used to look only at direct links and warned that such an
    // area's voters "would see an empty ballot". Found by previewing a two-area
    // plan through the platform's own ballot-style builder and getting two
    // ballots next to a warning that said there would be one.
    let mut bundle = sound();

    let parent_id = bundle.areas[0].id.clone();
    let mut child = bundle.areas[1].clone();
    child.id = "a3000000-0000-5000-8000-000000000000".into();
    child.name = Some("Inherits".into());
    child.parent_id = Some(parent_id.clone());
    bundle.areas.push(child);

    // The parent votes on something; the child links to nothing.
    bundle
        .area_contests
        .iter_mut()
        .for_each(|link| link.area_id = parent_id.clone());

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(
        !report.warnings().any(|problem| {
            problem.code == Code::BallotCoverage
                && problem.message.contains("Inherits")
        }),
        "an area inheriting a contest is not empty; got:\n{report}"
    );
}

// -- ways of voting ---------------------------------------------------------

#[test]
fn a_bundle_that_names_no_channels_is_left_alone() {
    // Absent is not the same as empty. `election_event.hbs` always writes the
    // block, but a bundle from elsewhere need not, and "no way of voting is open"
    // would be a wrong thing to say about a bundle that never raised the subject —
    // the platform's own column default is `{"kiosk": true, "online": true}`.
    let bundle = sound();
    assert!(bundle.election_event.voting_channels.is_none());
    assert!(!validate(&bundle).has_errors());
}

#[test]
fn a_channel_nothing_reads_is_reported_without_refusing_the_bundle() {
    // `paper` is in `hasura_core::VotingChannels` and in nothing else — no
    // `VotingStatusChannel` variant, no status block, no Publish control, no
    // label. It does no harm sitting in the JSON, so this is a warning; but a
    // bundle that names it was written by somebody who believes they arranged a
    // way of voting, and they should hear otherwise before election day.
    let mut bundle = sound();
    bundle.election_event.voting_channels =
        Some(serde_json::json!({"online": true, "paper": true}));

    let report = validate(&bundle);
    assert!(!report.has_errors(), "{report}");
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("nothing reads 'paper'")));
}

#[test]
fn an_early_voting_policy_the_platform_does_not_know_is_refused() {
    // Two values, and neither is the one somebody guesses. An existing builder
    // test overrides `area.hbs` with `early_voting_allowed` — a plausible
    // rearrangement of the real `allow_early_voting` — and until now nothing
    // anywhere would have refused it. The Voting Portal compares the string
    // exactly, so a near miss reads as "no early voting" in silence.
    let mut bundle = sound();
    bundle.election_event.voting_channels =
        Some(serde_json::json!({"online": true, "early_voting": true}));
    bundle.areas[1].presentation =
        Some(serde_json::json!({"allow_early_voting": "early_voting_allowed"}));

    let report = validate(&bundle);
    assert!(report.has_errors(), "{report}");
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid allow_early_voting")));
}

#[test]
fn an_election_whose_channels_differ_from_the_events_is_reported() {
    // No per-election channel editor exists anywhere in the platform, so a bundle
    // in this state was written by hand — and the Publish screen reads the block
    // off whichever record it is showing, meaning the Kiosk control appears at one
    // level and not the other with nothing to explain why.
    let mut bundle = sound();
    bundle.election_event.voting_channels =
        Some(serde_json::json!({"online": true, "kiosk": true}));
    bundle.elections[0].voting_channels =
        Some(serde_json::json!({"online": true, "kiosk": false}));

    let report = validate(&bundle);
    assert!(!report.has_errors(), "{report}");
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("kiosk differs from the event")));
}

#[test]
fn a_channel_named_at_one_level_and_omitted_at_the_other_is_not_a_difference() {
    // `election_event.hbs` names three channels and `election.hbs` names four, so
    // comparing which keys are present rather than which are on would report every
    // ordinary build as inconsistent about `telephone`. The first version of the
    // check above did exactly that.
    let mut bundle = sound();
    bundle.election_event.voting_channels =
        Some(serde_json::json!({"online": true, "kiosk": false}));
    bundle.elections[0].voting_channels = Some(
        serde_json::json!({"online": true, "kiosk": false, "telephone": false}),
    );

    let report = validate(&bundle);
    assert!(
        !report
            .problems
            .iter()
            .any(|problem| problem.message.contains("differs from the event")),
        "{report}"
    );
}

// -- images, and the two references that have to agree ----------------------

const DOC: &str = "d9000000-0000-5000-8000-000000000000";

/// A candidate photograph as the platform stores one.
fn with_image(url: &str) -> ImportElectionEventSchema {
    let mut bundle = sound();
    bundle.candidates[0].image_document_id = Some(DOC.into());
    bundle.candidates[0].presentation = Some(serde_json::json!({
        "urls": [{"url": url, "is_image": true}],
    }));
    bundle
}

#[test]
fn a_photograph_whose_two_references_agree_is_accepted() {
    // Images travel inside the archive. An earlier version of this file asserted
    // the opposite, on the grounds that `replace_uuids` rewrites every identifier
    // and `ImportElectionEventSchema` has no `documents` array — both true, and
    // both beside the point, because the bytes travel as a **zip entry** rather
    // than in the JSON. `replace_ids` returns the `old -> new` map, the `images/`
    // branch hands that same map to `process_s3_file`, and the document is created
    // with the new identifier. So the two references and the file move together.
    let report =
        validate(&with_image(&format!("tenant-x/document-{DOC}/a.png")));
    assert!(!report.has_errors(), "{report}");
    assert!(
        !report
            .problems
            .iter()
            .any(|problem| problem.path.starts_with("candidates[0]")),
        "{report}"
    );
}

#[test]
fn a_ballot_pointing_at_a_different_document_is_refused() {
    // The one that genuinely breaks. Import rewrites both references through one
    // map, which keeps them together only if they were the same string to start
    // with — so a url naming a different identifier ends up pointing somewhere
    // else entirely.
    let other = "dabcdef0-0000-5000-8000-000000000000";
    let report =
        validate(&with_image(&format!("tenant-x/document-{other}/a.png")));
    assert!(report.has_errors(), "{report}");
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("point at different files")));
}

#[test]
fn a_ballot_picture_with_no_document_named_is_reported_but_allowed() {
    // The ballot works: the url is the reference a voter's ballot reads. What is
    // lost is the Admin Portal's ability to change or remove it later, since that
    // is what `image_document_id` is for.
    let mut bundle = with_image(&format!("tenant-x/document-{DOC}/a.png"));
    bundle.candidates[0].image_document_id = None;

    let report = validate(&bundle);
    assert!(!report.has_errors(), "{report}");
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("changed or removed")));
}

#[test]
fn a_document_with_no_ballot_entry_is_reported_but_allowed() {
    // Worse in practice: nothing renders `image_document_id`, so the picture is
    // uploaded and appears on no ballot.
    let mut bundle = sound();
    bundle.candidates[0].image_document_id = Some(DOC.into());

    let report = validate(&bundle);
    assert!(!report.has_errors(), "{report}");
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("never shown")));
}

#[test]
fn a_url_that_is_not_an_image_is_left_alone() {
    // `presentation.urls` is not only for pictures — `getLinkUrl` looks one up by
    // title, for a candidate's own page. No document, nothing to agree with.
    let mut bundle = sound();
    bundle.candidates[0].presentation = Some(serde_json::json!({
        "urls": [{"url": "https://example.org/alice", "title": "URL", "is_image": false}],
    }));

    let report = validate(&bundle);
    assert!(
        !report
            .problems
            .iter()
            .any(|problem| problem.path.starts_with("candidates[0]")),
        "{report}"
    );
}

// -- permission labels ------------------------------------------------------

#[test]
fn a_permission_label_is_a_warning_not_an_error() {
    // The bundle cannot know who holds which label, so this must not block a
    // build — but it is the single most expensive thing to discover after import.
    let mut bundle = sound();
    bundle.elections[0].permission_label = Some("officers".into());

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert_eq!(
        report
            .warnings()
            .filter(|problem| problem.code == Code::PermissionLabel)
            .count(),
        1
    );
}

#[test]
fn the_warning_names_the_labels_in_use() {
    let mut bundle = sound();
    bundle.elections[0].permission_label = Some("officers".into());
    let report = validate(&bundle);
    let warning = report
        .warnings()
        .find(|problem| problem.code == Code::PermissionLabel)
        .expect("expected a permission label warning");
    assert!(warning.message.contains("officers"));
    assert!(warning.message.contains("target account"));
    assert!(warning.message.contains("each election or report"));
    assert!(!warning.message.contains("empty list"));
    assert!(!warning.message.contains("invalid"));
}

#[test]
fn permission_warnings_deduplicate_each_collection_and_ignore_blank_labels() {
    let mut bundle = sound();
    assert!(!validate(&bundle)
        .warnings()
        .any(|problem| problem.code == Code::PermissionLabel));
    for (index, label) in ["officers", "officers", "observers", " "]
        .into_iter()
        .enumerate()
    {
        let mut election = bundle.elections[0].clone();
        election.id = format!("f0000000-0000-5000-8000-{index:012}");
        election.permission_label = Some(label.into());
        bundle.elections.push(election);
    }
    bundle.reports.push(serde_json::from_value(serde_json::json!({
        "id": "a3000000-0000-5000-8000-000000000000",
        "tenant_id": TENANT, "election_event_id": bundle.election_event.id,
        "report_type": "PARTICIPATION_REPORT", "encryption_policy": "unencrypted",
        "created_at": "2026-09-13T12:00:00Z",
        "permission_label": ["observers", " ", "auditors", "observers"]
    })).unwrap());
    let report = validate(&bundle);
    assert!(!report.has_errors());
    let labels: Vec<_> = report
        .warnings()
        .filter(|problem| problem.code == Code::PermissionLabel)
        .map(|problem| {
            (
                problem.path.as_str(),
                problem.message.split('.').next().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        labels,
        [
            (
                "elections[].permission_label",
                "permission labels in use: officers, observers"
            ),
            (
                "reports[].permission_label",
                "permission labels in use: observers, auditors"
            ),
        ]
    );
}

#[test]
fn no_labels_means_no_warning() {
    assert_eq!(
        validate(&sound())
            .warnings()
            .filter(|problem| problem.code == Code::PermissionLabel)
            .count(),
        0
    );
}

/// A report definition carrying one permission label.
///
/// Built rather than taken from the fixture: `reports` is normally empty, because
/// definitions travel in `export_reports-<uuid>.csv`. See `schema::reports`.
fn labelled_report(
    bundle: &ImportElectionEventSchema,
    label: &str,
) -> crate::election_config::report::Report {
    crate::election_config::report::Report {
        id: "11111111-1111-4111-8111-111111111111".into(),
        election_event_id: bundle.election_event.id.clone(),
        tenant_id: bundle.election_event.tenant_id.clone(),
        election_id: None,
        report_type: "results".into(),
        template_alias: None,
        encryption_policy:
            crate::election_config::report::EReportEncryption::Unencrypted,
        cron_config: None,
        created_at: chrono::DateTime::UNIX_EPOCH,
        permission_label: Some(vec![label.into()]),
        copies: None,
        output_formats: None,
    }
}

#[test]
fn a_label_on_a_report_names_the_reports_collection() {
    let mut bundle = sound();
    bundle.reports = vec![labelled_report(&bundle, "auditors")];

    let report = validate(&bundle);
    let warning = report
        .warnings()
        .find(|problem| problem.code == Code::PermissionLabel)
        .expect("expected a permission label warning");

    assert_eq!(warning.path, "reports[].permission_label");
    assert!(warning.message.contains("auditors"));
}

#[test]
fn labels_on_both_are_reported_once_each() {
    let mut bundle = sound();
    bundle.elections[0].permission_label = Some("officers".into());
    bundle.reports = vec![labelled_report(&bundle, "auditors")];

    let report = validate(&bundle);
    let paths: Vec<&str> = report
        .warnings()
        .filter(|problem| problem.code == Code::PermissionLabel)
        .map(|problem| problem.path.as_str())
        .collect();

    assert_eq!(
        paths,
        vec!["elections[].permission_label", "reports[].permission_label"]
    );
}

// -- identifiers ------------------------------------------------------------

#[test]
fn two_entities_sharing_an_id_are_rejected() {
    let mut bundle = sound();
    let duplicate = bundle.candidates[0].id.clone();
    bundle.candidates[1].id = duplicate;
    assert!(error_codes(&bundle).contains(&Code::DuplicateId));
}

#[test]
fn an_id_shared_across_collections_is_rejected() {
    // A contest and an area colliding is just as bad as two contests colliding.
    let mut bundle = sound();
    let contest_id = bundle.contests[0].id.clone();
    bundle.areas[0].id = contest_id;
    assert!(error_codes(&bundle).contains(&Code::DuplicateId));
}

// -- reporting --------------------------------------------------------------

#[test]
fn every_problem_is_reported_not_just_the_first() {
    // Fixing a configuration one error per run is miserable.
    let mut bundle = sound();
    bundle.tenant_id = "nope".into();
    bundle.contests[0].voting_type = Some("ranked".into());
    bundle.contests[0].min_votes = Some(99);
    assert!(error_codes(&bundle).len() >= 3);
}

#[test]
fn the_report_serializes_for_a_front_end() {
    let mut bundle = sound();
    bundle.contests[0].counting_algorithm = Some("nonsense".into());
    let report = validate(&bundle);
    let json = serde_json::to_value(&report).unwrap();
    let first = &json["problems"][0];
    assert!(first["code"].is_string());
    assert!(first["severity"].is_string());
    assert!(first["path"].is_string());
    assert!(first["message"].is_string());
}

// -- round tripping ---------------------------------------------------------

#[test]
fn an_event_still_being_configured_can_be_re_imported() {
    // The property that decides where the severity line falls. windmill refuses an
    // import on errors, so anything the platform can itself export must validate
    // without them — otherwise this check breaks disaster recovery to enforce a
    // rule about authoring.
    //
    // A half-built event: a contest with no candidates yet, one not yet on a
    // ballot, and an area nobody has assigned contests to.
    let mut bundle = sound();
    bundle.candidates.clear();
    bundle.area_contests.clear();

    let report = validate(&bundle);
    assert!(
        !report.has_errors(),
        "a mid-configuration export must still import, but got:\n{report}"
    );
    assert!(
        !report.is_empty(),
        "it should still be reported, just not fatally"
    );
}

#[test]
fn an_inconsistent_bundle_is_still_refused() {
    // The other side of that line: warnings are for consistent-but-odd, not for
    // anything goes.
    let mut bundle = sound();
    bundle.candidates[0].contest_id =
        Some("f0000000-0000-5000-8000-000000000000".into());
    assert!(validate(&bundle).has_errors());
}

#[test]
fn event_identity_and_encryption_protocol_cannot_be_blank() {
    enum Field {
        Id,
        EncryptionProtocol,
    }
    for field in [Field::Id, Field::EncryptionProtocol] {
        let mut bundle = sound();
        let field = match field {
            Field::Id => {
                bundle.election_event.id = " ".into();
                "id"
            }
            Field::EncryptionProtocol => {
                bundle.election_event.encryption_protocol = " ".into();
                "encryption_protocol"
            }
        };
        let report = validate(&bundle);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.code == Code::MissingField
                && problem.path == format!("election_event.{field}")));
    }
}

#[test]
fn ballot_area_links_must_reference_both_an_existing_area_and_contest() {
    let mut bundle = sound();
    // The link itself exists, but neither endpoint does. Both diagnostics are
    // needed so an operator can repair the imported bundle in one pass.
    bundle.area_contests[0].area_id = "absent-area".into();
    bundle.area_contests[0].contest_id = "absent-contest".into();
    let report = validate(&bundle);
    for field in ["area_id", "contest_id"] {
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.code == Code::DanglingReference
                && problem.path == format!("area_contests[0].{field}")));
    }
}

/// A policy the Admin Portal does not know imports without complaint and then
/// behaves as whatever the voting portal falls back to. Both hand-written
/// mappings that fed this format emitted at least one such value.
#[test]
fn a_contest_with_a_policy_the_platform_does_not_have_is_refused() {
    let mut bundle = sound();
    bundle.contests[0].presentation = Some(serde_json::json!({
        // `EUnderVotePolicy` has no `not-allowed` — an under-vote cannot be
        // refused, only warned about.
        "under_vote_policy": "not-allowed"
    }));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid under_vote_policy")));
}

#[test]
fn a_contest_with_no_presentation_policies_is_fine() {
    // The platform has its own default for each; a bundle need not state one.
    let mut bundle = sound();
    bundle.contests[0].presentation = Some(serde_json::json!({}));
    assert!(!validate(&bundle).has_errors());
}

#[test]
fn a_tie_breaking_policy_the_platform_does_not_have_is_refused() {
    // `ITieBreakingPolicy` has two values. A third imports cleanly and then the
    // tally settles a tie by whatever its fallback is — which is a result nobody
    // chose, on the one question most likely to be challenged.
    let mut bundle = sound();
    bundle.contests[0].tally_configuration = Some(serde_json::json!({
        "tie_breaking_policy": "coin-toss"
    }));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a tie-breaking policy")));
    // On the path the wizard can route to, nested where the contest keeps it.
    assert!(report.problems.iter().any(|problem| problem
        .path
        .ends_with("tally_configuration.tie_breaking_policy")));
}

#[test]
fn either_real_tie_breaking_policy_is_accepted() {
    for value in ["random", "external-procedure"] {
        let mut bundle = sound();
        bundle.contests[0].tally_configuration =
            Some(serde_json::json!({"tie_breaking_policy": value}));
        assert!(!validate(&bundle).has_errors(), "{value} was refused");
    }
}

#[test]
fn a_contest_laid_out_in_no_columns_is_refused() {
    let mut bundle = sound();
    bundle.contests[0].presentation = Some(serde_json::json!({"columns": 0}));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("is not a layout")));
}

#[test]
fn a_contest_in_too_many_columns_is_a_warning_rather_than_a_refusal() {
    // It renders. It renders unusably on a phone, which is how most voters vote,
    // and that is a judgement about the electorate rather than about the bundle
    // — so it is said and not enforced.
    let mut bundle = sound();
    bundle.contests[0].presentation = Some(serde_json::json!({"columns": 6}));

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("unreadable on a phone")));
}

#[test]
fn a_per_type_cap_that_can_never_bind_is_pointed_out() {
    // Somebody who sets a cap of five in a contest where a voter may choose
    // three believes a limit is in force that never applies.
    // The fixture's own maximum, plus one. Raising `max_votes` instead would
    // trip the arithmetic rules — a contest may not let a voter choose more
    // candidates than are standing — and the failure would be about that.
    let mut bundle = sound();
    let max = bundle.contests[0].max_votes.unwrap_or(1);
    bundle.contests[0].presentation =
        Some(serde_json::json!({"max_selections_per_type": max + 1}));

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("never applies")));
}

#[test]
fn a_collapsible_list_setting_the_platform_does_not_have_is_refused() {
    let mut bundle = sound();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"collapsible_lists": "enabled"}));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid collapsible_lists")));
}

#[test]
fn an_ordinary_one_column_contest_passes() {
    let mut bundle = sound();
    bundle.contests[0].presentation = Some(serde_json::json!({
        "columns": 1,
        "collapsible_lists": "disabled",
        "enable_checkable_lists": "disabled",
        "max_selections_per_type": 0
    }));
    assert!(validate(&bundle).problems.is_empty());
}

#[test]
fn write_ins_allowed_with_nowhere_to_type_are_refused() {
    // Provable from the codec rather than guessed: `contest_context::bases`
    // reserves an encoding slot per candidate marked `is_write_in`, and only
    // then. The switch on with no such candidate reserves nothing, so a voter is
    // offered a feature with nowhere to put it — and nothing downstream refuses
    // the bundle.
    let mut bundle = sound();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"allow_writeins": true}));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("nowhere to type a name")));
}

#[test]
fn a_write_in_slot_on_a_contest_that_forbids_them_is_refused() {
    // The other half. A marked candidate with the switch off gets no encoding
    // slot either, and appears on the ballot as an ordinary option nobody named.
    let mut bundle = sound();
    let contest_id = bundle.contests[0].id.clone();
    let mut slot = bundle.candidates[0].clone();
    slot.id = "write-in-1".to_string();
    slot.contest_id = Some(contest_id);
    slot.presentation = Some(serde_json::json!({"is_write_in": true}));
    bundle.candidates.push(slot);

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("does not allow write-ins")));
}

#[test]
fn a_contest_with_both_halves_agreeing_passes() {
    let mut bundle = sound();
    let contest_id = bundle.contests[0].id.clone();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"allow_writeins": true}));
    let mut slot = bundle.candidates[0].clone();
    slot.id = "write-in-1".to_string();
    slot.contest_id = Some(contest_id);
    slot.presentation = Some(serde_json::json!({"is_write_in": true}));
    bundle.candidates.push(slot);

    assert!(!validate(&bundle).has_errors());
}

#[test]
fn a_write_in_slot_is_not_somebody_standing() {
    // The arithmetic rules ask whether enough candidates are available to fill
    // the seats. A blank line is not a candidate, so counting it would let a
    // contest with one real candidate and two write-in slots claim it can elect
    // three people.
    let mut bundle = sound();
    let contest_id = bundle.contests[0].id.clone();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"allow_writeins": true}));
    bundle.contests[0].winning_candidates_num =
        Some(bundle.candidates.len() as i64 + 1);

    let mut slot = bundle.candidates[0].clone();
    slot.id = "write-in-1".to_string();
    slot.contest_id = Some(contest_id);
    slot.presentation = Some(serde_json::json!({"is_write_in": true}));
    bundle.candidates.push(slot);

    let report = validate(&bundle);
    assert!(
        report.has_errors(),
        "a write-in slot was counted as a candidate"
    );
}

/// Zero casts means unlimited, not none.
///
/// The field is called `num_allowed_revotes` and the number is *casts*. The
/// Voting Portal is unambiguous — `castVotes.length < num_allowed_revotes`, with
/// "If num_allowed_revotes is 0, allow voting" above it — so zero is unlimited.
///
/// This test exists because the first version of the check read the name instead
/// of the portal and refused zero as "an election nobody can vote in". An
/// existing build fixture caught it, which is the only reason it did not ship.
#[test]
fn unlimited_revoting_is_not_an_error() {
    let mut bundle = sound();
    bundle.elections[0].num_allowed_revotes = Some(0);
    assert!(!validate(&bundle).has_errors());
}

#[test]
fn a_negative_number_of_votes_is_refused() {
    let mut bundle = sound();
    bundle.elections[0].num_allowed_revotes = Some(-1);
    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("not a number of votes")));
}

#[test]
fn spoiling_a_ballot_with_no_second_cast_is_pointed_out() {
    // The voter discards their only vote and cannot replace it, which is not what
    // anybody ticking the box intended.
    let mut bundle = sound();
    bundle.elections[0].num_allowed_revotes = Some(1);
    bundle.elections[0].spoil_ballot_option = Some(true);

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("no second attempt to replace it")));
}

#[test]
fn spoiling_is_fine_where_there_is_another_cast_to_make() {
    for casts in [0, 2] {
        let mut bundle = sound();
        bundle.elections[0].num_allowed_revotes = Some(casts);
        bundle.elections[0].spoil_ballot_option = Some(true);
        assert!(
            !validate(&bundle)
                .problems
                .iter()
                .any(|problem| problem.message.contains("no second attempt")),
            "{casts} casts should allow spoiling"
        );
    }
}

#[test]
fn a_grace_period_policy_the_platform_does_not_have_is_refused() {
    let mut bundle = sound();
    bundle.elections[0].presentation = Some(
        serde_json::json!({"grace_period_policy": "grace-period-with-alert"}),
    );

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid grace_period_policy")));
}

#[test]
fn a_grace_period_of_no_seconds_is_pointed_out() {
    // Somebody set the policy and left the length at zero, so they believe voting
    // stays open a little longer than it does — found by a voter at one minute
    // past the close.
    let mut bundle = sound();
    bundle.elections[0].presentation = Some(serde_json::json!({
        "grace_period_policy": "grace-period-without-alert",
        "grace_period_secs": 0
    }));

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("no grace period")));
}

#[test]
fn seconds_of_grace_with_no_grace_period_are_pointed_out() {
    // The same mistake the other way round.
    let mut bundle = sound();
    bundle.elections[0].presentation = Some(serde_json::json!({
        "grace_period_policy": "no-grace-period",
        "grace_period_secs": 300
    }));

    let report = validate(&bundle);
    assert!(!report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("voting closes on the deadline")));
}

#[test]
fn a_real_grace_period_passes() {
    let mut bundle = sound();
    bundle.elections[0].presentation = Some(serde_json::json!({
        "grace_period_policy": "grace-period-without-alert",
        "grace_period_secs": 300,
        "start_screen_title_policy": "election"
    }));
    assert!(validate(&bundle).problems.is_empty());
}

#[test]
fn an_ordering_the_platform_does_not_have_is_refused() {
    // The same three values in three places — the event's `elections_order`, an
    // election's `contests_order`, a contest's `candidates_order` — because
    // `ui-core` sorts all three through one helper. A fourth value would be
    // ignored rather than refused, which is the quiet kind of wrong.
    let mut bundle = sound();
    bundle.election_event.presentation =
        Some(serde_json::json!({"elections_order": "by-date"}));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid elections_order")));

    let mut other = sound();
    other.elections[0].presentation =
        Some(serde_json::json!({"contests_order": "by-date"}));
    assert!(validate(&other).has_errors());
}

#[test]
fn every_real_ordering_is_accepted_in_all_three_places() {
    for value in ["custom", "alphabetical", "random"] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({"elections_order": value}));
        bundle.elections[0].presentation =
            Some(serde_json::json!({"contests_order": value}));
        bundle.contests[0].presentation =
            Some(serde_json::json!({"candidates_order": value}));
        assert!(!validate(&bundle).has_errors(), "{value} was refused");
    }
}

#[test]
fn a_cast_vote_logs_policy_the_platform_does_not_have_is_refused() {
    // Whether a voter can look up a ballot they cast, on the portal's
    // ballot-locator page. Two values; a third shows no tab and says nothing.
    let mut bundle = sound();
    bundle.election_event.presentation =
        Some(serde_json::json!({"show_cast_vote_logs": "show"}));

    let report = validate(&bundle);
    assert!(report.has_errors());
    assert!(report.problems.iter().any(|problem| problem
        .message
        .contains("is not a valid show_cast_vote_logs")));
}

#[test]
fn a_screen_capture_policy_the_platform_does_not_have_is_refused() {
    for value in [
        serde_json::json!("mask"),
        serde_json::json!("WARN"),
        serde_json::json!(true),
    ] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({ "screen_capture_policy": value }));

        let report = validate(&bundle);
        assert!(report.has_errors(), "{value} was accepted");
        assert!(report.problems.iter().any(|problem| problem
            .message
            .contains("is not a valid screen_capture_policy")));
    }
    for value in ["disabled", "warn", "warn-and-mask"] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({ "screen_capture_policy": value }));
        assert!(!validate(&bundle).has_errors(), "{value} was refused");
    }
}

#[test]
fn a_period_for_checking_ballots_needs_a_date_with_an_offset() {
    for receipts in [
        serde_json::json!({"checks_period_policy": "until-date"}),
        serde_json::json!({
            "checks_period_policy": "until-date",
            "checks_available_until": "2028-06-07T23:59"
        }),
        serde_json::json!({"checks_period_policy": "for-a-week"}),
    ] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({ "receipts": receipts }));

        let report = validate(&bundle);
        assert!(report.has_errors(), "{receipts} was accepted");
        assert!(report.problems.iter().any(|problem| problem
            .message
            .contains("the period for checking ballots is not valid")));
    }
}

#[test]
fn a_period_for_checking_ballots_is_optional_and_may_be_in_the_past() {
    for receipts in [
        serde_json::Value::Null,
        serde_json::json!({}),
        serde_json::json!({"checks_period_policy": "unlimited"}),
        serde_json::json!({
            "checks_period_policy": "until-date",
            "checks_available_until": "2028-06-07T23:59:00+08:00"
        }),
        serde_json::json!({
            "checks_period_policy": "until-date",
            "checks_available_until": "2020-01-01T00:00:00Z"
        }),
    ] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({ "receipts": receipts }));
        assert!(!validate(&bundle).has_errors(), "{receipts} was refused");
    }
}

#[test]
fn a_voter_can_look_up_their_ballot_unless_asked_otherwise() {
    for value in ["show-logs-tab", "hide-logs-tab"] {
        let mut bundle = sound();
        bundle.election_event.presentation =
            Some(serde_json::json!({"show_cast_vote_logs": value}));
        assert!(!validate(&bundle).has_errors(), "{value} was refused");
    }
}

/// The picker's list is a subset of the validator's, and each is still real.
///
/// The failure this prevents is a rename. Somebody corrects a spelling in
/// `COUNTING_ALGORITHMS` — where it matters, because the importer reads it — and the
/// wizard's dropdown then offers a value nothing accepts, which is exactly what
/// `INV-8` exists to stop. The other direction is deliberate and not asserted: the
/// offered list is *meant* to be shorter.
#[test]
fn every_algorithm_a_dropdown_offers_is_one_the_platform_accepts() {
    for offered in super::validate::OFFERED_COUNTING_ALGORITHMS {
        assert!(
            super::validate::COUNTING_ALGORITHMS.contains(offered),
            "the wizard offers {offered}, which is not a counting algorithm"
        );
    }
}

/// A plan naming one of the four still validates, still builds, still counts.
///
/// Narrowing what a dropdown offers must not narrow what the platform takes: a
/// client whose rules name `desborda2` has a plan somebody wrote by hand or through
/// `step-cli`, and turning that into a validation error would break a real election
/// to tidy a menu.
#[test]
fn an_algorithm_the_wizard_does_not_offer_is_still_a_valid_plan() {
    for hidden in ["borda-mas-madrid", "desborda", "desborda2", "desborda3"] {
        assert!(
            !super::validate::OFFERED_COUNTING_ALGORITHMS.contains(&hidden),
            "{hidden} is offered, so this test is asserting nothing"
        );
        assert!(
            super::validate::COUNTING_ALGORITHMS.contains(&hidden),
            "{hidden} is not a counting algorithm at all"
        );
        // And it is one of the ranked ones, which is what decides ballot encoding —
        // so a plan naming it needs `preferential`, and that pair is what
        // `check_tally` refuses to get wrong.
        assert!(
            super::validate::PREFERENTIAL_ALGORITHMS.contains(&hidden),
            "{hidden} is not preferential, so the pairing rule differs"
        );
    }
}

// -- values stated as null, and a few refusals nobody had reached ------------

/// `sound()` with this change made to its JSON, for the fields the typed schema
/// makes awkward to build in place.
fn sound_with(
    change: impl FnOnce(&mut serde_json::Value),
) -> ImportElectionEventSchema {
    let mut json = serde_json::to_value(sound()).unwrap();
    change(&mut json);
    serde_json::from_value(json).expect("still a bundle")
}

#[test]
fn a_null_ordering_is_the_platforms_default_rather_than_a_bad_value() {
    let mut bundle = sound();
    bundle.election_event.presentation = Some(serde_json::json!({
        "elections_order": null,
        "show_cast_vote_logs": null
    }));
    bundle.elections[0].presentation =
        Some(serde_json::json!({"contests_order": null}));
    bundle.contests[0].presentation = Some(serde_json::json!({
        "collapsible_lists": null,
        "enable_checkable_lists": null
    }));
    bundle.contests[0].tally_configuration =
        Some(serde_json::json!({"tie_breaking_policy": null}));
    let report = validate(&bundle);
    assert!(!report.has_errors(), "{report}");
}

#[test]
fn a_list_setting_that_is_not_text_is_refused_by_name() {
    let mut bundle = sound();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"collapsible_lists": 3}));
    let report = validate(&bundle);
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.severity == Severity::Error
            && problem.message.contains("collapsible_lists should be text")));
}

#[test]
fn a_negative_per_type_cap_is_refused() {
    let mut bundle = sound();
    bundle.contests[0].presentation =
        Some(serde_json::json!({"max_selections_per_type": -1}));
    let report = validate(&bundle);
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.severity == Severity::Error
            && problem.message.contains("-1 is not a number of selections")));
}

#[test]
fn a_negative_grace_period_is_refused() {
    let mut bundle = sound();
    bundle.elections[0].presentation = Some(serde_json::json!({
        "grace_period_policy": "grace-period-without-alert",
        "grace_period_secs": -30
    }));
    let report = validate(&bundle);
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.severity == Severity::Error
            && problem.message.contains("-30 is not a length of time")));
}

#[test]
fn a_support_material_from_another_event_or_with_a_blank_document_is_refused() {
    let bundle = sound_with(|json| {
        let material = |event: &str, document: &str| {
            serde_json::json!({
                "id": "f1000000-0000-5000-8000-000000000000",
                "created_at": "2027-01-01T00:00:00+00:00",
                "last_updated_at": "2027-01-01T00:00:00+00:00",
                "kind": "PDF",
                "data": {},
                "tenant_id": TENANT,
                "election_event_id": event,
                "labels": {},
                "annotations": {},
                "document_id": document,
                "is_hidden": false
            })
        };
        json["support_materials"] = serde_json::json!([
            material("e9999999-0000-5000-8000-000000000000", "doc-1"),
            material("e0000000-0000-5000-8000-000000000000", "   "),
        ]);
        json["election_event"]["presentation"] =
            serde_json::json!({"materials": {"activated": true}});
    });

    let report = validate(&bundle);
    let ids: Vec<&str> = report
        .problems
        .iter()
        .filter_map(|problem| problem.id.as_deref())
        .collect();
    assert!(ids.contains(&"material.wrong-event"), "{report}");
    assert!(ids.contains(&"material.empty-document"), "{report}");
    assert!(
        !ids.contains(&"material.tab-off"),
        "the tab is on: {report}"
    );
    let wrong = report
        .problems
        .iter()
        .find(|problem| problem.id.as_deref() == Some("material.wrong-event"))
        .unwrap();
    assert_eq!(wrong.path, "support_materials[0].election_event_id");
}

#[test]
fn a_grandchild_area_inherits_the_contest_linked_two_levels_up() {
    // The walk goes more than one step: a leaf under a leaf under the linked
    // area still gets a ballot, so there is nothing to warn about.
    let mut bundle = sound();
    bundle.area_contests[0].area_id =
        "a1000000-0000-5000-8000-000000000000".to_string();
    let mut grandchild = bundle.areas[1].clone();
    grandchild.id = "a3000000-0000-5000-8000-000000000000".to_string();
    grandchild.name = Some("North Local 1 Annex".to_string());
    grandchild.parent_id =
        Some("a2000000-0000-5000-8000-000000000000".to_string());
    bundle.areas.push(grandchild);

    let report = validate(&bundle);
    assert!(
        !report
            .problems
            .iter()
            .any(|problem| problem.message.contains("empty ballot")),
        "{report}"
    );
}

// -- signing configuration ------------------------------------------------

fn with_signing(rules: serde_json::Value) -> ImportElectionEventSchema {
    let mut bundle = sound();
    bundle.signing_rules = Some(serde_json::from_value(rules).unwrap());
    bundle
}

fn signing_problem_ids(bundle: &ImportElectionEventSchema) -> Vec<String> {
    validate(bundle)
        .problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .filter_map(|problem| problem.id.clone())
        .filter(|id| id.starts_with("signing."))
        .collect()
}

#[test]
fn sound_signing_rules_raise_nothing() {
    let bundle = with_signing(serde_json::json!([
        {"action": "open-voting", "requirement": "required", "signatures": 100,
         "requester_signing": "allowed", "expires_minutes": 525600},
        {"action": "approve-voter", "requirement": "required", "signatures": 1,
         "requester_signing": "not-allowed", "expires_minutes": null},
        {"action": "close-voting", "requirement": "required", "signatures": 2,
         "requester_signing": "allowed", "expires_minutes": 1}
    ]));
    assert_eq!(signing_problem_ids(&bundle), Vec::<String>::new());
}

#[test]
fn an_action_with_two_rules_is_refused() {
    // Which one would win is anybody's guess, so neither does.
    let bundle = with_signing(serde_json::json!([
        {"action": "open-voting", "requirement": "required", "signatures": 2,
         "requester_signing": "allowed"},
        {"action": "open-voting", "requirement": "not-required", "signatures": 1,
         "requester_signing": "allowed"}
    ]));
    assert_eq!(
        signing_problem_ids(&bundle),
        vec!["signing.duplicate-action"]
    );
    assert!(error_codes(&bundle).contains(&Code::DuplicateId));
}

#[test]
fn signature_counts_outside_one_to_a_hundred_are_refused() {
    for signatures in [0, 101] {
        let bundle = with_signing(serde_json::json!([
            {"action": "close-voting", "requirement": "required",
             "signatures": signatures, "requester_signing": "allowed"}
        ]));
        assert_eq!(
            signing_problem_ids(&bundle),
            vec!["signing.signatures-out-of-range"],
            "{signatures}"
        );
        let report = validate(&bundle);
        let problem = report
            .problems
            .iter()
            .find(|problem| {
                problem.id.as_deref() == Some("signing.signatures-out-of-range")
            })
            .unwrap();
        assert_eq!(problem.details["min"], "1");
        assert_eq!(
            problem.details["max"],
            crate::signing::MAX_SIGNATURES.to_string()
        );
    }
}

#[test]
fn expiries_outside_a_minute_to_a_year_are_refused() {
    for minutes in [0, 525601] {
        let bundle = with_signing(serde_json::json!([
            {"action": "close-voting", "requirement": "required", "signatures": 2,
             "requester_signing": "allowed", "expires_minutes": minutes}
        ]));
        assert_eq!(
            signing_problem_ids(&bundle),
            vec!["signing.expiry-out-of-range"],
            "{minutes}"
        );
    }
}

/// Every id named in a source file, in order.
fn ids_in(source: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = source;
    while let Some(at) = rest.find(".id(\"") {
        rest = &rest[at + 5..];
        let end = rest.find('"').expect("an id is a string literal");
        names.push(&rest[..end]);
        rest = &rest[end..];
    }
    names
}

/// A bundle problem with no name shows English to a Spanish administrator.
///
/// Read off the source rather than off a report, for the reason
/// `every_named_problem_has_its_own_name` gives: no fixture triggers every
/// check, and the check that goes unnamed is the one somebody adds next.
#[test]
fn every_bundle_check_is_named() {
    let source = include_str!("validate.rs");
    // The production half only: the module's own tests construct problems too.
    let source = source.split("#[cfg(test)]").next().unwrap_or(source);
    let raised = source.matches("Problem::error(").count()
        + source.matches("Problem::warning(").count();
    assert_eq!(
        ids_in(source).len(),
        raised,
        "a Problem in validate.rs has no .id(...)"
    );
}

/// One catalogue translates them all, so no two sentences may share a name —
/// across the plan checks, the bundle checks and the importer's own.
#[test]
fn no_two_problems_anywhere_share_a_name() {
    let mut names: Vec<&str> = Vec::new();
    for source in [
        include_str!("validate.rs"),
        include_str!("architect.rs"),
        include_str!("build.rs"),
        include_str!("open.rs"),
        include_str!("import_problems.rs"),
        include_str!("ivr.rs"),
        include_str!("profile.rs"),
        include_str!("sheet.rs"),
        include_str!("xlsx.rs"),
        include_str!("plan_from_workbook.rs"),
        include_str!("plan_from_event.rs"),
    ] {
        names.extend(ids_in(source));
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    let mut duplicated: Vec<&str> = sorted
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    duplicated.dedup();
    assert_eq!(
        duplicated,
        Vec::<&str>::new(),
        "two problems share one name"
    );
}

/// The specifics a translation interpolates travel beside the English.
#[test]
fn a_bundle_problem_carries_its_specifics() {
    let mut bundle = sound();
    bundle.contests[0].min_votes = Some(3);
    bundle.contests[0].max_votes = Some(1);
    let report = validate(&bundle);
    let problem = report
        .problems
        .iter()
        .find(|problem| problem.id.as_deref() == Some("contest.min-above-max"))
        .unwrap_or_else(|| panic!("no min-above-max in {report}"));
    assert_eq!(problem.details["min"], "3");
    assert_eq!(problem.details["max"], "1");
    assert_eq!(problem.code, Code::ContestArithmetic);
}

// -- slates -----------------------------------------------------------------

/// The sound bundle with one slate naming one candidate for president.
fn with_slate(candidate_id: &str) -> ImportElectionEventSchema {
    let mut bundle = sound();
    let slates = serde_json::json!({
        "version": 1,
        "slates": [{
            "id": "forward-together",
            "name": {"en": "Forward Together"},
            "members": {
                "c1000000-0000-5000-8000-000000000000": [candidate_id]
            }
        }]
    });
    bundle.elections[0].annotations = Some(serde_json::json!({
        crate::election_config::slates::SLATES_ANNOTATION: slates.to_string()
    }));
    bundle
}

#[test]
fn slates_that_resolve_are_accepted() {
    let bundle = with_slate("d1000000-0000-5000-8000-000000000000");
    assert_eq!(error_codes(&bundle), Vec::new());
}

#[test]
fn a_slate_naming_a_candidate_the_bundle_lacks_is_refused() {
    let bundle = with_slate("d9000000-0000-5000-8000-000000000000");
    let report = validate(&bundle);
    let problem = report.errors().next().expect("a slate problem");
    assert_eq!(problem.code, Code::DanglingReference);
    assert!(problem
        .path
        .starts_with("elections[0].annotations.sequent.slates"));
    assert_eq!(problem.external_id.as_deref(), Some("officers"));
}

#[cfg(feature = "keycloak")]
#[test]
fn slates_still_resolve_after_the_importer_regenerates_ids() {
    let bundle = with_slate("d1000000-0000-5000-8000-000000000000");
    let document = serde_json::to_string(&bundle).unwrap();
    let (remapped, replaced) = crate::services::replace_uuids::replace_uuids(
        &document,
        vec![TENANT.to_string()],
    );
    assert!(replaced.contains_key("d1000000-0000-5000-8000-000000000000"));
    let imported: ImportElectionEventSchema =
        serde_json::from_str(&remapped).unwrap();
    assert_eq!(error_codes(&imported), Vec::new());
    let annotations = imported.elections[0].annotations.as_ref().unwrap();
    assert!(!annotations
        .to_string()
        .contains("d1000000-0000-5000-8000-000000000000"));
}

// -- ballot identity ----------------------------------------------------------

fn with_presentation(
    presentation: serde_json::Value,
) -> ImportElectionEventSchema {
    let mut bundle = sound();
    bundle.election_event.presentation = Some(presentation);
    bundle
}

fn pseudonymous() -> serde_json::Value {
    serde_json::json!({
        "ballot_identity": "pseudonym",
        "voter_signing_policy": "with-signature",
        "receipts": {"policy": "signed-by-ballot-box"},
    })
}

fn problem_ids(
    bundle: &ImportElectionEventSchema,
    severity: Severity,
) -> Vec<String> {
    validate(bundle)
        .problems
        .iter()
        .filter(|problem| problem.severity == severity)
        .filter_map(|problem| problem.id.clone())
        .collect()
}

const INCOMPATIBLE: &str = "event.pseudonym-incompatible";

#[test]
fn a_known_ballot_identity_is_accepted() {
    for presentation in [
        serde_json::json!({"ballot_identity": "voter-id"}),
        serde_json::json!({"ballot_identity": null}),
        pseudonymous(),
    ] {
        let report = validate(&with_presentation(presentation.clone()));
        assert!(!report.has_errors(), "{presentation}:\n{report}");
    }
}

#[test]
fn a_pseudonym_may_require_voter_credentials() {
    let mut presentation = pseudonymous();
    presentation["voter_signing_policy"] = serde_json::json!("with-credential");
    let report = validate(&with_presentation(presentation));
    assert!(!report.has_errors(), "{report}");
}

#[test]
fn an_unknown_ballot_identity_is_refused() {
    for value in ["Voter-ID", " voter-id ", "foo"] {
        let bundle =
            with_presentation(serde_json::json!({"ballot_identity": value}));
        assert!(
            problem_ids(&bundle, Severity::Error)
                .contains(&"event.ballot-identity-unknown".to_string()),
            "{value}"
        );
    }
}

#[test]
fn a_pseudonym_without_signed_receipts_is_refused() {
    // An error: the database refuses this event on insert anyway
    // (1792400000000_vote_privacy_identity), so no import that worked fails.
    for (key, value) in [
        ("receipts", serde_json::json!({"policy": "disabled"})),
        (
            "voter_signing_policy",
            serde_json::json!("without-signature"),
        ),
    ] {
        let mut presentation = pseudonymous();
        presentation[key] = value;
        let bundle = with_presentation(presentation);
        assert!(
            problem_ids(&bundle, Severity::Error)
                .contains(&INCOMPATIBLE.to_string()),
            "{key}"
        );
    }
}

#[test]
fn a_reconciled_pseudonym_is_refused() {
    let mut bundle = with_presentation(pseudonymous());
    bundle.election_event.annotations =
        Some(serde_json::json!({"datafix:id": "external-event"}));
    assert!(problem_ids(&bundle, Severity::Error)
        .contains(&INCOMPATIBLE.to_string()));
}

#[test]
fn a_pseudonym_with_a_telephone_election_is_refused() {
    for telephone in [serde_json::json!(true), serde_json::json!("true")] {
        let mut bundle = with_presentation(pseudonymous());
        bundle.elections[0].voting_channels =
            Some(serde_json::json!({ "telephone": telephone }));
        assert!(
            problem_ids(&bundle, Severity::Error)
                .contains(&INCOMPATIBLE.to_string()),
            "{telephone}"
        );
        // Voter id is what a telephone vote can carry.
        bundle.election_event.presentation =
            Some(serde_json::json!({"ballot_identity": "voter-id"}));
        assert!(!validate(&bundle).has_errors(), "{telephone}");
    }
}
