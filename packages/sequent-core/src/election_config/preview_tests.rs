// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tests for [`super`].

use super::*;
use crate::election_config::sources::Sources;
use crate::election_config::Workbook;
use crate::types::ceremonies::CeremoniesPolicy;

use crate::election_config::architect::{
    plan_images, to_workbook, Blueprint, CandidateImage, Contact, PlannedArea,
    PlannedCandidate, PlannedContest, PlannedElection, Schedule, Translated,
    Trustee, VotingChannelSet, BLUEPRINT_VERSION,
};
use crate::election_config::policy::{
    Behaviour, Overrides, PolicyPatch, TallyPatch,
};
use crate::election_config::time::Timestamp;

use crate::election_config::{
    build, BuildOptions, ImportElectionEventSchema, TemplateSet,
};

/// `to_workbook` against the census and files the plan is still carrying.
///
/// One function rather than every call site: when the census leaves `Blueprint`,
/// this is where a test says where its voters come from.
fn sources_of(plan: &Blueprint) -> Sources {
    Sources::from_plan(plan)
}

fn workbook_of(plan: &Blueprint) -> Result<Workbook, Problem> {
    to_workbook(plan, &sources_of(plan))
}

fn at(local: &str) -> Timestamp {
    Timestamp::new(local, "America/Phoenix", -420)
}

/// One election, one contest, two candidates, one area. The smallest thing that
/// is still a ballot.
fn sound() -> Blueprint {
    Blueprint {
        version: BLUEPRINT_VERSION,
        auth_preset: None,
        external_id: "union-2027".to_string(),
        name: Translated::new("Union Election 2027"),
        description: Translated::default(),
        voting_channels: VotingChannelSet::default(),
        elections_order: "custom".to_string(),
        show_cast_vote_logs: "show-logs-tab".to_string(),
        languages: vec!["en".to_string(), "es".to_string()],
        default_language: None,
        logo_url: None,
        contacts: vec![Contact {
            name: "Dana Reed".to_string(),
            role: "Returning officer".to_string(),
            email: "dana@example.org".to_string(),
        }],
        trustees: vec![
            Trustee {
                name: "A".to_string(),
                email: "a@example.org".to_string(),
            },
            Trustee {
                name: "B".to_string(),
                email: "b@example.org".to_string(),
            },
            Trustee {
                name: "C".to_string(),
                email: "c@example.org".to_string(),
            },
        ],
        trustee_threshold: 2,
        ceremony_policy: CeremoniesPolicy::MANUAL_CEREMONIES,
        areas: vec![],
        schedule: Schedule {
            key_ceremony: Some(at("2027-02-01T10:00")),
            voting_opens: Some(at("2027-03-01T09:00")),
            voting_closes: Some(at("2027-03-15T17:00")),
            planned_close: None,
            tally_ceremony: Some(at("2027-03-16T10:00")),
            milestones: Vec::new(),
        },
        elections: vec![PlannedElection {
            shared: None,
            external_id: "officers".to_string(),
            name: Translated::new("Officers"),
            description: Translated::default(),
            contests: vec![PlannedContest {
                external_id: "president".to_string(),
                name: Translated::new("President"),
                description: Translated::new("Elects the president"),
                ivr_prompt: Translated::default(),
                max_votes: 1,
                winners: 1,
                allow_writeins: false,
                write_in_slots: 0,
                candidates: vec![
                    PlannedCandidate {
                        external_id: "alice".to_string(),
                        name: Translated::new("Alice"),
                        description: Translated::default(),
                        ivr_prompt: Translated::default(),
                        explicit_blank: false,
                        explicit_invalid: false,
                        disabled: false,

                        image: None,
                        annotations: Default::default(),
                        columns: Default::default(),
                    },
                    PlannedCandidate {
                        external_id: "bob".to_string(),
                        name: Translated::new("Bob"),
                        description: Translated::default(),
                        ivr_prompt: Translated::default(),
                        explicit_blank: false,
                        explicit_invalid: false,
                        disabled: false,

                        image: None,
                        annotations: Default::default(),
                        columns: Default::default(),
                    },
                ],
                areas: Vec::new(),
                overrides: Overrides::default(),
                annotations: Default::default(),
                columns: Default::default(),
            }],
            ..Default::default()
        }],
        defaults: Behaviour::default(),
        notes: String::new(),
        ..Default::default()
    }
}

fn built(plan: &Blueprint) -> Bundle {
    let workbook = workbook_of(plan).expect("the plan compiles to rows");
    let templates = TemplateSet::builtin().unwrap();
    match build(
        &workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    ) {
        Ok(bundle) => bundle,
        Err(report) => panic!("expected a clean build, got:\n{report}"),
    }
}

