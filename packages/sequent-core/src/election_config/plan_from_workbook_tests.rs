// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reader, held against the writer.
//!
//! The property test compares **workbooks, not plans**, and that is the whole
//! design of this file. Behaviour preservation is the actual contract: three of the
//! mappings are deliberately not injective — resolved contest behaviour, a contest
//! on every area, a plan with no areas — and comparing plans would need an
//! exception for each. Comparing what they *produce* makes all three pass by
//! construction, and still fails the moment somebody adds a column to one side and
//! not the other.

use super::*;
use crate::election_config::architect::{to_workbook, Blueprint};
use crate::election_config::sources::Sources;

/// `to_workbook` against the census and files the plan is still carrying.
///
/// One function rather than every call site: when the census leaves `Blueprint`,
/// this is where a test says where its voters come from.
/// The census `sound()` used to carry in a `voters` field it no longer has.
///
/// One row, with a client's own column on it, because that column is what half
/// this file is about — a census exported from one route must import through the
/// other with the passthrough intact.
fn people() -> Vec<crate::election_config::architect::PlannedVoter> {
    vec![crate::election_config::architect::PlannedVoter {
        username: "ada".to_string(),
        email: "ada@example.org".to_string(),
        area_external_id: "north".to_string(),
        extra: [("department".to_string(), "Engineering".to_string())]
            .into_iter()
            .collect(),
        ..Default::default()
    }]
}

fn beside() -> Sources {
    Sources {
        census: Some(std::sync::Arc::new(
            crate::election_config::sources::VecCensus::new(people()),
        )),
        ..Sources::default()
    }
}

fn workbook_of(plan: &Blueprint) -> Result<Workbook, Problem> {
    to_workbook(plan, &beside())
}

/// The sample plan `architect_tests` uses, rebuilt here.
///
/// A plan somebody could plausibly have filled in, with two languages, two
/// elections, areas, voters, trustees and the six plan-only sheets — so the round
/// trip is over something with the awkward parts in it rather than a stub.
fn sound() -> Blueprint {
    let json = serde_json::json!({
        "version": crate::election_config::architect::BLUEPRINT_VERSION,
        "external_id": "union-2027",
        "name": {"en": "Union Election 2027", "es": "Elección sindical 2027"},
        "description": {"en": "Every officer.", "es": "Todos los cargos."},
        "languages": ["en", "es"],
        "default_language": "en",
        "elections_order": "custom",
        "show_cast_vote_logs": "show-logs-tab",
        "trustee_threshold": 3,
        "notes": "Ask about the hall booking.",
        "contacts": [
            {"name": "Dana Reed", "role": "Returning officer",
             "email": "dana@example.org"}
        ],
        "trustees": [
            {"name": "Ada Lovelace", "email": "ada@example.org"},
            {"name": "Grace Hopper", "email": "grace@example.org"},
            {"name": "Alan Turing", "email": "alan@example.org"}
        ],
        "schedule": {
            "voting_opens": {
                "local": "2027-03-01T09:00",
                "zone": "America/Los_Angeles",
                "offset_minutes": -480
            },
            "voting_closes": {
                "local": "2027-03-05T17:00",
                "zone": "America/Los_Angeles",
                "offset_minutes": -480
            },
            "key_ceremony": {
                "local": "2027-02-25T10:00",
                "zone": "America/Los_Angeles",
                "offset_minutes": -480
            },
            "milestones": [
                {"event": "Nominations close", "date": "2027-02-01"}
            ]
        },
        "areas": [
            {"external_id": "north", "name": "North Local 1"},
            {"external_id": "south", "name": "South Local 2"}
        ],
        "elections": [{
            "external_id": "officers",
            "name": {"en": "Officers", "es": "Cargos"},
            "num_allowed_revotes": 2,
            "spoil_ballot_option": true,
            "contests": [{
                "external_id": "president",
                "name": {"en": "President", "es": "Presidencia"},
                "description": {"en": "One seat.", "es": "Un puesto."},
                "max_votes": 1,
                "winners": 1,
                "areas": ["north"],
                "candidates": [
                    {"external_id": "alice", "name": {"en": "Alice Okonjo"}},
                    {"external_id": "bob", "name": {"en": "Bob Iyer"}}
                ]
            }]
        }],
        "messages": [{
            "kind": "get-out-the-vote",
            "subject": {"en": "You have not voted yet"},
            "body": {"en": "There is still time."},
            "html": {"en": "<p>There is still time.</p>"},
            "schedule": {
                "on": [{"local": "2027-03-04T09:00", "zone": "", "offset_minutes": 0}],
                "weekly": [1, 3],
                "weekly_at": "09:30"
            }
        }],
        "auth_preset": "otp-by-availability"
    });
    serde_json::from_value(json).expect("the sample plan is a plan")
}

fn read(plan: &Blueprint) -> Blueprint {
    let workbook = workbook_of(plan).expect("the plan writes");
    plan_from_workbook(&workbook)
        .expect("and reads back without errors")
        .plan
}

/// The census a workbook reads back, which is where one lives now.
fn read_voters(
    workbook: &Workbook,
) -> Vec<crate::election_config::architect::PlannedVoter> {
    plan_from_workbook(workbook)
        .expect("it reads")
        .sources
        .census
        .as_ref()
        .expect("its census")
        .next_batch(100)
        .expect("readable")
}

/// The property test: what it produces is what it produced.
///
/// Not `plan == plan`, deliberately. Three mappings are not injective and this
/// makes all three pass by construction while still catching a column added to one
/// side and forgotten on the other — which is the failure this exists for.
#[test]
fn a_plan_round_trips_to_the_same_workbook() {
    let plan = sound();
    let once = workbook_of(&plan).expect("the plan writes");
    let twice = workbook_of(&read(&plan)).expect("and writes again");

    assert_eq!(once, twice);
}

#[test]
fn the_event_itself_survives_as_data() {
    let plan = sound();
    let back = read(&plan);

    assert_eq!(back.external_id, plan.external_id);
    assert_eq!(back.name, plan.name);
    assert_eq!(back.description, plan.description);
    assert_eq!(back.languages, plan.languages);
    assert_eq!(back.default_language, plan.default_language);
    assert_eq!(back.elections_order, plan.elections_order);
    assert_eq!(back.show_cast_vote_logs, plan.show_cast_vote_logs);
    assert_eq!(back.voting_channels, plan.voting_channels);
}

#[test]
fn the_ballot_survives_as_data() {
    let plan = sound();
    let back = read(&plan);

    assert_eq!(back.elections.len(), 1);
    let election = &back.elections[0];
    assert_eq!(election.external_id, "officers");
    assert_eq!(election.name, plan.elections[0].name);
    assert_eq!(election.num_allowed_revotes, 2);
    assert!(election.spoil_ballot_option);

    assert_eq!(election.contests.len(), 1);
    let contest = &election.contests[0];
    assert_eq!(contest.external_id, "president");
    assert_eq!(contest.name, plan.elections[0].contests[0].name);
    assert_eq!(contest.max_votes, 1);
    assert_eq!(contest.winners, 1);

    let names: Vec<&str> = contest
        .candidates
        .iter()
        .map(|candidate| candidate.external_id.as_str())
        .collect();
    assert_eq!(names, vec!["alice", "bob"]);
    assert_eq!(contest.candidates[0].name.get("en"), Some("Alice Okonjo"));
}

/// The six sheets exist for no other purpose than to survive exactly.
///
/// Contacts, trustees, the threshold, the ceremony policy and its dates, the
/// milestones and the notes. If these do not come back exactly then adding them was
/// pointless, so they are asserted field by field rather than through the workbook.
#[test]
fn everything_only_a_plan_holds_survives_exactly() {
    let plan = sound();
    let back = read(&plan);

    assert_eq!(back.contacts, plan.contacts);
    assert_eq!(back.trustees, plan.trustees);
    assert_eq!(back.trustee_threshold, 3);
    assert_eq!(back.ceremony_policy, plan.ceremony_policy);
    assert_eq!(back.notes, plan.notes);
    assert_eq!(back.schedule.milestones, plan.schedule.milestones);
    assert_eq!(back.schedule.voting_opens, plan.schedule.voting_opens);
    assert_eq!(back.schedule.voting_closes, plan.schedule.voting_closes);
}

/// A message and its send schedule come back whole.
///
/// The schedule is the one JSON cell in the format, so this is where that decision
/// is proved rather than argued: a list of timestamps each with a zone and an
/// offset, plus the days it repeats on.
#[test]
fn a_message_and_its_schedule_survive() {
    let plan = sound();
    let back = read(&plan);

    assert_eq!(back.messages.len(), 1);
    let message = &back.messages[0];
    assert_eq!(message.kind, plan.messages[0].kind);
    // What a reader sees, not how the map is shaped — see
    // `an_untranslated_string_comes_back_as_a_real_translation`.
    assert_eq!(message.subject.get("en"), Some("You have not voted yet"));
    assert_eq!(message.body.get("en"), Some("There is still time."));
    assert_eq!(
        message.html.get("en"),
        Some("<p>There is still time.</p>"),
        "the HTML body travels: a sender that can render it should not be \
         handed the plain text and told to guess the markup"
    );
    // The whole struct, so a field added to `MessageSchedule` is covered by this
    // test the moment it is added to the fixture — which is the point of comparing
    // structs rather than fields.
    assert_eq!(message.schedule, plan.messages[0].schedule);
    // And named, so a failure says which field rather than printing two structs
    // and leaving the reader to diff them. The hour rides inside the schedule's
    // JSON cell and needed no column of its own; this is the assertion that says
    // so out loud.
    assert_eq!(
        message.schedule.weekly_at, "09:30",
        "the weekly repeat's time of day survives the workbook"
    );
}

/// A language with no translation of its own comes back with one.
///
/// The fourth mapping that is not injective, and the most general: `Translated::get`
/// falls back to English deliberately, because a blank is never the right answer for
/// a candidate's name. So the writer fills every language column with what a reader
/// of that language would have seen, and reading it back makes the fallback real.
///
/// Behaviour-identical — every screen and every ballot shows what it showed before —
/// and worth a test of its own so it is a decision on the record rather than a
/// surprise the first time somebody diffs two plans.
#[test]
fn an_untranslated_string_comes_back_as_a_real_translation() {
    let mut plan = sound();
    plan.elections[0].contests[0].candidates[0].name =
        crate::election_config::architect::Translated::new("Alice Okonjo");

    let back = read(&plan);
    let name = &back.elections[0].contests[0].candidates[0].name;

    assert_eq!(name.get("en"), Some("Alice Okonjo"));
    assert_eq!(
        name.get("es"),
        Some("Alice Okonjo"),
        "which is what a Spanish reader saw before, by fallback"
    );
    assert_eq!(
        name.by_language.len(),
        2,
        "the fallback is text now rather than a rule"
    );
}

/// A ceremony keeps its zone, not just the wall clock somebody typed.
#[test]
fn a_ceremony_time_keeps_the_zone_it_was_chosen_in() {
    let back = read(&sound());
    let ceremony = back.schedule.key_ceremony.expect("it came back");

    assert_eq!(ceremony.local, "2027-02-25T10:00");
    assert_eq!(ceremony.zone, "America/Los_Angeles");
    assert_eq!(ceremony.offset_minutes, -480);
}

#[test]
fn a_voters_own_columns_come_back_with_them() {
    let workbook = workbook_of(&sound()).expect("the plan writes");
    let back = read_voters(&workbook);
    let voter = &back[0];

    assert_eq!(voter.username, "ada");
    assert_eq!(voter.area_external_id, "north");
    assert_eq!(
        voter.extra.get("department").map(String::as_str),
        Some("Engineering"),
        "a client's own column is carried, not dropped"
    );
}