fn preview(plan: &Blueprint) -> PublicationPreview {
    preview_publication(&built(plan), &PreviewOptions::default())
        .expect("a sound plan previews")
}

// -- what the preview is ---------------------------------------------------

/// The property everything else rests on.
///
/// If this passes, the preview is not a second reading of the plan: it is what
/// the platform's own ballot-style builder makes of the entities the plan
/// compiled into. Nothing in `preview.rs` decides what a ballot contains.
#[test]
fn a_plan_previews_as_the_ballot_the_platform_would_generate() {
    let preview = preview(&sound());

    assert_eq!(preview.ballot_styles.len(), 1, "one area, one election");
    let style = &preview.ballot_styles[0];

    assert_eq!(style.contests.len(), 1);
    let contest = &style.contests[0];
    assert_eq!(contest.candidates.len(), 2);

    // Order is asserted on `sort_order`, not on the array. The Voting Portal
    // sorts a contest's candidates itself at render time, through the platform's
    // own `sortCandidatesInContest` under the contest's `candidates_order` — so
    // the array order carries no promise, and a test that asserted it would be
    // asserting an accident.
    let order = |name: &str| -> Option<i64> {
        contest
            .candidates
            .iter()
            .find(|candidate| candidate.name.as_deref() == Some(name))
            .and_then(|candidate| candidate.presentation.as_ref())
            .and_then(|presentation| presentation.sort_order)
    };
    assert_eq!(order("Alice"), Some(0));
    assert_eq!(order("Bob"), Some(1));

    assert_eq!(contest.max_votes, 1);
    assert_eq!(contest.winning_candidates_num, 1);
}

/// A preview is a document somebody reads, forwards and compares against the
/// last one. Two things would otherwise make every preview of one plan a
/// different file: windmill mints a `Uuid::new_v4()` per ballot style, which is
/// right for a table row and wrong for a document; and a ballot style's
/// translations live in a `HashMap`, whose serialized key order is whatever the
/// hasher produced. [`PublicationPreview::to_document`] is the answer to the
/// second, and this test is why it exists rather than a plain `to_string`.
#[test]
fn two_previews_of_one_plan_are_the_same_bytes() {
    let plan = sound();
    let first = preview(&plan).to_document().to_string();
    let second = preview(&plan).to_document().to_string();
    assert_eq!(first, second);
}

/// Byte equality can pass by luck; this cannot.
///
/// Two `HashMap`s with the same keys can happen to iterate the same way, so the
/// test above proves reproducibility only probabilistically. This states the
/// guarantee directly: every object in the document has its keys in name order,
/// at every depth. It is also the test that fails if `to_document` goes back to
/// trusting `serde_json::Value` to sort for it — which it does not do when
/// `preserve_order` is unified into the build by something else.
#[test]
fn a_document_has_its_keys_in_name_order_at_every_depth() {
    fn ordered(value: &serde_json::Value, where_at: &str) {
        match value {
            serde_json::Value::Object(map) => {
                let keys: Vec<&String> = map.keys().collect();
                let mut sorted = keys.clone();
                sorted.sort();
                assert_eq!(keys, sorted, "keys out of order at {where_at}");
                for (key, nested) in map {
                    ordered(nested, &format!("{where_at}.{key}"));
                }
            }
            serde_json::Value::Array(items) => {
                for (at, nested) in items.iter().enumerate() {
                    ordered(nested, &format!("{where_at}[{at}]"));
                }
            }
            _ => {}
        }
    }

    let plan = sound();
    let document = preview(&plan).to_document();
    // The i18n maps are the ones that move, so the plan must have two languages
    // for this to be able to fail at all.
    assert!(
        plan.languages.len() > 1,
        "needs a bilingual plan to be a test"
    );
    ordered(&document, "document");
}

/// The reason `to_document` is not `to_string`. If this ever stops failing —
/// because `I18nContent` became ordered — `to_document` can go.
#[test]
fn serializing_the_struct_directly_is_not_stable() {
    let plan = sound();
    let ordered: Vec<String> = (0..12)
        .map(|_| serde_json::to_string(&preview(&plan)).unwrap())
        .collect();

    assert!(
        ordered.iter().any(|each| each != &ordered[0]),
        "a HashMap serialized twelve times gave one order every time; if \
         translations are now ordered, delete `to_document`"
    );
}

/// Before the key ceremony there is no key. The platform's own flag says so, and
/// the stand-in is deliberately not a usable one.
#[test]
fn the_preview_key_is_marked_as_not_a_real_key() {
    let preview = preview(&sound());
    let key = preview.ballot_styles[0]
        .public_key
        .as_ref()
        .expect("a ballot style carries a key field");

    assert!(key.is_demo, "a preview must not look like a live ballot");
    assert_eq!(key.public_key, NOT_A_KEY);
}

/// `create_ballot_style` used to read `DEMO_PUBLIC_KEY` from the process
/// environment on its happy path, with a `?`. `std::env::var` always fails on
/// `wasm32-unknown-unknown`, so this call is the whole reason the read moved into
/// the branch that needs it: a preview passes the key it wants shown instead.
///
/// Proved by setting the variable to something a preview must not use, rather than
/// by requiring it unset. The devenv shell exports `DEMO_PUBLIC_KEY`, so the old
/// assertion could not hold inside the devcontainer — and a preview ignoring a
/// variable that happens to be absent proves nothing about whether it reads one.
#[test]
fn a_preview_needs_no_environment() {
    std::env::set_var("DEMO_PUBLIC_KEY", "a-key-a-preview-must-never-show");

    let preview = preview(&sound());
    let key = preview.ballot_styles[0]
        .public_key
        .as_ref()
        .expect("a ballot style carries a key field");

    assert_eq!(key.public_key, NOT_A_KEY);
    assert!(key.is_demo);
}

// -- what the file is ------------------------------------------------------

/// The keys `voting-portal/src/routes/PreviewPublicationEvent.tsx` destructures
/// off the document it fetches. A preview the portal cannot open is not a
/// preview; renaming one of these would break it silently, at the point where
/// somebody is looking at a blank screen instead of a ballot.
#[test]
fn the_document_has_the_five_keys_the_voting_portal_reads() {
    let document = preview(&sound()).to_document();
    let object = document.as_object().expect("an object");

    let mut keys: Vec<&String> = object.keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "ballot_styles",
            "documents",
            "election_event",
            "elections",
            "support_materials"
        ]
    );
}

// -- districting -----------------------------------------------------------

/// One ballot style per area × election, and an area inherits its ancestors'
/// contests. This is the resolution `elections_contests_for_area` performs for
/// windmill, called here so a preview cannot show a voter a contest they will not
/// be given.
#[test]
fn each_area_gets_the_contests_it_and_its_parents_vote_on() {
    let mut plan = sound();
    plan.areas = vec![
        PlannedArea {
            external_id: "national".to_string(),
            name: "National".to_string(),
            parent_external_id: None,
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        },
        PlannedArea {
            external_id: "north".to_string(),
            name: "North".to_string(),
            parent_external_id: Some("national".to_string()),
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        },
        PlannedArea {
            external_id: "south".to_string(),
            name: "South".to_string(),
            parent_external_id: Some("national".to_string()),
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        },
    ];

    // President is national — everybody votes on it. The regional seat is
    // North's alone.
    plan.elections[0].contests[0].areas = vec!["national".to_string()];
    plan.elections[0].contests.push(PlannedContest {
        external_id: "north-seat".to_string(),
        name: Translated::new("North seat"),
        description: Translated::default(),
        ivr_prompt: Translated::default(),
        max_votes: 1,
        winners: 1,
        allow_writeins: false,
        write_in_slots: 0,
        candidates: vec![PlannedCandidate {
            external_id: "cleo".to_string(),
            name: Translated::new("Cleo"),
            description: Translated::default(),
            ivr_prompt: Translated::default(),
            explicit_blank: false,
            explicit_invalid: false,
            disabled: false,

            image: None,
            annotations: Default::default(),
            columns: Default::default(),
        }],
        areas: vec!["north".to_string()],
        overrides: Overrides::default(),
        annotations: Default::default(),
        columns: Default::default(),
    });

    let bundle = built(&plan);
    let schema: ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();
    assert_eq!(preview.ballot_styles.len(), 3, "three areas, one election");

    // A ballot style names its area by id, so the name has to come back through
    // the entities it was built from.
    let count = |area_name: &str| -> usize {
        let area = schema
            .areas
            .iter()
            .find(|area| area.name.as_deref() == Some(area_name))
            .unwrap_or_else(|| panic!("no area called {area_name}"));
        preview
            .ballot_styles
            .iter()
            .find(|style| style.area_id == area.id)
            .map(|style| style.contests.len())
            .unwrap_or_else(|| panic!("no ballot style for {area_name}"))
    };

    assert_eq!(
        count("North"),
        2,
        "North inherits President and has its own"
    );
    assert_eq!(count("South"), 1, "South only votes on President");
    assert_eq!(count("National"), 1, "the parent has no regional seat");
}