/// Write-in slots are slots, not people.
///
/// The writer mints one row per slot with `presentation.is_write_in`. Reading those
/// as candidates gives a contest two people called "Write-in 1" and "Write-in 2"
/// standing in it, and makes every count of who is standing wrong.
#[test]
fn write_in_rows_come_back_as_slots_rather_than_candidates() {
    let mut plan = sound();
    plan.elections[0].contests[0].allow_writeins = true;
    plan.elections[0].contests[0].write_in_slots = 2;

    let back = read(&plan);
    let contest = &back.elections[0].contests[0];

    assert!(contest.allow_writeins);
    assert_eq!(contest.write_in_slots, 2);
    assert_eq!(
        contest.candidates.len(),
        2,
        "still two real candidates, not four"
    );
}

/// A contest on every area comes back as "every area", not as a list.
#[test]
fn a_contest_on_every_area_stays_on_every_area() {
    let mut plan = sound();
    plan.elections[0].contests[0].areas = Vec::new();

    let back = read(&plan);
    assert!(
        back.elections[0].contests[0].areas.is_empty(),
        "an empty list means every area, and that is what it should still mean"
    );
}

#[test]
fn a_contest_on_one_area_keeps_that_area() {
    let back = read(&sound());
    assert_eq!(back.elections[0].contests[0].areas, vec!["north"]);
}

// -- what it says about a document that is wrong -------------------------------

/// A contest naming an election nobody configured is dropped, not attached.
#[test]
fn a_dangling_reference_names_the_cell_and_drops_the_row() {
    let plan = sound();
    let mut workbook_rows = workbook_of(&plan).unwrap();
    // Rebuild the Contests sheet with an election that does not exist.
    let contests = crate::election_config::sheet::Sheet::from_grid(
        "Contests",
        &[
            vec![
                crate::election_config::paths::Cell::text("external_id"),
                crate::election_config::paths::Cell::text(
                    "election.external_id",
                ),
            ],
            vec![
                crate::election_config::paths::Cell::text("president"),
                crate::election_config::paths::Cell::text("nowhere"),
            ],
        ],
    )
    .unwrap();
    let sheets: Vec<crate::election_config::sheet::Sheet> = workbook_rows
        .sheets()
        .iter()
        .map(|sheet| {
            if sheet.key == "contests" {
                contests.clone()
            } else {
                sheet.clone()
            }
        })
        .collect();
    workbook_rows =
        crate::election_config::sheet::Workbook::new(sheets).unwrap();

    let refused = plan_from_workbook(&workbook_rows)
        .expect_err("a contest with no election cannot be read");
    let problem = refused
        .problems
        .iter()
        .find(|problem| problem.code == Code::DanglingReference)
        .expect("it says which reference dangles");

    let at = problem.at.as_ref().expect("and where");
    assert_eq!(at.sheet, "Contests");
    assert_eq!(at.column.as_deref(), Some("election.external_id"));
    assert!(problem.message.contains("nowhere"));
}

/// Every error, not the first one.
///
/// The dialog that shows these groups four hundred complaints by tab and by kind.
/// A reader that stopped at the first would make that screen pointless, and turn
/// one afternoon's work into four hundred rounds of upload-and-see.
#[test]
fn every_problem_is_collected_rather_than_the_first_one() {
    let bad = crate::election_config::sheet::Workbook::new(vec![
        crate::election_config::sheet::Sheet::from_grid(
            "ElectionEvent",
            &[
                vec![crate::election_config::paths::Cell::text("external_id")],
                vec![crate::election_config::paths::Cell::Blank],
            ],
        )
        .unwrap(),
        // Named but unidentified. Not blank rows: `Sheet::from_grid` drops those
        // without renumbering, so a blank row is not a row at all.
        crate::election_config::sheet::Sheet::from_grid(
            "Elections",
            &[
                vec![
                    crate::election_config::paths::Cell::text("external_id"),
                    crate::election_config::paths::Cell::text(
                        "presentation.i18n.en.name",
                    ),
                ],
                vec![
                    crate::election_config::paths::Cell::Blank,
                    crate::election_config::paths::Cell::text("Officers"),
                ],
                vec![
                    crate::election_config::paths::Cell::Blank,
                    crate::election_config::paths::Cell::text("Delegates"),
                ],
            ],
        )
        .unwrap(),
    ])
    .unwrap();

    let refused =
        plan_from_workbook(&bad).expect_err("none of that reads as a plan");
    assert!(
        refused.problems.len() >= 3,
        "the event and both elections, not just the first: {:?}",
        refused.problems.len()
    );
    assert!(
        refused.problems.iter().all(|problem| problem.at.is_some()),
        "and every one of them points at a cell"
    );
}

/// A workbook with no ElectionEvent sheet says so rather than panicking.
#[test]
fn a_workbook_that_is_not_a_configuration_is_refused() {
    let empty = crate::election_config::sheet::Workbook::new(vec![
        crate::election_config::sheet::Sheet::from_grid(
            "Sheet1",
            &[vec![crate::election_config::paths::Cell::text("hello")]],
        )
        .unwrap(),
    ])
    .unwrap();

    let refused = plan_from_workbook(&empty).expect_err("that is not a plan");
    assert!(refused
        .problems
        .iter()
        .any(|problem| problem.message.contains("ElectionEvent")));
}

// -- the sheets the wizard has no screens for ----------------------------------

/// A janitor workbook's platform sheets are carried, not dropped.
///
/// The point of the whole exercise: somebody opens a real workbook, changes a
/// candidate, rebuilds, and still has their administrator accounts and their realm
/// settings.
#[test]
fn the_platform_sheets_are_carried_through() {
    let plan = sound();
    let mut sheets = workbook_of(&plan).unwrap().sheets().to_vec();
    sheets.push(
        crate::election_config::sheet::Sheet::from_grid(
            "Admin Users",
            &[
                vec![
                    crate::election_config::paths::Cell::text("username"),
                    crate::election_config::paths::Cell::text("email"),
                ],
                vec![
                    crate::election_config::paths::Cell::text("officer"),
                    crate::election_config::paths::Cell::text(
                        "officer@example.test",
                    ),
                ],
            ],
        )
        .unwrap(),
    );
    let workbook =
        crate::election_config::sheet::Workbook::new(sheets).unwrap();

    let back = plan_from_workbook(&workbook).unwrap().plan;
    assert_eq!(back.platform.len(), 1);
    assert_eq!(back.platform[0].key, "adminusers");

    // And it is still there after writing the plan out again, which is what makes
    // the rebuilt delivery carry `admin_users.csv`.
    let again = workbook_of(&back).unwrap();
    let admins = again.sheet("adminusers").expect("admin roster retained");
    assert_eq!(
        admins.rows[0]
            .get("email")
            .and_then(serde_json::Value::as_str),
        Some("officer@example.test"),
    );
}

// -- what a cell cannot carry --------------------------------------------------

/// A logo's *name* survives; its bytes do not, and the reader says so.
///
/// Silence here would be a client rebuilding from a workbook and getting an
/// election event with no logo, discovered by looking at it.
#[test]
fn an_image_that_cannot_travel_is_said_out_loud() {
    let mut plan = sound();
    plan.logo = Some(crate::election_config::architect::CandidateImage {
        file_name: "logo.png".to_string(),
        bytes: vec![1, 2, 3, 4],
    });

    let workbook = workbook_of(&plan).unwrap();
    let read = plan_from_workbook(&workbook).expect("it still reads");

    assert!(read.plan.logo.is_none(), "no bytes came back");
    assert!(
        read.report
            .warnings()
            .any(|problem| problem.message.contains("logo.png")),
        "and the file it lost is named: {:?}",
        read.report.problems
    );
    assert!(
        !read.report.has_errors(),
        "a missing image is a warning, not a refusal"
    );
}

/// Every field of a `Blueprint` is classified, or this fails.
///
/// **The round trip cannot catch a field nobody ever wrote.** If a 31st field is
/// added to `Blueprint` and `to_workbook` never emits it, the workbooks still
/// match and the reader still passes — and the field is silently lost on every
/// import. This is the guard for that: the three lists below have to account for
/// every key, so adding a field fails here until somebody decides which it is.
#[test]
fn every_blueprint_field_is_accounted_for() {
    /// Survives a round trip as data.
    const ROUND_TRIPS: &[&str] = &[
        "external_id",
        "name",
        "description",
        "languages",
        "default_language",
        "language_detection_policy",
        "elections_order",
        "show_cast_vote_logs",
        "voting_channels",
        "ivr",
        "ivr_prompt",
        "logo_url",
        "skip_election_list",
        "show_user_profile",
        "materials_activated",
        "materials_title",
        "materials_subtitle",
        "materials",
        "areas",
        "elections",
        "voters",
        "contacts",
        "trustees",
        "trustee_threshold",
        "ceremony_policy",
        "schedule",
        "notes",
        "platform",
        "defaults",
        "messages",
    ];

    /// Cannot: a cell holds no bytes. The file *name* travels; the contents do
    /// not, and the reader says so out loud rather than dropping them quietly.
    const BYTES_ONLY: &[&str] = &["logo"];

    /// Derived or dead, so there is nothing to carry.
    ///
    /// `version` is stamped `BLUEPRINT_VERSION` on every read. `auth_preset` is
    /// declared and read nowhere at all — `compile_plan` takes the preset from
    /// `BuildOptions`, so a plan's own answer has never had an effect, which is a
    /// finding of its own rather than something this reader should paper over.
    const DERIVED: &[&str] = &["version", "auth_preset"];

    // Deliberately the *maximal* plan: `skip_serializing_if` hides an empty field,
    // so a fixture that leaves one out is a guard that cannot see it. Every field
    // of `sound()` is populated for exactly this reason.
    let plan = sound();
    let as_json = serde_json::to_value(&plan).unwrap();
    let present: std::collections::BTreeSet<String> = as_json
        .as_object()
        .expect("a plan is an object")
        .keys()
        .cloned()
        .collect();

    let classified: std::collections::BTreeSet<String> = ROUND_TRIPS
        .iter()
        .chain(BYTES_ONLY)
        .chain(DERIVED)
        .map(|name| (*name).to_string())
        .collect();

    let unclassified: Vec<&String> = present.difference(&classified).collect();
    assert!(
        unclassified.is_empty(),
        "a Blueprint field nobody has decided about: {unclassified:?}. \
         Add it to ROUND_TRIPS, BYTES_ONLY or DERIVED — and if it round trips, \
         make sure it actually does."
    );
}

/// A Voters sheet with these headers and rows, in place of the fixture's.
fn with_voters(
    grid: &[&[&str]],
) -> Vec<crate::election_config::architect::PlannedVoter> {
    use crate::election_config::paths::Cell;
    use crate::election_config::sheet::{Sheet, Workbook};

    let cells: Vec<Vec<Cell>> = grid
        .iter()
        .map(|row| row.iter().map(|text| Cell::text(*text)).collect())
        .collect();
    let voters = Sheet::from_grid("Voters", &cells).unwrap();

    let workbook = workbook_of(&sound()).expect("the plan writes");
    let sheets: Vec<Sheet> = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            if sheet.key == "voters" {
                voters.clone()
            } else {
                sheet.clone()
            }
        })
        .collect();

    read_voters(&Workbook::new(sheets).unwrap())
}