// -- the ballot rules actually reach the ballot ----------------------------

/// The rules screen is the wizard's biggest surface, and until this test the only
/// proof they landed anywhere was a CSV column. Here they are on the contest a
/// voter is handed.
#[test]
fn a_contests_own_rules_reach_the_ballot_a_voter_is_given() {
    let mut plan = sound();
    plan.elections[0].contests[0].overrides = Overrides {
        policies: PolicyPatch {
            over_vote: Some(
                "not-allowed-with-msg-and-disable".parse().unwrap(),
            ),
            ..PolicyPatch::default()
        },
        tally: TallyPatch {
            min_votes: Some(1),
            ..TallyPatch::default()
        },
        ..Overrides::default()
    };

    let preview = preview(&plan);
    let contest = &preview.ballot_styles[0].contests[0];

    assert_eq!(contest.min_votes, 1);
    let presentation = contest
        .presentation
        .as_ref()
        .expect("a contest carries its presentation");
    assert_eq!(
        presentation.over_vote_policy,
        Some(crate::ballot::EOverVotePolicy::NOT_ALLOWED_WITH_MSG_AND_DISABLE)
    );
}

// -- the schedule ----------------------------------------------------------

/// The window shown on a preview is the one in
/// `export_scheduled_events-<id>.csv`, which is where the platform reads it from
/// — not the plan's own schedule, which could in principle have failed to reach
/// the bundle.
#[test]
fn the_window_comes_from_the_rows_the_importer_reads() {
    let preview = preview(&sound());
    let dates = preview.ballot_styles[0]
        .election_dates
        .as_ref()
        .expect("a ballot style carries its dates");
    let scheduled = dates
        .scheduled_event_dates
        .as_ref()
        .expect("the plan schedules a voting period");

    assert!(
        scheduled.contains_key("START_VOTING_PERIOD"),
        "expected a start; got {:?}",
        scheduled.keys().collect::<Vec<_>>()
    );
    assert!(scheduled.contains_key("END_VOTING_PERIOD"));
}

// -- refusals --------------------------------------------------------------

/// An event whose areas vote on nothing produces no ballot styles. Showing an
/// empty preview would read as "the ballot is fine and empty" rather than "no
/// voter would be given anything".
#[test]
fn a_plan_nobody_would_get_a_ballot_for_says_so() {
    let mut plan = sound();
    plan.areas = vec![PlannedArea {
        external_id: "north".to_string(),
        name: "North".to_string(),
        parent_external_id: None,
        allow_early_voting: false,
        description: String::new(),
        annotations: Default::default(),
        columns: Default::default(),
    }];
    // A contest assigned to an area that is not North: no area votes on it.
    plan.elections[0].contests[0].areas = vec!["north".to_string()];

    let bundle = built(&plan);
    let mut broken = bundle.clone();
    // Drop the area_contests, which is what "nobody votes on anything" looks
    // like once it has been built.
    if let Some(object) = broken.export.as_object_mut() {
        object.insert(
            "area_contests".to_string(),
            serde_json::Value::Array(Vec::new()),
        );
    }

    let report = preview_publication(&broken, &PreviewOptions::default())
        .expect_err("no ballot means no preview");
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("no voter would be given")));
}

// -- naming the areas for a picker -----------------------------------------

/// A ballot style names its area by id, because that is what the platform
/// writes. A wizard offering four uuids as a choice is not offering a choice, so
/// the names travel beside the document rather than inside it.
#[test]
fn the_areas_come_back_named_without_changing_the_document() {
    let mut plan = sound();
    plan.areas = vec![
        PlannedArea {
            external_id: "north".to_string(),
            name: "North".to_string(),
            parent_external_id: None,
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        },
        PlannedArea {
            external_id: "south".to_string(),
            name: "South".to_string(),
            parent_external_id: None,
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        },
    ];
    plan.elections[0].contests[0].areas =
        vec!["north".to_string(), "south".to_string()];

    let bundle = built(&plan);
    let schema: ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();

    let mut names: Vec<String> = preview
        .areas(&schema)
        .into_iter()
        .map(|area| area.name)
        .collect();
    names.sort();
    assert_eq!(names, vec!["North".to_string(), "South".to_string()]);

    // And the document itself is untouched — still the five keys the platform
    // writes, with no sixth one for the names.
    let document = preview.to_document();
    let mut keys: Vec<&String> = document.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "ballot_styles",
            "documents",
            "election_event",
            "elections",
            "support_materials"
        ]
    );
}