/// A census written before the column moved still loads.
///
/// Every census a client already has spells the area `area_name`, and read
/// strictly all of them would open with every voter's area blank — thousands of
/// rows, each refused by the build, and nothing on screen to say the column had
/// simply been renamed. The name is resolved to its identifier once, on the way
/// in, and what is saved afterwards is the new spelling.
#[test]
fn a_sheet_that_still_names_the_area_is_understood() {
    let plan = with_voters(&[
        &["username", "area_name"],
        &["ada", "North Local 1"],
        &["grace", "South Local 2"],
    ]);

    assert_eq!(plan[0].area_external_id, "north");
    assert_eq!(plan[1].area_external_id, "south");
}

/// `area.external_id` wins when a sheet carries both.
///
/// A sheet saved by the version that wrote both columns, then edited. The
/// identifier is what the builder has always read, so it is what a disagreement
/// resolves to — and the name does not survive as a passthrough attribute, which
/// would collide with the `area_name` the finished bundle emits.
#[test]
fn the_identifier_wins_over_a_stale_name() {
    let plan = with_voters(&[
        &["username", "area.external_id", "area_name"],
        &["ada", "south", "North Local 1"],
    ]);

    assert_eq!(plan[0].area_external_id, "south");
    assert!(!plan[0].extra.contains_key("area_name"));
}

/// A name no area answers to is kept, not blanked.
///
/// It is already broken. Keeping the text means validation says "no area has
/// external_id 'North Local 4'" against the row that has it, which is visible and
/// fixable; blanking it would leave a voter who silently gets no ballot.
#[test]
fn an_area_name_matching_nothing_survives_to_be_reported() {
    let plan =
        with_voters(&[&["username", "area_name"], &["ada", "North Local 4"]]);

    assert_eq!(plan[0].area_external_id, "North Local 4");
}

#[test]
fn the_telephone_configuration_survives_the_workbook() {
    // The workbook is the janitor's own format and the shape a delivery is
    // handed over in, so "it reaches the event" is only half the claim. This is
    // the other half: plan → xlsx → plan, with nothing lost on the way.
    let mut plan = sound();
    plan.voting_channels.telephone = true;
    plan.ivr = Some(PlannedIvr {
        phone_number: "+18005550100".to_string(),
        flow: vec![
            IvrPhase {
                phase: "language_select".to_string(),
                ..Default::default()
            },
            IvrPhase {
                phase: "announcement".to_string(),
                name: "welcome".to_string(),
                prompt_key: "greeting".to_string(),
                accept_key: "1".to_string(),
                ..Default::default()
            },
            IvrPhase {
                phase: "ballot_loop".to_string(),
                receipt_format: "phonetic_hex_4".to_string(),
                ..Default::default()
            },
        ],
        prompts: [(
            "en".to_string(),
            [("greeting".to_string(), "Welcome".to_string())]
                .into_iter()
                .collect(),
        )]
        .into_iter()
        .collect(),
        retry_limits: BTreeMap::new(),
        assistance_phone: String::new(),
    });

    assert_eq!(read(&plan).ivr, plan.ivr);
}

#[test]
fn a_workbook_may_write_the_ivr_flow_as_a_real_json_object() {
    // What somebody editing the spreadsheet by hand would do first. `Row` runs
    // every cell through `coerce_scalar`, so bracketed text arrives as an object
    // rather than a string — the reader takes either, because refusing the
    // natural spelling would be a rule nobody could guess.
    let mut plan = sound();
    plan.ivr = Some(PlannedIvr {
        flow: vec![IvrPhase {
            phase: "goodbye".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    });

    let back = read(&plan);
    let ivr = back.ivr.expect("the flow came back");
    assert_eq!(ivr.flow.len(), 1);
    assert_eq!(ivr.flow[0].phase, "goodbye");
}

#[test]
fn a_plan_with_no_telephone_writes_no_ivr_columns() {
    // A web-only plan should produce the workbook it always did. Three empty
    // columns on every sheet would show up in every diff and be three more
    // things for somebody reading a delivery to wonder about.
    let workbook = workbook_of(&sound()).expect("the plan writes");
    let headers: Vec<String> = workbook
        .rows(crate::election_config::sheet::SHEET_ELECTION_EVENT)
        .first()
        .expect("an event row")
        .cells
        .iter()
        .map(|(header, _)| header.clone())
        .collect();

    assert!(
        !headers
            .iter()
            .any(|header| header.starts_with("annotations.ivr")),
        "a web-only plan wrote {headers:?}"
    );
}

#[test]
fn a_spoken_prompt_survives_the_workbook_on_every_entity_that_has_one() {
    // Four entities carry a description and so four carry a prompt beside it.
    // Written as one `ivr:i18n` annotation each, which is the shape
    // `parseIvrEntityAnnotations` reads — and read back into the flat
    // `Translated` the wizard edits.
    let mut plan = sound();
    plan.ivr_prompt = Translated::new("Welcome to the union election");
    plan.elections[0].ivr_prompt = Translated::new("Officer elections");
    plan.elections[0].contests[0].ivr_prompt = Translated::new("For President");
    plan.elections[0].contests[0].candidates[0].ivr_prompt =
        Translated::new("Press one for Alice");

    let back = read(&plan);

    assert_eq!(back.ivr_prompt, plan.ivr_prompt);
    assert_eq!(back.elections[0].ivr_prompt, plan.elections[0].ivr_prompt);
    assert_eq!(
        back.elections[0].contests[0].ivr_prompt,
        plan.elections[0].contests[0].ivr_prompt
    );
    assert_eq!(
        back.elections[0].contests[0].candidates[0].ivr_prompt,
        plan.elections[0].contests[0].candidates[0].ivr_prompt
    );
}

#[test]
fn a_plan_nobody_wrote_a_prompt_on_carries_no_prompt_column() {
    // The column appears only when somebody has written one. A blank column on
    // four sheets of every bundle is a diff on every rebuild and four more
    // things for whoever reads a delivery to wonder about.
    let workbook = workbook_of(&sound()).expect("the plan writes");
    for sheet in ["electionevent", "elections", "contests", "candidates"] {
        let headers: Vec<String> = workbook
            .rows(sheet)
            .first()
            .map(|row| row.cells.iter().map(|(h, _)| h.clone()).collect())
            .unwrap_or_default();
        assert!(
            !headers
                .iter()
                .any(|header| header == "annotations.ivr:i18n"),
            "{sheet} wrote a prompt column: {headers:?}"
        );
    }
}

/// An area that allows early voting still allows it after the round trip.
///
/// `to_workbook` spells the answer in the platform's own words,
/// `allow_early_voting` or `no_early_voting`, and the reader understood only a
/// yes or a no — so every area came back closed to early voting.
#[test]
fn an_area_that_allows_early_voting_still_does_after_the_workbook() {
    let mut plan = sound();
    plan.areas[0].allow_early_voting = true;

    let back = read(&plan);

    assert!(back.areas[0].allow_early_voting);
    assert!(!back.areas[1].allow_early_voting);
}

/// A census column holding numbers survives as text.
///
/// An `.xlsx` numeric cell reads as a JSON number, and only strings were kept, so
/// a `member_id` column vanished from every voter with nothing said.
#[test]
fn a_voters_numeric_and_boolean_columns_come_back_as_text() {
    use crate::election_config::paths::Cell;
    use crate::election_config::sheet::{Sheet, Workbook};

    let voters = Sheet::from_grid(
        "Voters",
        &[
            vec![
                Cell::text("username"),
                Cell::text("area.external_id"),
                Cell::text("member_id"),
                Cell::text("dues_paid"),
                Cell::text("note"),
            ],
            vec![
                Cell::text("ada"),
                Cell::text("north"),
                Cell::Int(1042),
                Cell::Bool(true),
                Cell::text("hello"),
            ],
        ],
    )
    .unwrap();
    let workbook = workbook_of(&sound()).expect("the plan writes");
    let sheets: Vec<Sheet> = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            if sheet.key == "voters" {
                voters.clone()
            } else {
                sheet.clone()
            }
        })
        .collect();

    let back = read_voters(&Workbook::new(sheets).unwrap());

    assert_eq!(
        back[0].extra.get("member_id").map(String::as_str),
        Some("1042")
    );
    assert_eq!(
        back[0].extra.get("dues_paid").map(String::as_str),
        Some("true")
    );
    assert_eq!(back[0].extra.get("note").map(String::as_str), Some("hello"));
}

// -- cells as somebody typed them rather than as the writer wrote them ---------

/// A row holding exactly these cells, bypassing the coercion a sheet applies, so
/// a test can put a value in a cell the way a hand-edited file might.
fn row_of(sheet: &str, number: usize, cells: &[(&str, Value)]) -> Row {
    Row {
        sheet: sheet.to_string(),
        number,
        cells: cells
            .iter()
            .map(|(header, value)| ((*header).to_string(), value.clone()))
            .collect(),
    }
}

/// A sheet of those rows, keyed the way `Workbook::rows` looks it up.
fn sheet_of(name: &str, rows: Vec<Vec<(&str, Value)>>) -> Sheet {
    Sheet {
        name: name.to_string(),
        key: crate::election_config::sheet::normalise_sheet_name(name),
        headers: Vec::new(),
        rows: rows
            .iter()
            .enumerate()
            .map(|(offset, cells)| row_of(name, offset + 2, cells))
            .collect(),
    }
}

/// The smallest workbook that reads: one event, plus whatever sheets a test adds.
fn minimal(mut sheets: Vec<Sheet>) -> Workbook {
    if !sheets.iter().any(|sheet| sheet.key == "electionevent") {
        sheets.insert(
            0,
            sheet_of(
                "ElectionEvent",
                vec![vec![("external_id", serde_json::json!("ev"))]],
            ),
        );
    }
    Workbook::new(sheets).expect("distinct sheets")
}

fn errors_of(workbook: &Workbook) -> Vec<Problem> {
    plan_from_workbook(workbook)
        .expect_err("this workbook has an error in it")
        .problems
        .into_iter()
        .filter(|problem| {
            problem.severity == crate::election_config::problem::Severity::Error
        })
        .collect()
}

fn warnings_of(read: &ReadPlan) -> Vec<&Problem> {
    read.report.warnings().collect()
}

#[test]
fn a_yes_or_no_typed_in_words_reads_as_one() {
    use serde_json::json;
    let row = row_of(
        "Elections",
        2,
        &[
            ("a", json!("yes")),
            ("b", json!(" X ")),
            ("c", json!("1")),
            ("d", json!("No")),
            ("e", json!("0")),
            ("f", json!("maybe")),
            ("g", json!(0)),
            ("h", json!(2)),
            ("i", json!(true)),
            ("j", json!(["yes"])),
        ],
    );
    assert_eq!(flag(&row, "a"), Some(true));
    assert_eq!(flag(&row, "b"), Some(true));
    assert_eq!(flag(&row, "c"), Some(true));
    assert_eq!(flag(&row, "d"), Some(false));
    assert_eq!(flag(&row, "e"), Some(false));
    // Neither: the caller's default decides rather than a guess here.
    assert_eq!(flag(&row, "f"), None);
    assert_eq!(flag(&row, "g"), Some(false));
    assert_eq!(flag(&row, "h"), Some(true));
    assert_eq!(flag(&row, "i"), Some(true));
    assert_eq!(flag(&row, "j"), None);
    assert_eq!(flag(&row, "absent"), None);
}

#[test]
fn a_whole_number_typed_as_text_is_still_a_number() {
    use serde_json::json;
    let row = row_of(
        "Contests",
        2,
        &[
            ("text", json!(" 3 ")),
            ("number", json!(4)),
            ("words", json!("three")),
            ("fraction", json!(1.5)),
            ("flag", json!(true)),
        ],
    );
    assert_eq!(whole(&row, "text"), Some(3));
    assert_eq!(whole(&row, "number"), Some(4));
    assert_eq!(whole(&row, "words"), None);
    assert_eq!(whole(&row, "fraction"), None);
    assert_eq!(whole(&row, "flag"), None);
    assert_eq!(whole(&row, "absent"), None);
}