/// A picker over elections needs their names, for the same reason areas do.
///
/// A ballot style names its election by the id windmill will write. The wizard's
/// preview shows one area × one election, because that is what a voter is handed,
/// so it needs to label the choice — and an election carries no `name` column: the
/// platform keeps it under `presentation.i18n.<lang>.name`.
#[test]
fn the_elections_come_back_named_from_their_presentation() {
    let mut plan = sound();
    plan.elections[0].name = Translated::new("Officers");
    // Cloned and renamed rather than built field by field: a field added to
    // `PlannedElection` later should not break a test about names.
    let mut second = plan.elections[0].clone();
    second.external_id = "bylaws".to_string();
    second.name = Translated::new("Bylaw amendments");
    // Identifiers are unique across the whole event, not per election, so the
    // clone's contests and candidates need their own.
    for contest in &mut second.contests {
        contest.external_id = format!("bylaws-{}", contest.external_id);
        for candidate in &mut contest.candidates {
            candidate.external_id = format!("bylaws-{}", candidate.external_id);
        }
    }
    plan.elections.push(second);

    let bundle = built(&plan);
    let schema: ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();

    let mut names: Vec<String> = preview
        .elections(&schema)
        .into_iter()
        .map(|election| election.name)
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["Bylaw amendments".to_string(), "Officers".to_string()]
    );

    // One entry per election, not one per ballot style: an election with ballots
    // in four areas is still one choice in the picker.
    assert_eq!(preview.elections(&schema).len(), 2);
}

#[test]
fn a_candidates_photograph_previews_from_the_plans_own_bytes() {
    // The bundle names a photograph at `tenant-…/document-…/face.png`, which is
    // relative to `PUBLIC_BUCKET_URL` and correct for a ballot a voter opens after
    // import. A preview has imported nothing and has no bucket, so that path
    // resolves against whatever serves the wizard and 404s — the reviewer sees a
    // broken picture where a photograph is configured, which is the one thing a
    // preview must not misreport. The bytes are in the plan, so the preview uses
    // them.
    let mut plan = sound();
    plan.elections[0].contests[0].candidates[0].image = Some(CandidateImage {
        file_name: "face.png".to_string(),
        // A one-pixel PNG: enough to be encoded and compared, and no byte of it is
        // load-bearing.
        bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3],
    });

    let workbook = workbook_of(&plan).expect("the plan compiles to rows");
    let bundle = build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions {
            images: plan_images(&plan, &sources_of(&plan)),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .expect("a sound plan builds");

    // The bundle that ships is untouched: the file is uploaded and the url points
    // into the bucket, exactly as before.
    let shipped = bundle.export["candidates"][0]["presentation"]["urls"][0]
        ["url"]
        .as_str()
        .expect("the built candidate keeps a bucket path");
    assert!(
        shipped.starts_with("tenant-"),
        "the shipped bundle should still carry a bucket path, got {shipped}"
    );

    let preview = preview_publication(&bundle, &PreviewOptions::default())
        .expect("a sound plan previews");

    let styles = serde_json::to_string(&preview.ballot_styles).unwrap();
    assert!(
        styles.contains("data:image/png;base64,iVBORwECAw=="),
        "the preview should carry the photograph inline, got:\n{styles}"
    );
    assert!(
        !styles.contains("face.png"),
        "no bucket path should survive in the preview:\n{styles}"
    );
}

// -- pickers over several ballots ------------------------------------------

/// `sound()` with two areas the one contest is on.
fn two_areas() -> Blueprint {
    let mut plan = sound();
    plan.areas = ["north", "south"]
        .iter()
        .map(|id| PlannedArea {
            external_id: id.to_string(),
            name: id.to_uppercase(),
            parent_external_id: None,
            allow_early_voting: false,
            description: String::new(),
            annotations: Default::default(),
            columns: Default::default(),
        })
        .collect();
    plan.elections[0].contests[0].areas =
        vec!["north".to_string(), "south".to_string()];
    plan
}

#[test]
fn an_election_on_several_areas_is_one_choice_in_the_picker() {
    let bundle = built(&two_areas());
    let schema: ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();
    assert_eq!(preview.ballot_styles.len(), 2, "one ballot per area");
    assert_eq!(preview.elections(&schema).len(), 1);
    assert_eq!(preview.areas(&schema).len(), 2);
}

#[test]
fn an_area_voting_in_several_elections_is_one_choice_in_the_picker() {
    let mut plan = sound();
    let mut second = plan.elections[0].clone();
    second.external_id = "bylaws".to_string();
    for contest in &mut second.contests {
        contest.external_id = format!("bylaws-{}", contest.external_id);
        for candidate in &mut contest.candidates {
            candidate.external_id = format!("bylaws-{}", candidate.external_id);
        }
    }
    plan.elections.push(second);

    let bundle = built(&plan);
    let schema: ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();
    assert_eq!(preview.ballot_styles.len(), 2, "one ballot per election");
    assert_eq!(preview.areas(&schema).len(), 1);
    assert_eq!(preview.elections(&schema).len(), 2);
}

// -- what a preview cannot be made from ------------------------------------

fn refused(bundle: &Bundle) -> Report {
    match preview_publication(bundle, &PreviewOptions::default()) {
        Ok(_) => panic!("expected no preview"),
        Err(report) => report,
    }
}

#[test]
fn a_bundle_that_is_not_the_import_schema_has_nothing_to_preview() {
    let mut bundle = built(&sound());
    bundle.export = serde_json::json!({"election_event": 3});
    let report = refused(&bundle);
    assert!(report.problems[0]
        .message
        .contains("does not match the import schema"));
}

#[test]
fn a_bundle_with_no_elections_has_no_ballot_to_show() {
    let mut bundle = built(&sound());
    bundle.export["elections"] = serde_json::json!([]);
    let report = refused(&bundle);
    assert_eq!(report.problems[0].path, "elections");
}

#[test]
fn areas_that_do_not_form_a_tree_cannot_be_previewed() {
    let mut bundle = built(&two_areas());
    let areas = bundle.export["areas"].as_array_mut().unwrap();
    let first = areas[0]["id"].clone();
    let second = areas[1]["id"].clone();
    areas[0]["parent_id"] = second;
    areas[1]["parent_id"] = first;
    let report = refused(&bundle);
    assert_eq!(report.problems[0].path, "areas");
    assert!(report.problems[0].message.contains("do not form a tree"));
}

#[test]
fn an_event_with_no_identifier_cannot_name_its_preview_ballots() {
    let mut bundle = built(&sound());
    bundle.event_external_id = String::new();
    let report = refused(&bundle);
    assert_eq!(report.problems[0].path, "external_id");
}

// -- inline images -----------------------------------------------------------

#[test]
fn an_inline_image_says_what_type_it_is_by_its_extension() {
    let mut bundle = built(&sound());
    bundle.images = [
        "a.PNG", "b.jpg", "c.jpeg", "d.gif", "e.webp", "f.svg", "g.avif",
        "h.jfif", "noext",
    ]
    .iter()
    .enumerate()
    .map(|(n, name)| crate::election_config::build::ImageFile {
        document_id: format!("doc-{n}"),
        file_name: name.to_string(),
        bytes: vec![1, 2, 3],
    })
    .collect();

    let inline = inline_images(&bundle);
    let mime = |n: usize, name: &str| {
        let path =
            format!("tenant-{}/document-doc-{n}/{name}", bundle.tenant_id);
        let data = inline.get(&path).unwrap_or_else(|| panic!("{path}"));
        data.strip_prefix("data:")
            .and_then(|rest| rest.split_once(';'))
            .map(|(mime, _)| mime.to_string())
            .unwrap()
    };
    assert_eq!(mime(0, "a.PNG"), "image/png");
    assert_eq!(mime(1, "b.jpg"), "image/jpeg");
    assert_eq!(mime(2, "c.jpeg"), "image/jpeg");
    assert_eq!(mime(3, "d.gif"), "image/gif");
    assert_eq!(mime(4, "e.webp"), "image/webp");
    assert_eq!(mime(5, "f.svg"), "image/svg+xml");
    assert_eq!(mime(6, "g.avif"), "image/avif");
    assert_eq!(mime(7, "h.jfif"), "image");
    assert_eq!(mime(8, "noext"), "image");
    assert!(inline.values().all(|data| data.ends_with(";base64,AQID")));
}