#[test]
fn text_is_read_from_whatever_a_cell_holds() {
    use serde_json::json;
    let row = row_of(
        "ElectionEvent",
        2,
        &[("name", json!("  padded  ")), ("threshold", json!(3))],
    );
    assert_eq!(text(&row, "name"), "padded");
    assert_eq!(text(&row, "threshold"), "3");
    assert_eq!(text(&row, "absent"), "");
}

#[test]
fn early_voting_reads_the_platforms_words_or_a_yes_or_no() {
    use serde_json::json;
    const COLUMN: &str = "presentation.allow_early_voting";
    let with = |value: Value| row_of("Areas", 2, &[(COLUMN, value)]);

    assert!(early_voting(&with(json!(
        crate::election_config::validate::ALLOW_EARLY_VOTING
    ))));
    assert!(!early_voting(&with(json!(
        crate::election_config::validate::NO_EARLY_VOTING
    ))));
    assert!(early_voting(&with(json!("yes"))));
    assert!(early_voting(&with(json!(true))));
    assert!(!early_voting(&with(json!("no"))));
    // Something that is neither is the closed channel, not an open one.
    assert!(!early_voting(&with(json!("perhaps"))));
    assert!(!early_voting(&row_of("Areas", 2, &[])));
}

#[test]
fn a_translation_is_gathered_from_its_columns_only() {
    use serde_json::json;
    let row = row_of(
        "Elections",
        2,
        &[
            ("presentation.i18n.en.name", json!("Officers")),
            ("presentation.i18n.es.name", json!("Cargos")),
            // Blank text is no translation.
            ("presentation.i18n.fr.name", json!("   ")),
            // Not text: not a translation either.
            ("presentation.i18n.de.name", json!(3)),
            // Another field in the same language.
            ("presentation.i18n.en.description", json!("Every officer")),
            // No field after the language.
            ("presentation.i18n.it", json!("nome")),
            // A different prefix altogether.
            ("other.i18n.en.name", json!("Wrong")),
        ],
    );
    let name = translated(&row, "presentation", "name");
    assert_eq!(
        name.by_language,
        [
            ("en".to_string(), "Officers".to_string()),
            ("es".to_string(), "Cargos".to_string()),
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        translated(&row, "presentation", "description")
            .by_language
            .get("en")
            .map(String::as_str),
        Some("Every officer")
    );
}

#[test]
fn a_spoken_prompt_reads_from_a_json_string_and_ignores_what_is_not_one() {
    use serde_json::json;
    let column = crate::election_config::build::IVR_I18N_COLUMN;
    let prompt = |value: Value| {
        ivr_prompt_of(&row_of("Contests", 2, &[(column, value)]))
    };

    let read = prompt(json!(
        r#" {"en": {"prompt": " Press one "}, "es": {"prompt": "  "}, "fr": {"other": "x"}} "#
    ));
    assert_eq!(
        read.by_language,
        [("en".to_string(), "Press one".to_string())]
            .into_iter()
            .collect()
    );

    assert!(prompt(json!("{not json")).by_language.is_empty());
    assert!(prompt(json!("[1, 2]")).by_language.is_empty());
    assert!(prompt(json!(["en"])).by_language.is_empty());
    assert!(ivr_prompt_of(&row_of("Contests", 2, &[]))
        .by_language
        .is_empty());
}

#[test]
fn a_telephone_configuration_written_as_text_is_read_and_a_broken_part_dropped()
{
    use serde_json::json;
    let config = crate::election_config::build::IVR_CONFIG_COLUMN;
    let prompts = crate::election_config::build::IVR_PROMPTS_COLUMN;

    // The config as a JSON string with an unreadable retry-limit map: the flow
    // and the assistance line survive, the limits are dropped.
    let read = read_ivr(&row_of(
        "ElectionEvent",
        2,
        &[
            (
                config,
                json!(r#"{"retry_limits": {"pin": "many"}, "assistance_phone": "+1 555 0100"}"#),
            ),
            (prompts, Value::Null),
        ],
    ))
    .expect("the assistance line is a telephone configuration");
    assert_eq!(read.assistance_phone, "+1 555 0100");
    assert!(read.retry_limits.is_empty());
    assert!(read.prompts.is_empty());
    assert!(read.flow.is_empty());

    // Unparseable text everywhere is no configuration at all.
    assert!(read_ivr(&row_of(
        "ElectionEvent",
        2,
        &[(config, json!("{oops")), (prompts, json!("not json"))],
    ))
    .is_none());

    // A null config and valid prompts written as text.
    let read = read_ivr(&row_of(
        "ElectionEvent",
        2,
        &[
            (config, Value::Null),
            (prompts, json!(r#"{"en": {"welcome": "Hello"}}"#)),
        ],
    ))
    .expect("prompts alone are a configuration");
    assert_eq!(read.prompts["en"]["welcome"], "Hello");
}

// -- what each sheet refuses -------------------------------------------------

#[test]
fn an_event_sheet_with_two_rows_reads_the_first_and_says_so() {
    use serde_json::json;
    let workbook = minimal(vec![sheet_of(
        "ElectionEvent",
        vec![
            vec![
                ("external_id", json!("first")),
                // One language written as plain text rather than a list.
                (
                    "presentation.language_conf.enabled_language_codes",
                    json!(" es "),
                ),
                ("voting_channels.online", json!("no")),
                ("voting_channels.kiosk", json!("yes")),
                ("voting_channels.telephone", json!("x")),
                ("voting_channels.early_voting", json!(1)),
                ("presentation.logo_url", json!("https://example.org/l.png")),
                ("presentation.skip_election_list", json!(true)),
                ("presentation.materials.activated", json!("no")),
            ],
            vec![("external_id", json!("second"))],
        ],
    )]);

    let read =
        plan_from_workbook(&workbook).expect("a second row is a warning");
    assert_eq!(read.plan.external_id, "first");
    assert_eq!(read.plan.languages, ["es"]);
    assert!(!read.plan.voting_channels.online);
    assert!(read.plan.voting_channels.kiosk);
    assert!(read.plan.voting_channels.telephone);
    assert!(read.plan.voting_channels.early_voting);
    assert_eq!(
        read.plan.logo_url.as_deref(),
        Some("https://example.org/l.png")
    );
    assert_eq!(read.plan.skip_election_list, Some(true));
    assert_eq!(read.plan.materials_activated, Some(false));
    assert!(read.plan.ivr.is_none());

    let warnings = warnings_of(&read);
    assert!(
        warnings
            .iter()
            .any(|problem| problem.message.contains("only the first")),
        "{warnings:?}"
    );
    assert_eq!(warnings[0].at.as_ref().unwrap().row, Some(3));
}

#[test]
fn an_event_with_no_identifier_is_refused() {
    let workbook = minimal(vec![sheet_of(
        "ElectionEvent",
        vec![vec![(
            "presentation.language_conf.enabled_language_codes",
            serde_json::json!("   "),
        )]],
    )]);
    let errors = errors_of(&workbook);
    assert!(errors.iter().any(|problem| {
        problem.code == Code::MissingField
            && problem.at.as_ref().and_then(|at| at.column.as_deref())
                == Some("external_id")
    }));
}

#[test]
fn a_row_with_no_identifier_is_refused_on_every_sheet_that_needs_one() {
    use serde_json::json;
    let workbook = minimal(vec![
        sheet_of(
            "Areas",
            vec![
                vec![("external_id", json!("north")), ("name", json!("North"))],
                vec![("name", json!("Nameless"))],
            ],
        ),
        sheet_of(
            "Elections",
            vec![
                vec![("external_id", json!("officers"))],
                vec![("presentation.i18n.en.name", json!("No id"))],
                vec![("external_id", json!("officers"))],
            ],
        ),
        sheet_of(
            "Contests",
            vec![
                vec![
                    ("external_id", json!("president")),
                    ("election.external_id", json!("officers")),
                ],
                vec![("election.external_id", json!("officers"))],
            ],
        ),
        sheet_of(
            "Candidates",
            vec![
                vec![
                    ("external_id", json!("alice")),
                    ("contest.external_id", json!("president")),
                ],
                vec![("contest.external_id", json!("president"))],
                vec![
                    ("external_id", json!("ghost")),
                    ("contest.external_id", json!("vice-president")),
                ],
            ],
        ),
        sheet_of(
            "AreaContests",
            vec![
                vec![
                    ("contest.external_id", json!("president")),
                    ("area.external_id", json!("north")),
                ],
                vec![
                    ("contest.external_id", json!("treasurer")),
                    ("area.external_id", json!("north")),
                ],
                vec![
                    ("contest.external_id", json!("president")),
                    ("area.external_id", json!("atlantis")),
                ],
            ],
        ),
        sheet_of(
            "Voters",
            vec![
                vec![("username", json!("ada"))],
                vec![("email", json!("nobody@example.org"))],
            ],
        ),
    ]);

    let errors = errors_of(&workbook);
    let at = |sheet: &str, row: usize, column: &str| {
        errors.iter().any(|problem| {
            problem.at.as_ref().is_some_and(|at| {
                at.sheet == sheet
                    && at.row == Some(row)
                    && at.column.as_deref() == Some(column)
            })
        })
    };

    assert!(at("Areas", 3, "external_id"), "{errors:#?}");
    assert!(at("Elections", 3, "external_id"), "{errors:#?}");
    assert!(
        errors
            .iter()
            .any(|problem| problem.code == Code::DuplicateId
                && problem.message.contains("officers")),
        "{errors:#?}"
    );
    assert!(at("Contests", 3, "external_id"), "{errors:#?}");
    assert!(at("Candidates", 3, "external_id"), "{errors:#?}");
    assert!(at("Candidates", 4, "contest.external_id"), "{errors:#?}");
    assert!(at("AreaContests", 3, "contest.external_id"), "{errors:#?}");
    assert!(at("AreaContests", 4, "area.external_id"), "{errors:#?}");
    assert!(at("Voters", 3, "username"), "{errors:#?}");
    assert_eq!(errors.len(), 9, "{errors:#?}");
}

#[test]
fn a_voter_with_no_area_at_all_has_a_blank_one_and_a_null_cell_is_no_attribute()
{
    use serde_json::json;
    let workbook = minimal(vec![sheet_of(
        "Voters",
        vec![vec![
            ("username", json!("ada")),
            ("area_name", json!("   ")),
            ("member_id", json!(1001)),
            ("retired", Value::Null),
            ("branch", json!("west")),
        ]],
    )]);
    let voters = read_voters(&workbook);
    assert_eq!(voters[0].area_external_id, "");
    assert_eq!(
        voters[0].extra.get("member_id").map(String::as_str),
        Some("1001")
    );
    assert_eq!(
        voters[0].extra.get("branch").map(String::as_str),
        Some("west")
    );
    assert!(!voters[0].extra.contains_key("retired"));
}

#[test]
fn a_support_material_keeps_its_name_and_says_its_bytes_are_gone() {
    use serde_json::json;
    let workbook = minimal(vec![sheet_of(
        "Materials",
        vec![
            vec![
                ("external_id", json!("guide")),
                ("presentation.i18n.en.title", json!("Voter guide")),
                ("kind", json!("PDF")),
                ("file", json!("guide.pdf")),
                ("is_hidden", json!("yes")),
            ],
            vec![("external_id", json!("link")), ("kind", json!("URL"))],
        ],
    )]);

    let read = plan_from_workbook(&workbook).expect("a warning, not an error");
    let materials = &read.plan.materials;
    assert_eq!(materials.len(), 2);
    assert_eq!(materials[0].external_id, "guide");
    assert_eq!(materials[0].file_name, "guide.pdf");
    assert_eq!(materials[0].kind, "PDF");
    assert!(materials[0].is_hidden);
    assert!(materials[0].bytes.is_empty());
    assert_eq!(
        materials[0].title.by_language.get("en").map(String::as_str),
        Some("Voter guide")
    );
    assert!(!materials[1].is_hidden);
    assert_eq!(materials[1].file_name, "");

    let warnings = warnings_of(&read);
    assert_eq!(warnings.len(), 1, "only the one with a file: {warnings:?}");
    assert!(warnings[0].message.contains("guide.pdf"));
}

#[test]
fn a_schedule_typed_by_hand_is_read_and_an_unknown_event_kept_with_a_warning() {
    use serde_json::json;
    let workbook = minimal(vec![
        sheet_of(
            "ScheduledEvents",
            vec![
                // A wall clock with no offset: the fallback, read as UTC.
                vec![
                    ("event_type", json!("START_VOTING_PERIOD")),
                    ("scheduled_datetime", json!("2027-03-01T09:00")),
                ],
                vec![
                    ("event_type", json!("END_VOTING_PERIOD")),
                    ("scheduled_datetime", json!("2027-03-05T17:00:00-08:00")),
                ],
                // No date: nothing to read, and nothing to say.
                vec![("event_type", json!("START_VOTING_PERIOD"))],
                vec![
                    ("event_type", json!("SEND_REMINDER")),
                    ("scheduled_datetime", json!("2027-03-02T09:00:00Z")),
                ],
            ],
        ),
        sheet_of(
            "Milestones",
            vec![vec![
                ("event", json!("Nominations close")),
                ("date", json!("2027-02-01")),
            ]],
        ),
    ]);

    let read = plan_from_workbook(&workbook).expect("warnings only");
    let schedule = &read.plan.schedule;
    let opens = schedule.voting_opens.as_ref().expect("opens");
    assert_eq!(opens.local, "2027-03-01T09:00");
    assert_eq!(opens.offset_minutes, 0);
    let closes = schedule.voting_closes.as_ref().expect("closes");
    assert_eq!(closes.local, "2027-03-05T17:00");
    assert_eq!(closes.offset_minutes, -480);
    assert_eq!(schedule.milestones.len(), 1);
    assert_eq!(schedule.milestones[0].event, "Nominations close");

    let warnings = warnings_of(&read);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].message.contains("SEND_REMINDER"));
}

/// Editing an imported workbook must not turn a Bangkok-only transition
/// into a transition for every election.
#[test]
fn a_scoped_schedule_round_trips_without_opening_other_elections() {
    use serde_json::json;
    let scheduled = |kind, election, at| {
        vec![
            ("election.external_id", json!(election)),
            ("event_type", json!(kind)),
            ("scheduled_datetime", json!(at)),
        ]
    };
    let open =
        scheduled("START_VOTING_PERIOD", "bangkok", "2026-12-24T18:28:00Z");
    let workbook = |rows| {
        minimal(vec![
            sheet_of(
                "Elections",
                vec![
                    vec![("external_id", json!("bangkok"))],
                    vec![("external_id", json!("tokyo"))],
                ],
            ),
            sheet_of("ScheduledEvents", rows),
        ])
    };
    let read = plan_from_workbook(&workbook(vec![open.clone()])).unwrap();
    assert!(read.plan.schedule.voting_opens.is_none());
    assert!(read.plan.schedule.voting_closes.is_none());
    let with_unsupported = plan_from_workbook(&workbook(vec![
        open.clone(),
        scheduled("SEND_TEMPLATE", "", "2026-12-24T18:28:00Z"),
    ]))
    .unwrap();
    assert_eq!(with_unsupported.plan.platform[0].rows.len(), 1);
    assert!(warnings_of(&with_unsupported)
        .iter()
        .any(|p| p.message.contains("SEND_TEMPLATE")));
    let saved = serde_json::to_string(&read.plan).unwrap();
    let mut plan: Blueprint = serde_json::from_str(&saved).unwrap();
    let expected = &read.plan.platform[0].rows;
    let rebuilt = to_workbook(&plan, &Sources::from_plan(&plan)).unwrap();
    assert_eq!(rebuilt.rows("scheduledevents"), expected);

    plan.schedule.voting_opens = Some(Timestamp::utc("2026-12-24T18:28"));
    let report = super::super::architect::validate_plan(
        &plan,
        &Sources::from_plan(&plan),
    );
    assert!(report
        .problems
        .iter()
        .any(|p| p.message.contains("overlapping")));
    plan.schedule.voting_opens = None;
    plan.elections.retain(|e| e.external_id != "bangkok");
    let report = super::super::architect::validate_plan(
        &plan,
        &Sources::from_plan(&plan),
    );
    assert!(report
        .problems
        .iter()
        .any(|p| p.message.contains("names no election")));

    for (extra, needle) in [
        (open.clone(), "already scheduled"),
        (
            scheduled("START_VOTING_PERIOD", "unknown", "2026-12-24T18:28:00Z"),
            "names no election",
        ),
        (
            scheduled("END_VOTING_PERIOD", "bangkok", "2026-12-24T18:27:00Z"),
            "must close after",
        ),
        (
            scheduled("END_VOTING_PERIOD", "bangkok", "2026-12-24T18:29:00"),
            "RFC3339",
        ),
        (
            scheduled("END_VOTING_PERIOD", "", "2026-12-24T18:29:00Z"),
            "cannot be mixed",
        ),
    ] {
        let refused = errors_of(&workbook(vec![open.clone(), extra]));
        assert!(
            refused.iter().any(|p| p.message.contains(needle)),
            "{refused:?}"
        );
    }
}

/// A row is targeted twice: to an event member and, independently, to a
/// Post (or its whole event). Neither target can disappear on a wizard save.
#[test]
fn scoped_event_windows_survive_the_wizard_without_becoming_a_shared_window() {
    use serde_json::json;
    let scheduled = |kind, member, post, when| {
        vec![
            ("event_type", json!(kind)),
            ("election_event_type", json!(member)),
            ("election.external_id", json!(post)),
            ("scheduled_datetime", json!(when)),
        ]
    };
    let open = "START_VOTING_PERIOD";
    let close = "END_VOTING_PERIOD";
    let first = "2027-01-01T09:00:00Z";
    let second = "2027-01-02T09:00:00Z";
    let third = "2027-01-03T09:00:00Z";
    let workbook = |rows| {
        minimal(vec![
            sheet_of(
                "Elections",
                vec![vec![("external_id", json!("canberra"))]],
            ),
            sheet_of("ScheduledEvents", rows),
        ])
    };
    let wb = workbook(vec![
        scheduled(open, "live", "", third),
        scheduled(open, " ErT ", "", first),
        scheduled(close, "ert", "", second),
        scheduled(open, "FTL", "canberra", second),
    ]);
    let read =
        plan_from_workbook(&wb).expect("the three windows are independent");
    assert!(read.plan.schedule.voting_opens.is_none());
    assert!(read.plan.schedule.voting_closes.is_none());
    let saved = super::super::architect::as_written(&read.plan);
    assert_eq!(
        saved.version, 8,
        "an old writer must not erase the event target"
    );
    let reopened = super::super::architect::read_plan(
        &serde_json::to_string(&*saved).unwrap(),
    )
    .unwrap();
    let roundtrip = to_workbook(&reopened.plan, &reopened.sources).unwrap();
    assert_eq!(
        roundtrip.rows("scheduledevents"),
        wb.rows("scheduledevents")
    );
    let policy_problems =
        super::super::architect::validate_plan(&read.plan, &read.sources);
    assert!(policy_problems.errors().any(|p| p
        .at
        .as_ref()
        .is_some_and(|at| at.column.as_deref() == Some("election_event_type"))
        && p.message.contains("FTL")
        && p.message.contains("not enabled")));
    for (rows, column) in [
        (
            vec![
                scheduled(open, "ert", "", first),
                scheduled(open, "", "", second),
            ],
            "event_type",
        ),
        (
            vec![scheduled(open, "unsupported", "", first)],
            "election_event_type",
        ),
        (
            vec![
                scheduled(open, "ert", "", third),
                scheduled(close, "ert", "", second),
            ],
            "scheduled_datetime",
        ),
        (
            vec![
                scheduled(open, "ert", "", first),
                scheduled(close, "ert", "canberra", second),
            ],
            "election.external_id",
        ),
    ] {
        let problems = errors_of(&workbook(rows));
        assert!(
            problems.iter().any(|p| p.at.as_ref().is_some_and(|at| at
                .row
                .is_some()
                && (at.column.as_deref() == Some(column)
                    || column == "event_type" && p.code == Code::DuplicateId))),
            "{problems:?}"
        );
    }
}

#[test]
fn clearing_the_last_event_target_can_leave_a_shared_event_wide_window() {
    use super::super::architect::{
        as_written, validate_plan, BLUEPRINT_VERSION_WITHOUT_COMPANIONS,
    };
    let mut plan = sound();
    let opens = plan.schedule.voting_opens.take().expect("opening");
    let closes = plan.schedule.voting_closes.take().expect("closing");
    plan.platform.push(sheet_of(
        "ScheduledEvents",
        vec![
            vec![
                ("event_type", serde_json::json!("START_VOTING_PERIOD")),
                (
                    "scheduled_datetime",
                    serde_json::json!(opens.to_rfc3339().unwrap()),
                ),
                ("election_event_type", serde_json::json!("live")),
            ],
            vec![
                ("event_type", serde_json::json!("END_VOTING_PERIOD")),
                (
                    "scheduled_datetime",
                    serde_json::json!(closes.to_rfc3339().unwrap()),
                ),
            ],
        ],
    ));
    let report = validate_plan(&plan, &beside());
    assert!(!report.errors().any(|p| p.path.contains("ScheduledEvents") || p.path == "schedule"), "{report}");
    plan.platform.last_mut().unwrap().rows[0]
        .cells
        .retain(|(key, _)| key != "election_event_type");
    let report = validate_plan(&plan, &beside());
    assert!(!report.errors().any(|p| p.path.contains("ScheduledEvents") || p.path == "schedule"), "{report}");
    assert_eq!(
        as_written(&plan).version,
        BLUEPRINT_VERSION_WITHOUT_COMPANIONS
    );
}

/// Enrollment opens for one election or for the whole event, and closes for
/// the whole event: the plan carries those rows to the package, beside the
/// event-wide voting window, rather than leaving them in the source file.
#[test]
fn an_imported_enrollment_schedule_is_carried_beside_the_voting_window() {
    use serde_json::json;
    let scheduled = |kind, election, at| {
        vec![
            ("election.external_id", json!(election)),
            ("event_type", json!(kind)),
            ("scheduled_datetime", json!(at)),
        ]
    };
    let workbook = minimal(vec![
        sheet_of(
            "Elections",
            vec![
                vec![("external_id", json!("north"))],
                vec![("external_id", json!("south"))],
            ],
        ),
        sheet_of(
            "ScheduledEvents",
            vec![
                scheduled(
                    "START_ENROLLMENT_PERIOD",
                    "north",
                    "2027-01-10T09:00:00+08:00",
                ),
                scheduled(
                    "START_ENROLLMENT_PERIOD",
                    "",
                    "2027-01-11T09:00:00+08:00",
                ),
                scheduled(
                    "END_ENROLLMENT_PERIOD",
                    "",
                    "2027-02-01T17:00:00+08:00",
                ),
                scheduled("START_VOTING_PERIOD", "", "2027-03-01T09:00:00Z"),
                scheduled("END_VOTING_PERIOD", "", "2027-03-05T17:00:00Z"),
            ],
        ),
    ]);

    let read = plan_from_workbook(&workbook).expect("the schedule reads");
    assert!(
        !warnings_of(&read)
            .iter()
            .any(|p| p.message.contains("ENROLLMENT")),
        "{:?}",
        warnings_of(&read)
    );
    assert!(read.plan.schedule.voting_opens.is_some());
    assert!(read.plan.schedule.voting_closes.is_some());
    let carried = read
        .plan
        .platform
        .iter()
        .find(|sheet| sheet.key == "scheduledevents")
        .expect("the enrollment rows are kept with the plan");
    let kinds: Vec<_> = carried
        .rows
        .iter()
        .map(|row| {
            (
                row.text("election.external_id").unwrap_or_default(),
                row.text("event_type").unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("north", "START_ENROLLMENT_PERIOD"),
            ("", "START_ENROLLMENT_PERIOD"),
            ("", "END_ENROLLMENT_PERIOD"),
        ]
    );

    let rebuilt = to_workbook(&read.plan, &Sources::from_plan(&read.plan))
        .expect("the plan writes back");
    assert_eq!(rebuilt.rows("scheduledevents").len(), 5);
    let report = super::super::architect::validate_plan(
        &read.plan,
        &Sources::from_plan(&read.plan),
    );
    assert!(
        !report.errors().any(|p| p.message.contains("ENROLLMENT")
            || p.message.contains("overlapping")),
        "{report}"
    );
}

/// The rows the plan carries for enrollment are checked as the other carried
/// rows are, and an election's END_ENROLLMENT_PERIOD is refused: the platform
/// closes enrollment for the whole event.
#[test]
fn an_imported_enrollment_schedule_refuses_what_it_cannot_mean() {
    use serde_json::json;
    let scheduled = |kind, election, at| {
        vec![
            ("election.external_id", json!(election)),
            ("event_type", json!(kind)),
            ("scheduled_datetime", json!(at)),
        ]
    };
    let workbook = |rows| {
        minimal(vec![
            sheet_of(
                "Elections",
                vec![
                    vec![("external_id", json!("north"))],
                    vec![("external_id", json!("south"))],
                ],
            ),
            sheet_of("ScheduledEvents", rows),
        ])
    };
    let opens =
        scheduled("START_ENROLLMENT_PERIOD", "north", "2027-01-10T09:00:00Z");
    let opens_everywhere =
        scheduled("START_ENROLLMENT_PERIOD", "", "2027-01-12T09:00:00Z");
    let closes = scheduled("END_ENROLLMENT_PERIOD", "", "2027-02-01T17:00:00Z");

    let per_election_close = errors_of(&workbook(vec![
        opens.clone(),
        scheduled("END_ENROLLMENT_PERIOD", "north", "2027-02-01T17:00:00Z"),
    ]));
    let refusal = per_election_close
        .iter()
        .find(|p| p.message.contains("event-wide"))
        .unwrap_or_else(|| panic!("{per_election_close:?}"));
    assert!(
        refusal.message.contains("END_ENROLLMENT_PERIOD"),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.at.as_ref().unwrap().column.as_deref(),
        Some("election.external_id")
    );

    for (rows, needle) in [
        (
            vec![scheduled(
                "START_ENROLLMENT_PERIOD",
                "west",
                "2027-01-10T09:00:00Z",
            )],
            "names no election",
        ),
        (
            vec![opens.clone(), opens.clone()],
            "already scheduled for 'north'",
        ),
        (
            vec![closes.clone(), closes.clone()],
            "already scheduled for the whole event",
        ),
        (
            vec![scheduled(
                "START_ENROLLMENT_PERIOD",
                "north",
                "2027-01-10T09:00",
            )],
            "RFC3339",
        ),
        (
            vec![scheduled("END_ENROLLMENT_PERIOD", "", "2027-02-01T17:00")],
            "RFC3339",
        ),
        (
            vec![
                opens.clone(),
                scheduled("END_ENROLLMENT_PERIOD", "", "2027-01-10T09:00:00Z"),
            ],
            "must close after it opens for 'north'",
        ),
        (
            vec![
                opens.clone(),
                opens_everywhere.clone(),
                scheduled("END_ENROLLMENT_PERIOD", "", "2027-01-11T09:00:00Z"),
            ],
            "must close after it opens",
        ),
    ] {
        let refused = errors_of(&workbook(rows));
        assert!(
            refused.iter().any(|p| p.message.contains(needle)),
            "{needle}: {refused:?}"
        );
    }

    // Enrollment may open and never close (meta#15588): no warning on
    // opening the workbook, no error when the plan is validated for a build.
    for rows in [vec![opens.clone()], vec![opens_everywhere.clone()]] {
        let read = plan_from_workbook(&workbook(rows))
            .expect("a workbook without the close opens");
        assert!(
            !warnings_of(&read)
                .iter()
                .any(|p| p.message.contains("ENROLLMENT")),
            "{:?}",
            warnings_of(&read)
        );
        let report = super::super::architect::validate_plan(
            &read.plan,
            &Sources::from_plan(&read.plan),
        );
        assert!(
            !report.errors().any(|p| p.message.contains("ENROLLMENT")
                || p.message.contains("enrollment")),
            "{report}"
        );
    }

    // The close may come after voting closes (meta#15588).
    let late = plan_from_workbook(&workbook(vec![
        opens,
        opens_everywhere,
        scheduled("START_VOTING_PERIOD", "north", "2027-01-20T09:00:00Z"),
        scheduled("END_VOTING_PERIOD", "north", "2027-01-25T09:00:00Z"),
        scheduled("END_ENROLLMENT_PERIOD", "", "2027-03-01T17:00:00Z"),
    ]))
    .expect("enrollment that closes after voting reads");
    assert!(!warnings_of(&late)
        .iter()
        .any(|p| p.message.contains("nrollment")));
    let report = super::super::architect::validate_plan(
        &late.plan,
        &Sources::from_plan(&late.plan),
    );
    assert!(
        !report.errors().any(|p| p.message.contains("nrollment")
            || p.message.contains("ENROLLMENT")),
        "{report}"
    );
}

#[test]
fn a_ceremony_sheet_reads_its_keys_and_refuses_what_it_cannot_mean() {
    use serde_json::json;
    let pair =
        |key: &str, value: Value| vec![("key", json!(key)), ("value", value)];

    let refused = errors_of(&minimal(vec![sheet_of(
        "Ceremony",
        vec![
            pair("threshold", json!("several")),
            pair("policy", json!("whenever")),
        ],
    )]));
    assert!(refused
        .iter()
        .any(|problem| problem.message.contains("'several' is not a number")));
    assert!(refused
        .iter()
        .any(|problem| problem.message.contains("'whenever' is not a way")));
    assert!(refused.iter().all(|problem| problem
        .at
        .as_ref()
        .unwrap()
        .column
        .as_deref()
        == Some("value")));

    let read = plan_from_workbook(&minimal(vec![
        sheet_of(
            "ScheduledEvents",
            vec![vec![
                ("event_type", json!("START_VOTING_PERIOD")),
                ("scheduled_datetime", json!("2027-03-01T09:00:00-08:00")),
            ]],
        ),
        sheet_of(
            "Ceremony",
            vec![
                pair("threshold", json!(2)),
                pair("policy", json!("manual-ceremonies")),
                pair("key_ceremony", json!("2027-02-25T10:00")),
                pair("key_ceremony.zone", json!("America/Los_Angeles")),
                pair("key_ceremony.offset_minutes", json!(-480)),
                pair("tally_ceremony", json!("2027-03-06T10:00")),
                pair("tally_ceremony.offset_minutes", json!("soon")),
                pair("voting_opens.zone", json!("America/Los_Angeles")),
                // A zone for a window that was never set patches nothing.
                pair("voting_closes.zone", json!("America/Los_Angeles")),
                // A blank key is not a key.
                vec![("value", json!("orphan"))],
            ],
        ),
    ]))
    .expect("all of that reads");

    assert_eq!(read.plan.trustee_threshold, 2);
    assert_eq!(
        read.plan.ceremony_policy,
        CeremoniesPolicy::MANUAL_CEREMONIES
    );
    let key = read.plan.schedule.key_ceremony.as_ref().expect("key");
    assert_eq!(key.zone, "America/Los_Angeles");
    assert_eq!(key.offset_minutes, -480);
    let tally = read.plan.schedule.tally_ceremony.as_ref().expect("tally");
    assert_eq!(tally.zone, "");
    assert_eq!(tally.offset_minutes, 0, "an unreadable offset is UTC");
    assert_eq!(
        read.plan.schedule.voting_opens.as_ref().unwrap().zone,
        "America/Los_Angeles"
    );
    assert!(read.plan.schedule.voting_closes.is_none());

    let automated = plan_from_workbook(&minimal(vec![sheet_of(
        "Ceremony",
        vec![pair("policy", json!("automated-ceremonies"))],
    )]))
    .expect("reads");
    assert_eq!(
        automated.plan.ceremony_policy,
        CeremoniesPolicy::AUTOMATED_CEREMONIES
    );
}

#[test]
fn a_message_of_an_unknown_kind_is_refused_and_an_unreadable_schedule_dropped()
{
    use serde_json::json;
    let refused = errors_of(&minimal(vec![sheet_of(
        "Messages",
        vec![vec![("kind", json!("carrier-pigeon"))]],
    )]));
    assert_eq!(refused.len(), 1);
    assert!(refused[0].message.contains("carrier-pigeon"));
    assert_eq!(
        refused[0].at.as_ref().unwrap().column.as_deref(),
        Some("kind")
    );

    let read = plan_from_workbook(&minimal(vec![sheet_of(
        "Messages",
        vec![
            vec![
                ("kind", json!("invitation-to-vote")),
                ("schedule", json!("every so often")),
                ("presentation.i18n.en.subject", json!("Vote")),
            ],
            vec![("kind", json!("get-out-the-vote"))],
        ],
    )]))
    .expect("a warning only");
    assert_eq!(read.plan.messages.len(), 2);
    assert_eq!(read.plan.messages[0].kind, MessageKind::InvitationToVote);
    assert_eq!(read.plan.messages[0].schedule, MessageSchedule::default());
    assert_eq!(
        read.plan.messages[0]
            .subject
            .by_language
            .get("en")
            .map(String::as_str),
        Some("Vote")
    );
    assert_eq!(read.plan.messages[1].kind, MessageKind::GetOutTheVote);
    let warnings = warnings_of(&read);
    assert_eq!(warnings.len(), 1);
    assert_eq!(
        warnings[0].at.as_ref().unwrap().column.as_deref(),
        Some("schedule")
    );
}

#[test]
fn the_plan_only_sheets_are_read_from_a_bare_workbook() {
    use serde_json::json;
    let read = plan_from_workbook(&minimal(vec![
        sheet_of(
            "Contacts",
            vec![vec![
                ("name", json!("Dana")),
                ("role", json!("Officer")),
                ("email", json!("dana@example.org")),
            ]],
        ),
        sheet_of(
            "Trustees",
            vec![vec![
                ("name", json!("Ada")),
                ("email", json!("ada@example.org")),
            ]],
        ),
        sheet_of("Notes", vec![vec![("notes", json!("Book the hall."))]]),
    ]))
    .expect("reads");
    assert_eq!(read.plan.contacts[0].role, "Officer");
    assert_eq!(read.plan.trustees[0].email, "ada@example.org");
    assert_eq!(read.plan.notes, "Book the hall.");
    assert!(read.sources.census.is_none(), "no Voters sheet, no census");
}

#[test]
fn reports_rows_the_plan_can_hold_become_its_reports_and_the_rest_are_carried()
{
    use serde_json::json;
    let read = plan_from_workbook(&minimal(vec![sheet_of(
        "Reports",
        vec![
            vec![
                ("report_type", json!("ELECTORAL_RESULTS")),
                ("election.external_id", json!("officers")),
                ("template.alias", json!(" comelec-er ")),
                ("copies", json!(7)),
                ("output_formats", json!("PDF | xml")),
            ],
            vec![("report_type", json!("ACTIVITY_LOGS"))],
            // A column the plan's reports have no field for.
            vec![
                ("report_type", json!("ACTIVITY_LOGS")),
                ("encryption_policy", json!("unencrypted")),
            ],
            // A type the plan doesn't know, and no type at all.
            vec![("report_type", json!("tally"))],
            vec![("copies", json!(2))],
            vec![("report_type", json!(true))],
            vec![
                ("report_type", json!("ACTIVITY_LOGS")),
                ("copies", json!("many")),
            ],
            vec![
                ("report_type", json!("ACTIVITY_LOGS")),
                ("copies", json!(0)),
            ],
            vec![
                ("report_type", json!("ACTIVITY_LOGS")),
                ("output_formats", json!("pdf | papyrus")),
            ],
        ],
    )]))
    .expect("reads");

    assert_eq!(
        read.plan.reports,
        vec![
            PlannedReport {
                report_type: ReportType::ELECTORAL_RESULTS,
                election: Some("officers".to_string()),
                formats: vec![ReportFormat::Pdf, ReportFormat::Xml],
                copies: 7,
                template: Some("comelec-er".to_string()),
            },
            PlannedReport {
                report_type: ReportType::ACTIVITY_LOGS,
                election: None,
                formats: Vec::new(),
                copies: 1,
                template: None,
            },
        ]
    );
    assert_eq!(read.plan.platform.len(), 1);
    let carried: Vec<usize> = read.plan.platform[0]
        .rows
        .iter()
        .map(|row| row.number)
        .collect();
    assert_eq!(carried, vec![4, 5, 6, 7, 8, 9, 10]);
}

#[test]
fn a_reports_sheet_the_plan_holds_whole_is_not_carried_as_well() {
    use serde_json::json;
    let read = plan_from_workbook(&minimal(vec![sheet_of(
        "Reports",
        vec![vec![("report_type", json!("ACTIVITY_LOGS"))]],
    )]))
    .expect("reads");
    assert_eq!(read.plan.reports.len(), 1);
    assert!(read.plan.platform.is_empty());
}

/// Cells a converted event brings that the plan cannot take as they are: each
/// is reported or left out, and nothing else is lost with it.
#[test]
fn cells_the_plan_cannot_take_are_reported_or_left_out() {
    use serde_json::json;
    let mut sheets = workbook_of(&sound()).unwrap().sheets().to_vec();
    let set = |row: &mut Row, column: &str, value: Value| {
        row.cells.retain(|(c, _)| c != column);
        row.cells.push((column.to_string(), value));
    };
    for sheet in &mut sheets {
        let Some(row) = sheet.rows.first_mut() else {
            continue;
        };
        match sheet.key.as_str() {
            "electionevent" => {
                set(row, "presentation.ceremonies_policy", json!("by-lot"));
                set(
                    row,
                    "presentation.i18n.en",
                    json!({"name": " ", "greeting": "Welcome", "count": 3}),
                );
                set(row, "annotations", json!({"source:rows": 12}));
                set(row, "presentation.unused", Value::Null);
            }
            "contests" => {
                set(row, "presentation.over_vote_policy", json!("sometimes"))
            }
            _ => {}
        }
    }
    let read = plan_from_workbook(&Workbook::new(sheets).unwrap()).unwrap();

    let warned = |column: &str| {
        warnings_of(&read)
            .iter()
            .any(|problem| problem.path.contains(column))
    };
    assert!(warned("presentation.ceremonies_policy"));
    assert!(warned("presentation.over_vote_policy"));
    assert_eq!(
        read.plan.ceremony_policy,
        crate::types::ceremonies::CeremoniesPolicy::default()
    );
    // Only the portal's own strings are portal texts; a blank name in the
    // object leaves the name column's.
    assert_eq!(
        read.plan.i18n.get("en"),
        Some(&BTreeMap::from([(
            "greeting".to_string(),
            "Welcome".to_string()
        )]))
    );
    assert_eq!(read.plan.name, sound().name);
    assert_eq!(
        read.plan.annotations.get("source:rows").map(String::as_str),
        Some("12")
    );
    assert!(!read.plan.columns.contains_key("presentation.unused"));
}

/// A carried column fills the writer's blank cell and never overwrites one
/// the plan wrote.
#[test]
fn a_carried_column_fills_a_blank_cell_and_leaves_a_written_one() {
    use serde_json::json;
    let mut plan = sound();
    plan.css = String::new();
    plan.elections_order = "alphabetical".to_string();
    plan.columns = BTreeMap::from([
        ("presentation.css".to_string(), json!("body {}")),
        ("presentation.elections_order".to_string(), json!("custom")),
    ]);
    let workbook = to_workbook(&plan, &Sources::default()).unwrap();
    let event = &workbook.rows("electionevent")[0];
    assert_eq!(event.get("presentation.css"), Some(&json!("body {}")));
    assert_eq!(
        event.get("presentation.elections_order"),
        Some(&json!("alphabetical"))
    );
}

// -- an event presentation kept in one cell (meta#15584, meta#15585) -----------

/// The demo workbook's event row: its presentation as one JSON object, the way
/// `ElectionEvent!B2:L2` holds it, rather than one column per setting.
fn presentation_in_one_cell() -> Value {
    serde_json::json!({
        "css": ".candidate { border-color: #0f054c; }",
        "logo_url": "data:image/svg+xml;base64,PHN2Zy8+",
        "otp": "disabled",
        "i18n": {
            "en": {
                "name": "OVCS POSTQUAL - Offline",
                "description": null,
                "votingPortal:breadcrumbSteps.electionList": "Ballot List"
            },
            "tl": {"name": "OVCS POSTQUAL"}
        },
        "language_conf": {
            "default_language_code": "tl",
            "enabled_language_codes": ["en", "tl"],
            "language_detection_policy": "browser-detect"
        },
        "materials": {"policy": "off", "activated": false},
        "show_user_profile": false,
        "skip_election_list": true,
        "show_cast_vote_logs": "show-logs-tab",
        "timezones": {"primary": "Asia/Manila", "configured": ["UTC", "Asia/Manila"]}
    })
}

fn event_with(presentation: Value) -> Sheet {
    sheet_of(
        "ElectionEvent",
        vec![vec![
            ("external_id", serde_json::json!("ev")),
            ("presentation", presentation),
            ("voting_channels.online", serde_json::json!(true)),
        ]],
    )
}

fn parameters_of(rows: &[(&str, Value)]) -> Sheet {
    let mut sheet = sheet_of(
        "Parameters",
        rows.iter()
            .map(|(key, value)| {
                vec![
                    ("type", serde_json::json!("event")),
                    ("key", serde_json::json!(key)),
                    ("value", value.clone()),
                ]
            })
            .collect(),
    );
    sheet.headers = ["type", "key", "value"].map(str::to_string).to_vec();
    sheet
}

#[test]
fn an_event_presentation_in_one_cell_opens_as_the_plans_own_fields() {
    let workbook = minimal(vec![event_with(presentation_in_one_cell())]);
    let plan = plan_from_workbook(&workbook).unwrap().plan;

    assert_eq!(plan.languages, vec!["en".to_string(), "tl".to_string()]);
    assert_eq!(plan.default_language.as_deref(), Some("tl"));
    assert_eq!(
        plan.language_detection_policy.as_deref(),
        Some("browser-detect")
    );
    assert_eq!(plan.css, ".candidate { border-color: #0f054c; }");
    assert_eq!(
        plan.logo_url.as_deref(),
        Some("data:image/svg+xml;base64,PHN2Zy8+")
    );
    assert_eq!(plan.name.get("en"), Some("OVCS POSTQUAL - Offline"));
    assert_eq!(plan.name.get("tl"), Some("OVCS POSTQUAL"));
    assert_eq!(
        plan.i18n["en"]["votingPortal:breadcrumbSteps.electionList"],
        "Ballot List"
    );
    assert_eq!(plan.skip_election_list, Some(true));
    assert_eq!(plan.show_user_profile, Some(false));
    assert_eq!(plan.materials_activated, Some(false));
    assert_eq!(plan.show_cast_vote_logs, "show-logs-tab");

    // What the plan has no field for is carried column by column, and the
    // object itself is not carried over the wizard's edits.
    assert!(!plan.columns.contains_key("presentation"));
    assert_eq!(
        plan.columns.get("presentation.otp"),
        Some(&serde_json::json!("disabled"))
    );
    assert_eq!(
        plan.columns.get("presentation.timezones.configured"),
        Some(&serde_json::json!(["UTC", "Asia/Manila"]))
    );

    // The Election Event screen's "No languages" safety-net warning is gone.
    let report = crate::election_config::architect::validate_plan(
        &plan,
        &Sources::default(),
    );
    assert!(
        report
            .problems
            .iter()
            .all(|problem| problem.id.as_deref() != Some("languages.none")),
        "{:?}",
        report.problems
    );
}

#[test]
fn a_column_of_its_own_wins_over_the_presentation_cell() {
    let mut event = event_with(presentation_in_one_cell());
    event.rows[0]
        .cells
        .push(("presentation.css".to_string(), serde_json::json!("b {}")));
    let plan = plan_from_workbook(&minimal(vec![event])).unwrap().plan;
    assert_eq!(plan.css, "b {}");
    assert_eq!(plan.languages, vec!["en".to_string(), "tl".to_string()]);
}

/// Parameters row 7 (`election_event.presentation`) replaces the event's whole
/// presentation in the build (meta#15573), so it is what the wizard shows, and
/// it is not carried to replace the wizard's edits when the package is built.
#[test]
fn the_parameters_presentation_replaces_the_rows_and_is_not_carried() {
    let mut stale = presentation_in_one_cell();
    stale["css"] = serde_json::json!("old {}");
    stale["language_conf"]["enabled_language_codes"] =
        serde_json::json!(["en"]);
    let mut event = event_with(stale);
    event.rows[0].cells.push((
        "presentation.elections_order".to_string(),
        serde_json::json!("alphabetical"),
    ));
    let workbook = minimal(vec![
        event,
        parameters_of(&[
            ("tenant_id", serde_json::json!("t")),
            ("election_event.presentation", presentation_in_one_cell()),
            (
                "election_event.presentation.show_user_profile",
                serde_json::json!(true),
            ),
        ]),
    ]);
    let plan = plan_from_workbook(&workbook).unwrap().plan;

    assert_eq!(plan.css, ".candidate { border-color: #0f054c; }");
    assert_eq!(plan.languages, vec!["en".to_string(), "tl".to_string()]);
    assert_eq!(plan.show_user_profile, Some(true));
    // Replaced whole, as the build does: the row's own column is gone too.
    assert_eq!(plan.elections_order, "");

    let parameters = plan
        .platform
        .iter()
        .find(|sheet| sheet.key == "parameters")
        .expect("the other parameters are carried");
    let keys: Vec<&str> = parameters
        .rows
        .iter()
        .filter_map(|row| row.text("key"))
        .collect();
    assert_eq!(keys, vec!["tenant_id"]);

    // And the plan writes its presentation back to the event row.
    let again = workbook_of(&plan).unwrap();
    let event = &again.rows("electionevent")[0];
    assert_eq!(
        event.get("presentation.css"),
        Some(&serde_json::json!(".candidate { border-color: #0f054c; }"))
    );
    assert_eq!(
        event.get("presentation.otp"),
        Some(&serde_json::json!("disabled"))
    );
    let reopened = plan_from_workbook(&again).unwrap().plan;
    assert_eq!(reopened.languages, plan.languages);
    assert_eq!(reopened.default_language, plan.default_language);
    assert_eq!(reopened.css, plan.css);
    assert_eq!(reopened.logo_url, plan.logo_url);
    assert_eq!(reopened.i18n, plan.i18n);
}

/// The sign-in page's wording and CSS, which the writer keeps as Parameters
/// rows, open in the wizard's Login Page tabs and are written back once.
#[test]
fn the_sign_in_pages_wording_and_css_open_in_the_plan() {
    let escaped =
        "html.login-pf '{' color: red; '}'\na::after '{' content: ''x''; '}'";
    let workbook = minimal(vec![
        event_with(presentation_in_one_cell()),
        parameters_of(&[
            (
                "keycloak_event_realm.localizationTexts.en.loginCustomCss",
                serde_json::json!(escaped),
            ),
            (
                "keycloak_event_realm.localizationTexts.tl.loginCustomCss",
                serde_json::json!(escaped),
            ),
            (
                "keycloak_event_realm.localizationTexts.en.messagePendingSms",
                serde_json::json!("Hello! {0}"),
            ),
            (
                "keycloak_event_realm.ssoSessionIdleTimeout",
                serde_json::json!(900),
            ),
        ]),
    ]);
    let plan = plan_from_workbook(&workbook).unwrap().plan;
    let css = "html.login-pf { color: red; }\na::after { content: 'x'; }";
    assert_eq!(plan.keycloak_messages["en"]["loginCustomCss"], css);
    assert_eq!(plan.keycloak_messages["tl"]["loginCustomCss"], css);
    // Wording is not escaped, so `{0}` stays a placeholder.
    assert_eq!(
        plan.keycloak_messages["en"]["messagePendingSms"],
        "Hello! {0}"
    );

    let again = workbook_of(&plan).unwrap();
    let rows: Vec<(String, Value)> = again
        .rows("parameters")
        .iter()
        .filter_map(|row| {
            Some((row.text("key")?.to_string(), row.get("value")?.clone()))
        })
        .collect();
    let written = |key: &str| -> Vec<&Value> {
        rows.iter()
            .filter(|(each, _)| each == key)
            .map(|(_, value)| value)
            .collect()
    };
    assert_eq!(
        written("keycloak_event_realm.localizationTexts.en.loginCustomCss"),
        vec![&serde_json::json!(escaped)]
    );
    assert_eq!(
        written("keycloak_event_realm.localizationTexts.en.messagePendingSms"),
        vec![&serde_json::json!("Hello! {0}")]
    );
    assert_eq!(
        written("keycloak_event_realm.ssoSessionIdleTimeout").len(),
        1
    );
}

/// The release workbook itself, when a path to its `.xlsx` export is given:
/// `ELECTION_WORKBOOK=…/sequent-demo-v11.0.0-rc.48.xlsx cargo test … -- --ignored`.
///
/// Only its ElectionEvent and Parameters tabs, which are the event's own
/// settings; the rest of a companion workbook needs its SQL dump to read.
#[test]
#[ignore = "needs a release workbook on disk"]
fn the_release_workbooks_event_settings_open_in_the_wizard() {
    let Ok(path) = std::env::var("ELECTION_WORKBOOK") else {
        return;
    };
    let bytes = std::fs::read(path).unwrap();
    let workbook = crate::election_config::xlsx::read_xlsx(&bytes).unwrap();
    let mut event = workbook.sheet("electionevent").unwrap().clone();
    event.rows.truncate(1);
    event.rows[0]
        .cells
        .push(("external_id".to_string(), serde_json::json!("release")));
    // Less the tenant package and messaging rows, which the historical
    // conversion reads with the rest of the delivery and are not about the
    // event's presentation.
    let mut parameters = workbook.sheet("parameters").unwrap().clone();
    parameters.rows.retain(|row| {
        !matches!(row.text("key"), Some("tenant_package" | "messaging_config"))
    });
    let read = plan_from_workbook(&minimal(vec![event, parameters])).unwrap();
    let plan = read.plan;
    println!(
        "languages={:?} default={:?} detection={:?} css={} logo={} \
         i18n={:?} skip_election_list={:?} show_user_profile={:?} \
         show_cast_vote_logs={:?} materials_activated={:?} login={:?}",
        plan.languages,
        plan.default_language,
        plan.language_detection_policy,
        plan.css.len(),
        plan.logo_url.as_ref().map_or(0, String::len),
        plan.i18n
            .iter()
            .map(|(language, texts)| (language, texts.len()))
            .collect::<Vec<_>>(),
        plan.skip_election_list,
        plan.show_user_profile,
        plan.show_cast_vote_logs,
        plan.materials_activated,
        plan.keycloak_messages
            .iter()
            .map(|(language, texts)| {
                (
                    language,
                    texts.len(),
                    texts.get("loginCustomCss").map_or(0, String::len),
                )
            })
            .collect::<Vec<_>>(),
    );
    assert_eq!(plan.languages, vec!["en".to_string(), "tl".to_string()]);
    assert!(plan.default_language.is_some());
    assert!(!plan.css.is_empty());
    assert!(plan.logo_url.is_some());
    let report = crate::election_config::architect::validate_plan(
        &plan,
        &Sources::default(),
    );
    assert!(report
        .problems
        .iter()
        .all(|problem| problem.id.as_deref() != Some("languages.none")));
}

/// The tenant's message templates leave as the MessageTemplates tab and come
/// back the same, per channel and language (meta#15596).
#[test]
fn message_templates_survive_the_workbook() {
    use crate::election_config::message_templates::PlannedTemplate;
    let mut plan = sound();
    let both = |en: &str, tl: &str| {
        let mut translated =
            crate::election_config::architect::Translated::new(en);
        translated.by_language.insert("tl".into(), tl.into());
        translated
    };
    plan.message_templates = vec![PlannedTemplate {
        alias: "otp".into(),
        name: "One-time code".into(),
        template_type: "OTP".into(),
        subject: both("Your OTP", "Ang iyong OTP"),
        body: both("Your OTP is {{code}}", "Ang iyong OTP ay {{code}}"),
        html: crate::election_config::architect::Translated::new(
            "<p>{{code}}</p>",
        ),
        sms: both("OTP {{code}}", "OTP mo {{code}}"),
    }];
    let workbook = workbook_of(&plan).expect("the plan writes");
    assert_eq!(
        workbook
            .rows(crate::election_config::sheet::SHEET_MESSAGE_TEMPLATES)
            .len(),
        4
    );
    assert_eq!(read(&plan).message_templates, plan.message_templates);
}

/// The lockdown period's start and end are kept with the plan, for the whole
/// event only, and must end after they start (TOR 2.5.4.7.1).
#[test]
fn an_imported_lockdown_schedule_is_kept_for_the_whole_event() {
    use serde_json::json;
    let scheduled = |kind, election, at| {
        vec![
            ("election.external_id", json!(election)),
            ("event_type", json!(kind)),
            ("scheduled_datetime", json!(at)),
        ]
    };
    let workbook = |rows| {
        minimal(vec![
            sheet_of("Elections", vec![vec![("external_id", json!("north"))]]),
            sheet_of("ScheduledEvents", rows),
        ])
    };
    let starts =
        scheduled("START_LOCKDOWN_PERIOD", "", "2028-04-01T12:00:00+08:00");
    let ends =
        scheduled("END_LOCKDOWN_PERIOD", "", "2028-04-10T08:00:00+08:00");

    let read =
        plan_from_workbook(&workbook(vec![starts.clone(), ends.clone()]))
            .expect("the lockdown schedule reads");
    assert!(
        !warnings_of(&read)
            .iter()
            .any(|p| p.message.contains("LOCKDOWN")),
        "{:?}",
        warnings_of(&read)
    );
    let carried = read
        .plan
        .platform
        .iter()
        .find(|sheet| sheet.key == "scheduledevents")
        .expect("the lockdown rows are kept with the plan");
    let kinds: Vec<_> = carried
        .rows
        .iter()
        .map(|row| row.text("event_type").unwrap_or_default())
        .collect();
    assert_eq!(kinds, ["START_LOCKDOWN_PERIOD", "END_LOCKDOWN_PERIOD"]);
    let rebuilt = to_workbook(&read.plan, &Sources::from_plan(&read.plan))
        .expect("the plan writes back");
    assert_eq!(rebuilt.rows("scheduledevents").len(), 2);
    let report = super::super::architect::validate_plan(
        &read.plan,
        &Sources::from_plan(&read.plan),
    );
    assert!(
        !report.errors().any(|p| p.message.contains("LOCKDOWN")
            || p.message.contains("lockdown")),
        "{report}"
    );

    for (rows, needle) in [
        (
            vec![scheduled(
                "START_LOCKDOWN_PERIOD",
                "north",
                "2028-04-01T12:00:00+08:00",
            )],
            "lockdown is event-wide",
        ),
        (
            vec![
                starts.clone(),
                scheduled(
                    "END_LOCKDOWN_PERIOD",
                    "",
                    "2028-04-01T12:00:00+08:00",
                ),
            ],
            "lockdown must end after it starts",
        ),
        (
            vec![starts.clone(), starts.clone()],
            "already scheduled for the whole event",
        ),
    ] {
        let refused = errors_of(&workbook(rows));
        assert!(
            refused.iter().any(|p| p.message.contains(needle)),
            "{needle}: {refused:?}"
        );
    }
}

#[test]
fn scoped_parameter_copy_survives_the_wizard_without_becoming_shared() {
    use super::super::architect::{as_written, read_plan_value, validate_plan};
    use serde_json::json;
    let key =
        "keycloak_event_realm.localizationTexts.en.scanovateTipConnection";
    let row = |key, value, target| {
        vec![
            ("type", json!("event")),
            ("key", json!(key)),
            ("value", json!(value)),
            ("election_event_type", json!(target)),
        ]
    };
    let original = minimal(vec![sheet_of(
        "Parameters",
        vec![
            row(key, "Rehearsal help", "ert"),
            row(key, "Official help", "live"),
            row("election_event.description", "Final test", "ftl"),
        ],
    )]);
    let opened = plan_from_workbook(&original).unwrap();
    assert!(!opened.plan.keycloak_messages.contains_key("en"));
    let saved = serde_json::to_value(&*as_written(&opened.plan)).unwrap();
    assert_eq!(saved["version"], 9);
    let reopened = read_plan_value(saved).unwrap();
    let workbook = to_workbook(&reopened.plan, &reopened.sources).unwrap();
    assert_eq!(workbook.rows("parameters"), original.rows("parameters"));
    assert!(validate_plan(&reopened.plan, &reopened.sources)
        .errors()
        .any(|p| p.message.contains("not enabled")));
    for rows in [
        vec![row("tenant_id", "private", "ert")],
        vec![row("election_event.description", "bad", "tfl")],
        vec![row(key, "shared", ""), row(key, "local", "ert")],
        vec![row(key, "first", "live"), row(key, "second", "LIVE")],
    ] {
        assert!(plan_from_workbook(&minimal(vec![sheet_of(
            "Parameters",
            rows
        )]))
        .is_err());
    }
}