#[test]
fn the_logo_previews_inline_and_a_link_that_is_not_a_picture_is_left_alone() {
    let mut bundle = built(&sound());
    bundle.images = vec![crate::election_config::build::ImageFile {
        document_id: "logo-doc".to_string(),
        file_name: "logo.png".to_string(),
        bytes: vec![1, 2, 3],
    }];
    let path = bundle.images[0].public_path(&bundle.tenant_id);
    bundle.export["election_event"]["presentation"]["logo_url"] =
        serde_json::json!(path);
    bundle.export["candidates"][0]["presentation"]["urls"] = serde_json::json!([
        {"url": "https://example.org/manifesto", "is_image": false},
        {"url": "https://example.org/elsewhere.png", "is_image": true}
    ]);

    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();
    let document = serde_json::to_string(&preview.to_document()).unwrap();
    assert!(
        document.contains("data:image/png;base64,AQID"),
        "the logo is inline: {document}"
    );
    assert!(!document.contains("logo.png"), "{document}");
    assert!(document.contains("https://example.org/manifesto"));
    assert!(
        document.contains("https://example.org/elsewhere.png"),
        "a picture the bundle does not carry keeps its link"
    );
}

// -- ballot design digests -------------------------------------------------

/// `two_areas()` plus a second election that only the north votes in.
fn two_elections() -> Blueprint {
    let mut plan = two_areas();
    let mut auditors = plan.elections[0].clone();
    auditors.external_id = "auditors".to_string();
    auditors.name = Translated::new("Auditors");
    let contest = &mut auditors.contests[0];
    contest.external_id = "auditor".to_string();
    contest.name = Translated::new("Auditor");
    contest.areas = vec!["north".to_string()];
    for candidate in &mut contest.candidates {
        candidate.external_id = format!("auditor-{}", candidate.external_id);
    }
    plan.elections.push(auditors);
    plan
}

/// What the importer does to a bundle: every UUID, wherever it appears,
/// replaced by a new one.
fn renumbered(bundle: &Bundle) -> Bundle {
    fn renumber_text(text: &str, seen: &mut HashMap<String, String>) -> String {
        let mut out = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let head = rest.get(..36).filter(|head| {
                head.contains('-') && uuid::Uuid::parse_str(head).is_ok()
            });
            match head {
                Some(head) => {
                    let next = seen.len() as u128 + 1;
                    let replacement = seen
                        .entry(head.to_string())
                        .or_insert_with(|| {
                            uuid::Uuid::from_u128(0xfeed_0000 + next)
                                .hyphenated()
                                .to_string()
                        })
                        .clone();
                    out.push_str(&replacement);
                    rest = &rest[36..];
                }
                None => {
                    let mut chars = rest.chars();
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                    rest = chars.as_str();
                }
            }
        }
        out
    }

    fn walk(value: &Value, seen: &mut HashMap<String, String>) -> Value {
        match value {
            Value::String(text) => Value::String(renumber_text(text, seen)),
            Value::Array(items) => Value::Array(
                items.iter().map(|item| walk(item, seen)).collect(),
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(name, nested)| {
                        (renumber_text(name, seen), walk(nested, seen))
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    let mut seen = HashMap::new();
    let mut copy = bundle.clone();
    copy.export = walk(&bundle.export, &mut seen);
    for image in &mut copy.images {
        image.document_id = renumber_text(&image.document_id, &mut seen);
    }
    copy
}

#[test]
fn a_bundle_has_one_design_per_area_and_election() {
    let digests = ballot_design_digests(&built(&two_elections()))
        .expect("a sound plan has designs");
    let named: Vec<(&str, &str)> = digests
        .iter()
        .map(|digest| (digest.area.as_str(), digest.election.as_str()))
        .collect();
    assert_eq!(
        named,
        vec![
            ("NORTH", "auditors"),
            ("NORTH", "officers"),
            ("SOUTH", "officers"),
        ]
    );
    assert!(digests.iter().all(|digest| digest.sha256.len() == 64
        && digest.sha256.chars().all(|c| c.is_ascii_hexdigit())));
}

#[test]
fn the_same_plan_has_the_same_design_digests() {
    assert_eq!(
        ballot_design_digests(&built(&two_elections())).unwrap(),
        ballot_design_digests(&built(&two_elections())).unwrap()
    );
}

#[test]
fn a_published_receipt_key_does_not_change_the_signed_design() {
    use crate::ballot::{BallotBoxKey, ReceiptsPolicy};

    let bundle = built(&two_elections());
    let approved =
        design::versioned(&[], ballot_design_digests(&bundle).unwrap());
    let (schema, mut styles) = ballot_styles(
        &bundle,
        bundle.export.clone(),
        &PreviewOptions::default(),
    )
    .unwrap();
    let keys = DesignKeys::of_entities(
        &schema.areas,
        &schema.elections,
        &schema.contests,
        &schema.candidates,
    )
    .unwrap();
    let compare = |styles: &[BallotStyle]| {
        let digests = design::ballot_design_digests(styles, &keys).unwrap();
        design::mismatches(&approved, &digests)
    };

    assert!(styles.iter().all(|style| style.ballot_box_key.is_none()));
    assert!(compare(&styles).is_empty());

    // An explicit null also represents the same legacy, pre-publish style.
    let mut null_key = serde_json::to_value(&styles[0]).unwrap();
    null_key["ballot_box_key"] = Value::Null;
    styles[0] = serde_json::from_value(null_key).unwrap();
    assert!(compare(&styles).is_empty());

    // The receiver attaches the validated receipt key only at publication.
    for id in ["test-key-1", "test-key-2"] {
        styles[0].ballot_box_key = Some(BallotBoxKey {
            key_id: id.to_string(),
            public_key: format!("synthetic-public-key-{id}"),
        });
        assert!(compare(&styles).is_empty());
    }

    // Receipt *policy* is approved design; it must still be checked.
    let receipt = styles[0]
        .election_event_presentation
        .as_mut()
        .unwrap()
        .receipts
        .as_mut()
        .unwrap();
    receipt.policy = Some(ReceiptsPolicy::DISABLED);
    assert_eq!(compare(&styles).len(), 1);

    let mut changed = two_elections();
    changed.elections[1].contests[0].candidates[0].name =
        Translated::new("Alicia");
    let altered = ballot_design_digests(&built(&changed)).unwrap();
    assert_eq!(design::mismatches(&approved, &altered).len(), 1);
}

#[test]
fn design_digests_survive_the_importer_renumbering_every_id() {
    let mut plan = two_elections();
    plan.elections[0].contests[0].candidates[0].image = Some(CandidateImage {
        file_name: "face.png".to_string(),
        bytes: vec![0x89, b'P', b'N', b'G', 1, 2, 3],
    });
    let workbook = workbook_of(&plan).unwrap();
    let bundle = build(
        &workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions {
            images: plan_images(&plan, &sources_of(&plan)),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    let imported = renumbered(&bundle);
    assert_ne!(
        bundle.export, imported.export,
        "the renumbering changes the document"
    );

    assert_eq!(
        ballot_design_digests(&bundle).unwrap(),
        ballot_design_digests(&imported).unwrap()
    );
}

#[test]
fn a_raw_style_hash_does_not_survive_the_renumbering() {
    // Why the digest normalises: the platform's own style, hashed as it is,
    // changes on import although nothing a voter sees has.
    let raw = |bundle: &Bundle| {
        let preview =
            preview_publication(bundle, &PreviewOptions::default()).unwrap();
        serde_json::to_string(&preview.ballot_styles[0].contests).unwrap()
    };
    let bundle = built(&two_elections());
    assert_ne!(raw(&bundle), raw(&renumbered(&bundle)));
}

#[test]
fn a_change_to_one_contest_changes_only_the_designs_it_is_on() {
    let before = ballot_design_digests(&built(&two_elections())).unwrap();
    let mut changed = two_elections();
    changed.elections[1].contests[0].candidates[0].name =
        Translated::new("Alicia");
    let after = ballot_design_digests(&built(&changed)).unwrap();

    let moved: Vec<(&str, &str)> = before
        .iter()
        .zip(&after)
        .filter(|(old, new)| old.sha256 != new.sha256)
        .map(|(old, _)| (old.area.as_str(), old.election.as_str()))
        .collect();
    assert_eq!(moved, vec![("NORTH", "auditors")]);
}

#[test]
fn the_design_digest_leaves_the_voting_window_to_the_schedule_file() {
    let mut later = two_elections();
    later.schedule.voting_opens = Some(at("2027-03-02T09:00"));
    assert_eq!(
        ballot_design_digests(&built(&two_elections())).unwrap(),
        ballot_design_digests(&built(&later)).unwrap()
    );
}

#[test]
fn a_bundle_that_is_not_an_import_document_has_no_design_digests() {
    let mut bundle = built(&two_elections());
    bundle.export = json!({"elections": "none"});
    let report = ballot_design_digests(&bundle).unwrap_err();
    assert!(report.has_errors());
    assert!(
        report
            .errors()
            .any(|problem| problem.message.contains("import schema")),
        "{report}"
    );
}

#[test]
fn an_area_that_lost_its_name_has_no_design_digests() {
    let mut bundle = built(&two_elections());
    bundle.export["areas"][0]["name"] = Value::Null;
    let report = ballot_design_digests(&bundle).unwrap_err();
    let problem = report.errors().next().expect("an error");
    assert_eq!(problem.id.as_deref(), Some("design.no-stable-key"));
    assert_eq!(problem.details["kind"], "area");
}
