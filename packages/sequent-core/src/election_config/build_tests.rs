// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tests for [`super`], in their own file because there are more of them than
//! there is builder.

use super::*;
use crate::election_config::architect::PlannedVoter;
use crate::election_config::emit::JsonField;
use crate::election_config::paths::Cell;
use crate::election_config::sheet::Sheet;
use crate::election_config::sources::{RowShape, Sources, VecCensus};

fn text(value: &str) -> Cell {
    Cell::text(value)
}

/// A document that builds cleanly, for a test to break one thing about.
///
/// Deliberately minimal: one election, one contest with two candidates, two areas
/// and the ballot links between them. Everything a test needs is either here or
/// the point of the test.
fn sound() -> Workbook {
    workbook(vec![
        (
            "ElectionEvent",
            vec![
                vec![text("external_id"), text("presentation.i18n.en.name")],
                vec![text("union-2027"), text("Union Election 2027")],
            ],
        ),
        (
            "Elections",
            vec![
                vec![text("external_id"), text("presentation.i18n.en.name")],
                vec![text("statewide"), text("Statewide Officers")],
            ],
        ),
        (
            "Contests",
            vec![
                vec![
                    text("external_id"),
                    text("election.external_id"),
                    text("presentation.i18n.en.name"),
                    text("max_votes"),
                ],
                vec![
                    text("president"),
                    text("statewide"),
                    text("President"),
                    Cell::Int(1),
                ],
            ],
        ),
        (
            "Candidates",
            vec![
                vec![
                    text("external_id"),
                    text("contest.external_id"),
                    text("presentation.i18n.en.name"),
                ],
                vec![text("alice"), text("president"), text("Alice")],
                vec![text("bob"), text("president"), text("Bob")],
            ],
        ),
        (
            "Areas",
            vec![
                vec![text("external_id"), text("name")],
                vec![text("area-north"), text("North")],
                vec![text("area-south"), text("South")],
            ],
        ),
        (
            "AreaContests",
            vec![
                vec![text("area.external_id"), text("contest.external_id")],
                vec![text("area-north"), text("president")],
                vec![text("area-south"), text("president")],
            ],
        ),
    ])
}

fn workbook(sheets: Vec<(&str, Vec<Vec<Cell>>)>) -> Workbook {
    Workbook::new(
        sheets
            .into_iter()
            .map(|(name, grid)| Sheet::from_grid(name, &grid).unwrap())
            .collect(),
    )
    .unwrap()
}

/// The sound document with one sheet replaced.
fn with_sheet(name: &str, grid: Vec<Vec<Cell>>) -> Workbook {
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != name)
        .cloned()
        .collect();
    sheets.push(Sheet::from_grid(name, &grid).unwrap());
    Workbook::new(sheets).unwrap()
}

fn built(workbook: &Workbook) -> Bundle {
    let templates = TemplateSet::builtin().unwrap();
    match build(
        workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    ) {
        Ok(bundle) => bundle,
        Err(report) => panic!("expected a clean build, got:\n{report}"),
    }
}

fn refused(workbook: &Workbook) -> Report {
    let templates = TemplateSet::builtin().unwrap();
    match build(
        workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    ) {
        Ok(_) => panic!("expected a refusal"),
        Err(report) => report,
    }
}

// -- the happy path -------------------------------------------------------

#[test]
fn a_sound_document_builds() {
    let bundle = built(&sound());
    assert_eq!(bundle.event_external_id, "union-2027");
    assert_eq!(bundle.export["elections"].as_array().unwrap().len(), 1);
    assert_eq!(bundle.export["contests"].as_array().unwrap().len(), 1);
    assert_eq!(bundle.export["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(bundle.export["areas"].as_array().unwrap().len(), 2);
    assert_eq!(bundle.export["area_contests"].as_array().unwrap().len(), 2);
    assert!(!bundle.warnings.has_errors());
}

#[test]
fn what_it_builds_is_a_bundle_the_platform_accepts() {
    // The property that makes sharing this code worth anything: the document the
    // builder produces deserializes into the importer's own struct and passes the
    // importer's own validation. Two implementations that merely look similar
    // would not.
    let bundle = built(&sound());
    let schema: crate::election_config::ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone())
            .expect("the built export must deserialize into the import schema");

    let report = crate::election_config::validate(&schema);
    assert!(
        !report.has_errors(),
        "a document that builds cleanly must also validate:\n{report}"
    );
}

#[test]
fn the_same_document_builds_the_same_bytes_twice() {
    // Fixed timestamps and derived ids exist for this: a regenerated bundle must
    // diff only where the author changed something.
    let first = serde_json::to_string(&built(&sound()).export).unwrap();
    let second = serde_json::to_string(&built(&sound()).export).unwrap();
    assert_eq!(first, second);
}

#[test]
fn the_references_resolve_to_the_ids_the_entities_carry() {
    let bundle = built(&sound());
    let election_id = bundle.export["elections"][0]["id"].as_str().unwrap();
    let contest = &bundle.export["contests"][0];
    let candidate = &bundle.export["candidates"][0];

    assert_eq!(contest["election_id"].as_str().unwrap(), election_id);
    assert_eq!(
        candidate["contest_id"].as_str().unwrap(),
        contest["id"].as_str().unwrap()
    );
    assert_eq!(
        bundle.export["area_contests"][0]["contest_id"]
            .as_str()
            .unwrap(),
        contest["id"].as_str().unwrap()
    );
}

#[test]
fn every_entity_belongs_to_the_event_and_the_tenant() {
    let bundle = built(&sound());
    for key in ["elections", "contests", "candidates", "areas"] {
        for entity in bundle.export[key].as_array().unwrap() {
            assert_eq!(
                entity["election_event_id"].as_str().unwrap(),
                bundle.event_id,
                "{key}"
            );
            assert_eq!(
                entity["tenant_id"].as_str().unwrap(),
                bundle.tenant_id,
                "{key}"
            );
        }
    }
}

#[test]
fn a_column_becomes_a_nested_field() {
    // The dotted-header mapping, end to end: a new column lands in the output
    // with no code change, which is what keeps the builder client-agnostic.
    let bundle = built(&sound());
    assert_eq!(
        bundle.export["contests"][0]["presentation"]["i18n"]["en"]["name"],
        json!("President")
    );
    assert_eq!(bundle.export["contests"][0]["max_votes"], json!(1));
}

#[test]
fn a_built_event_has_capture_deterrents_unless_its_row_says_otherwise() {
    let bundle = built(&sound());
    assert_eq!(
        bundle.export["election_event"]["presentation"]
            ["screen_capture_policy"],
        json!("warn-and-mask")
    );

    let bundle = built(&with_sheet(
        "ElectionEvent",
        vec![
            vec![
                text("external_id"),
                text("presentation.i18n.en.name"),
                text("presentation.screen_capture_policy"),
            ],
            vec![
                text("union-2027"),
                text("Union Election 2027"),
                text("disabled"),
            ],
        ],
    ));
    assert_eq!(
        bundle.export["election_event"]["presentation"]
            ["screen_capture_policy"],
        json!("disabled")
    );
}

#[test]
fn an_existing_event_keeps_its_screen_capture_policy_or_its_absence() {
    let templates = TemplateSet::builtin().unwrap();
    for (named, expected) in [
        (
            json!({"screen_capture_policy": "disabled"}),
            json!("disabled"),
        ),
        (json!({"screen_capture_policy": "warn"}), json!("warn")),
        (json!({}), Value::Null),
    ] {
        let bundle = build(
            &sound(),
            &templates,
            &BuildOptions {
                base_export: Some(
                    json!({"election_event": {"presentation": named}}),
                ),
                ..BuildOptions::default()
            },
            &Sources::default(),
        )
        .unwrap();
        assert_eq!(
            event_presentation(&bundle)["screen_capture_policy"],
            expected,
            "{named}"
        );
    }

    // Written from a reopened event before its row named the policy: no
    // base export and no column, but the event it came from is named.
    let bundle = built(&with_source_event_marker(None));
    assert_eq!(
        event_presentation(&bundle)["screen_capture_policy"],
        Value::Null
    );
    let bundle = built(&with_source_event_marker(Some((
        "election_event.presentation.screen_capture_policy",
        "warn",
    ))));
    assert_eq!(
        event_presentation(&bundle)["screen_capture_policy"],
        json!("warn")
    );
}

#[test]
fn only_a_new_event_that_names_no_screen_capture_policy_gets_the_default() {
    let mut event = Map::new();
    default_screen_capture_policy(&mut event, &EventOrigin::New);
    assert_eq!(
        event["presentation"],
        json!({"screen_capture_policy": "warn-and-mask"})
    );

    for named in [json!(null), json!(""), json!("  ")] {
        let mut event = Map::from_iter([(
            "presentation".to_string(),
            json!({"screen_capture_policy": named}),
        )]);
        default_screen_capture_policy(&mut event, &EventOrigin::New);
        assert_eq!(
            event["presentation"]["screen_capture_policy"],
            json!("warn-and-mask"),
            "{named}"
        );
    }

    let mut event = Map::from_iter([(
        "presentation".to_string(),
        json!({"screen_capture_policy": "warn"}),
    )]);
    default_screen_capture_policy(&mut event, &EventOrigin::New);
    assert_eq!(
        event["presentation"]["screen_capture_policy"],
        json!("warn")
    );

    let mut event = Map::from_iter([("presentation".to_string(), json!({}))]);
    default_screen_capture_policy(&mut event, &EventOrigin::Existing(None));
    assert_eq!(event["presentation"], json!({}));

    let mut event =
        Map::from_iter([("presentation".to_string(), json!("not an object"))]);
    default_screen_capture_policy(&mut event, &EventOrigin::New);
    assert_eq!(event["presentation"], json!("not an object"));
}

#[test]
fn a_control_column_is_consumed_rather_than_merged() {
    // `election.external_id` names a reference; it must not become a field called
    // `external_id` on an object called `election`.
    let bundle = built(&sound());
    assert!(bundle.export["contests"][0].get("election").is_none());
    assert!(bundle.export["areas"][0].get("parent").is_none());
    assert!(bundle.export["area_contests"][0].get("area").is_none());
}

#[test]
fn the_reports_and_scheduled_events_the_importer_ignores_are_left_alone() {
    // Both travel in their own CSV. A populated array here is silently dropped,
    // which is how a report goes missing without an error.
    let bundle = built(&sound());
    assert_eq!(bundle.export["reports"], json!([]));
    assert_eq!(bundle.export["scheduled_events"], Value::Null);
}

// -- identity -------------------------------------------------------------

#[test]
fn an_event_with_no_external_id_stops_the_build_immediately() {
    // Every generated id is derived from it, so there is nothing to build.
    let report = refused(&with_sheet(
        "ElectionEvent",
        vec![
            vec![text("external_id"), text("presentation.i18n.en.name")],
            vec![Cell::Blank, text("Nameless")],
        ],
    ));
    assert!(has_error_saying(&report, "needs an external_id"));
}

#[test]
fn an_empty_event_sheet_says_what_it_wanted() {
    let report = refused(&with_sheet(
        "ElectionEvent",
        vec![vec![text("external_id")]],
    ));
    assert!(has_error_saying(&report, "exactly one row"));
}

#[test]
fn two_event_rows_are_refused_rather_than_the_first_one_winning() {
    // Picking one silently would import half of what someone meant.
    let report = refused(&with_sheet(
        "ElectionEvent",
        vec![
            vec![text("external_id")],
            vec![text("one")],
            vec![text("two")],
        ],
    ));
    assert!(has_error_saying(&report, "exactly one election event"));
}

#[test]
fn a_duplicated_external_id_names_the_row_that_used_it_first() {
    let report = refused(&with_sheet(
        "Elections",
        vec![
            vec![text("external_id")],
            vec![text("statewide")],
            vec![text("statewide")],
        ],
    ));
    assert!(has_error_saying(&report, "already used by row 2"));
}

#[test]
fn every_problem_is_reported_in_one_run() {
    // An author fixing a spreadsheet wants the whole list, not one round trip per
    // mistake.
    let report = refused(&with_sheet(
        "Candidates",
        vec![
            vec![text("external_id"), text("contest.external_id")],
            vec![Cell::Blank, text("president")],
            vec![text("alice"), text("no-such-contest")],
            vec![text("bob"), Cell::Blank],
        ],
    ));
    assert_eq!(report.errors().count(), 3, "{report}");
}

#[test]
fn a_problem_names_the_sheet_and_row_to_look_at() {
    let report = refused(&with_sheet(
        "Contests",
        vec![
            vec![text("external_id"), text("election.external_id")],
            vec![text("president"), text("no-such-election")],
        ],
    ));
    let problem = report.errors().next().unwrap();
    assert_eq!(
        problem.path,
        "sheet 'Contests' row 2 column 'election.external_id'"
    );
    assert_eq!(problem.code, Code::DanglingReference);
}

// -- references -----------------------------------------------------------

#[test]
fn a_contest_pointing_at_no_election_is_refused() {
    let report = refused(&with_sheet(
        "Contests",
        vec![
            vec![text("external_id"), text("election.external_id")],
            vec![text("president"), text("nowhere")],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "no election has external_id 'nowhere'"
    ));
}

#[test]
fn a_missing_reference_column_is_refused_too() {
    let report = refused(&with_sheet(
        "Contests",
        vec![vec![text("external_id")], vec![text("president")]],
    ));
    assert!(has_error_saying(
        &report,
        "'election.external_id' is required: it names the election this row \
         belongs to"
    ));
}

#[test]
fn a_numeric_id_matches_the_same_number_written_as_text() {
    // Whether a cell was formatted as a number is not something an author
    // controls per column, and an id is an id.
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "Elections" && sheet.name != "Contests")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "Elections",
            &[vec![text("external_id")], vec![Cell::Int(1001)]],
        )
        .unwrap(),
    );
    sheets.push(
        Sheet::from_grid(
            "Contests",
            &[
                vec![text("external_id"), text("election.external_id")],
                vec![text("president"), text("1001")],
            ],
        )
        .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    assert_eq!(
        bundle.export["contests"][0]["election_id"],
        bundle.export["elections"][0]["id"]
    );
}

#[test]
fn a_numeric_id_matches_in_the_areas_and_area_contests_sheets_too() {
    // The Areas and AreaContests builders read their reference cells through a
    // different accessor from the Elections one, so a numeric id registered in one
    // pass and vanished in the next — and in AreaContests two different numeric pairs
    // both keyed the duplicate check as ("", "").
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "Areas" && sheet.name != "AreaContests")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "Areas",
            &[
                vec![text("external_id"), text("name")],
                vec![Cell::Int(2001), text("North")],
                vec![Cell::Int(2002), text("South")],
            ],
        )
        .unwrap(),
    );
    sheets.push(
        Sheet::from_grid(
            "AreaContests",
            &[
                vec![text("area.external_id"), text("contest.external_id")],
                vec![Cell::Int(2001), text("president")],
                vec![Cell::Int(2002), text("president")],
            ],
        )
        .unwrap(),
    );

    let bundle = built(&Workbook::new(sheets).unwrap());
    assert_eq!(bundle.export["areas"].as_array().unwrap().len(), 2);
    // Two links, not one collapsed pair and not a spurious duplicate refusal.
    assert_eq!(bundle.export["area_contests"].as_array().unwrap().len(), 2);
}

// -- areas ----------------------------------------------------------------

#[test]
fn a_parent_may_appear_below_its_own_child() {
    // Authors do not sort their spreadsheets topologically, so ids are collected
    // in a first pass.
    let bundle = built(&with_sheet(
        "Areas",
        vec![
            vec![
                text("external_id"),
                text("name"),
                text("parent.external_id"),
            ],
            vec![text("area-north"), text("North"), text("area-state")],
            vec![text("area-south"), text("South"), text("area-state")],
            vec![text("area-state"), text("Statewide"), Cell::Blank],
        ],
    ));
    let north = &bundle.export["areas"][0];
    let state = &bundle.export["areas"][2];
    assert_eq!(north["parent_id"], state["id"]);
    assert_eq!(state["parent_id"], Value::Null);
}

#[test]
fn an_area_cannot_be_its_own_parent() {
    let report = refused(&with_sheet(
        "Areas",
        vec![
            vec![
                text("external_id"),
                text("name"),
                text("parent.external_id"),
            ],
            vec![text("area-north"), text("North"), text("area-north")],
        ],
    ));
    assert!(has_error_saying(&report, "cannot be its own parent"));
    assert_eq!(report.errors().next().unwrap().code, Code::AreaCycle);
}

#[test]
fn an_area_needs_a_name_because_the_voters_csv_resolves_by_name() {
    let report = refused(&with_sheet(
        "Areas",
        vec![
            vec![text("external_id"), text("name")],
            vec![text("area-north"), Cell::Blank],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "identifies a voter's area by name"
    ));
}

#[test]
fn two_areas_may_not_share_a_name() {
    // The voters CSV resolves an area by name, so a duplicate silently assigns
    // voters to whichever one the importer happens to find.
    let report = refused(&with_sheet(
        "Areas",
        vec![
            vec![text("external_id"), text("name")],
            vec![text("area-north"), text("North")],
            vec![text("area-south"), text("North")],
        ],
    ));
    assert!(has_error_saying(&report, "both named 'North'"));
}

// -- ballot coverage ------------------------------------------------------

#[test]
fn a_document_with_no_ballot_links_is_refused() {
    let report = refused(&with_sheet(
        "AreaContests",
        vec![vec![text("area.external_id"), text("contest.external_id")]],
    ));
    assert!(has_error_saying(&report, "no voter would see a ballot"));
}

#[test]
fn the_same_area_and_contest_may_not_be_linked_twice() {
    // Both rows would mint the same id, and one would silently overwrite the
    // other.
    let report = refused(&with_sheet(
        "AreaContests",
        vec![
            vec![text("area.external_id"), text("contest.external_id")],
            vec![text("area-north"), text("president")],
            vec![text("area-north"), text("president")],
        ],
    ));
    assert!(has_error_saying(&report, "already linked"));
}

#[test]
fn an_event_with_no_elections_contests_or_areas_says_so_about_each() {
    let mut sheets: Vec<Sheet> = vec![Sheet::from_grid(
        "ElectionEvent",
        &[vec![text("external_id")], vec![text("empty-event")]],
    )
    .unwrap()];
    for name in ["Elections", "Contests", "Areas", "AreaContests"] {
        sheets.push(
            Sheet::from_grid(name, &[vec![text("external_id")]]).unwrap(),
        );
    }
    let report = refused(&Workbook::new(sheets).unwrap());
    assert!(has_error_saying(&report, "at least one election"));
    assert!(has_error_saying(&report, "at least one contest"));
    assert!(has_error_saying(&report, "at least one area"));
}

// -- options --------------------------------------------------------------

#[test]
fn a_tenant_id_may_be_supplied() {
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            tenant_id: Some("11111111-1111-4111-8111-111111111111".to_string()),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(bundle.tenant_id, "11111111-1111-4111-8111-111111111111");
    assert_eq!(
        bundle.export["tenant_id"],
        json!("11111111-1111-4111-8111-111111111111")
    );
}

#[test]
fn a_parameter_supplies_the_tenant_id_when_no_option_does() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("tenant_id"),
                text("22222222-2222-4222-8222-222222222222"),
            ],
        ],
    ));
    assert_eq!(bundle.tenant_id, "22222222-2222-4222-8222-222222222222");
}

#[test]
fn without_one_the_tenant_id_is_derived_and_stable() {
    // Only a fallback, but it must not change between runs or every regeneration
    // is a diff.
    assert_eq!(built(&sound()).tenant_id, built(&sound()).tenant_id);
}

#[test]
fn the_slug_comes_from_the_event_or_the_caller() {
    assert_eq!(built(&sound()).slug, "union-2027");

    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            slug: Some("chosen".to_string()),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(bundle.slug, "chosen");
}

#[test]
fn a_slug_is_filesystem_safe_whatever_the_external_id_looks_like() {
    assert_eq!(
        slugify("SEIU 1000 / Leadership 2027"),
        "seiu-1000-leadership-2027"
    );
    assert_eq!(slugify("  --already--  "), "already");
    assert_eq!(slugify("!!!"), "election-event");
    assert_eq!(slugify(""), "election-event");
}

#[test]
fn a_created_at_may_be_supplied_and_reaches_every_entity() {
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            created_at: Some("2030-06-01T00:00:00.000000Z".to_string()),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(
        bundle.export["contests"][0]["created_at"],
        json!("2030-06-01T00:00:00.000000Z")
    );
}

// -- parameters -----------------------------------------------------------

#[test]
fn a_dotted_parameter_patches_the_event() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("event"),
                text("election_event.presentation.theme"),
                text("dark"),
            ],
        ],
    ));
    assert_eq!(
        bundle.export["election_event"]["presentation"]["theme"],
        json!("dark")
    );
}

#[test]
fn a_parameter_nothing_interprets_is_recorded_and_said_out_loud() {
    // Dropping it silently is how a setting goes missing on election day.
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![text("client"), text("helpdesk_phone"), text("555-0100")],
        ],
    ));
    // Namespaced the way the SEIU1000 bundle already carries them, so a
    // regenerated event does not move its annotations.
    assert_eq!(
        bundle.export["election_event"]["annotations"]
            ["janitor.param.client.helpdesk_phone"],
        json!("555-0100")
    );
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("helpdesk_phone")));
}

#[test]
fn a_parameter_with_no_value_is_ignored_with_a_warning() {
    // A placeholder an author left blank, pending something from the client.
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![text("settings"), text("saml_idp_metadata_url"), Cell::Blank],
        ],
    ));
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("has no value and is ignored")));
    assert!(bundle.export["election_event"]
        .get("annotations")
        .and_then(|annotations| annotations
            .get("janitor.param.settings.saml_idp_metadata_url"))
        .is_none());
}

#[test]
fn a_row_with_no_key_is_a_note_to_the_author_and_is_skipped() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value"), text("comment")],
            vec![
                Cell::Blank,
                Cell::Blank,
                Cell::Blank,
                text("ask the client"),
            ],
        ],
    ));
    assert!(
        !bundle
            .warnings
            .warnings()
            .any(|problem| problem.message.contains("parameter")),
        "{}",
        bundle.warnings
    );
}

// -- base export ----------------------------------------------------------

#[test]
fn a_base_export_contributes_fields_the_templates_do_not_know() {
    // What a base export is for: a newer platform version's additions arrive
    // without a template change.
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({
                "election_event": {"a_new_field": "from the base"},
                "version": "v11.0.0",
            })),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(
        bundle.export["election_event"]["a_new_field"],
        json!("from the base")
    );
    assert_eq!(bundle.export["version"], json!("v11.0.0"));
}

#[cfg(feature = "election_config_archive")]
fn built_with_base(base: Option<Value>) -> Bundle {
    let templates = TemplateSet::builtin().unwrap();
    build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: base,
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap()
}

#[cfg(feature = "election_config_archive")]
fn event_member_of(bundle: &Bundle) -> Vec<u8> {
    let layout = crate::election_config::archive::layout(bundle);
    crate::election_config::import_gate::event_member(&layout.importable)
}

/// Without a base export the bundle declares this crate's platform line, and
/// the importer's gate admits it on v11 with no version warning (and on v10
/// with the major-mismatch warning, which no longer blocks: meta#14760).
#[cfg(feature = "election_config_archive")]
#[test]
fn the_default_bundle_declares_v11_and_passes_the_v11_importer_gate() {
    let bundle = built_with_base(None);
    assert_eq!(bundle.export["version"], json!("v11.0.0"));
    crate::election_config::import_gate::assert_v11_admits_cleanly_and_v10_warns(
        &event_member_of(&bundle),
    );
}

/// A base export's string version is carried verbatim, never rewritten: the
/// Admin Portal passes the running platform's `APP_VERSION` this way, and an
/// existing v10 export keeps saying v10 — so a v11 platform imports it with a
/// major-mismatch warning instead of the label being changed to fit.
#[cfg(feature = "election_config_archive")]
#[test]
fn a_base_export_version_is_carried_verbatim() {
    use crate::election_config::import_gate::{admit, Refused, DEPLOYED_OVCS};
    for version in ["v10.0.0", "dev", "v11.0.0-rc.10", "v11.0.0-rc.0"] {
        let bundle = built_with_base(Some(json!({"version": version})));
        assert_eq!(bundle.export["version"], json!(version));
    }

    let v10 =
        event_member_of(&built_with_base(Some(json!({"version": "v10.0.0"}))));
    let admitted =
        admit(&v10, DEPLOYED_OVCS).expect("imported, with a warning");
    assert!(admitted.major_mismatch().is_some());

    // `dev` is only for a `dev` platform, on both sides of the check.
    let dev =
        event_member_of(&built_with_base(Some(json!({"version": "dev"}))));
    assert!(matches!(
        admit(&dev, DEPLOYED_OVCS),
        Err(Refused::Version(_))
    ));
    assert!(admit(&dev, "dev").is_ok());

    // What the Admin Portal's historical import passes on the deployed release.
    let running = event_member_of(&built_with_base(Some(
        json!({"version": DEPLOYED_OVCS}),
    )));
    assert!(admit(&running, DEPLOYED_OVCS).unwrap().warnings.is_empty());
}

/// A base export without a usable version contributes none: the bundle
/// declares the default rather than copying a non-string or dropping the field.
#[cfg(feature = "election_config_archive")]
#[test]
fn a_base_export_without_a_string_version_gets_the_default() {
    for base in [
        json!({}),
        json!({"version": null}),
        json!({"version": 11}),
        json!({"version": {"major": 11}}),
    ] {
        let bundle = built_with_base(Some(base.clone()));
        assert_eq!(bundle.export["version"], json!(DEFAULT_VERSION), "{base}");
        crate::election_config::import_gate::assert_v11_admits_cleanly_and_v10_warns(
            &event_member_of(&bundle),
        );
    }
}

/// A bundle with no `version` at all is the importer's historical case: it
/// reads as `9.0.0`, a different major, so a v11 platform imports it with the
/// major-mismatch warning naming 9.0.0. The gate keeps that fallback; nothing
/// here supplies a version for it.
#[cfg(feature = "election_config_archive")]
#[test]
fn a_bundle_without_a_version_reads_as_historical_and_warns_on_v11() {
    use crate::election_config::import_gate::{admit, DEPLOYED_OVCS};
    let mut export = built_with_base(None).export;
    export.as_object_mut().unwrap().remove("version");
    let member = serde_json::to_vec(&export).unwrap();
    let admitted =
        admit(&member, DEPLOYED_OVCS).expect("imported, with a warning");
    let warning = admitted
        .major_mismatch()
        .expect("the major-mismatch warning");
    assert_eq!(
        warning.details.get("found").map(String::as_str),
        Some("9.0.0")
    );
    let schema: crate::election_config::ImportElectionEventSchema =
        serde_json::from_slice(&member).unwrap();
    assert_eq!(
        schema.version,
        crate::util::version::HISTORICAL_DEFAULT_VERSION
    );
}

#[test]
fn a_base_export_never_supplies_identity() {
    // The base names its own ids, its own board and its own keys. Carrying any of
    // them over produces an event that looks configured and is not.
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({
                "election_event": {
                    "id": "99999999-9999-4999-8999-999999999999",
                    "tenant_id": "88888888-8888-4888-8888-888888888888",
                    "external_id": "someone-elses-event",
                    "bulletin_board_reference": "board-of-the-other-event",
                    "public_key": "not our key",
                    "statistics": {"votes": 4213},
                    "status": "finished",
                },
            })),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();

    let event = &bundle.export["election_event"];
    assert_eq!(event["id"].as_str().unwrap(), bundle.event_id);
    assert_eq!(event["tenant_id"].as_str().unwrap(), bundle.tenant_id);
    assert_eq!(event["external_id"], json!("union-2027"));

    // The templates declare all four with platform defaults, so what scrubbing
    // guarantees is that the base's own values are gone — a fresh board, no key,
    // and a status describing an event that has not run.
    assert_eq!(event["bulletin_board_reference"], Value::Null);
    assert_eq!(event["public_key"], Value::Null);
    assert_ne!(event["statistics"], json!({"votes": 4213}));
    assert_ne!(event["status"], json!("finished"));
    assert_eq!(event["status"]["voting_status"], json!("NOT_STARTED"));
}

#[test]
fn a_base_export_does_not_override_what_the_author_wrote() {
    // Merged under the templates, not over them.
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({
                "elections": [{"presentation": {"i18n": {"en": {"name": "Base name"}}}}],
            })),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(
        bundle.export["elections"][0]["presentation"]["i18n"]["en"]["name"],
        json!("Statewide Officers")
    );
}

#[test]
fn a_base_export_carries_its_signing_configuration_over() {
    // A client's preset travels in the base export; whatever it says is what
    // the built bundle says, so two presets build two configurations.
    let templates = TemplateSet::builtin().unwrap();
    for (rules, checks) in [
        (
            json!([{"action": "generate-election-returns", "requirement": "required",
                    "signatures": 3, "requester_signing": "allowed",
                    "expires_minutes": 120, "revision": 2}]),
            json!({"revocation_check": "check", "crl_unavailable": "refuse",
                   "registration": "on-first-use", "post_binding": "one-post",
                   "revision": 1}),
        ),
        (
            json!([{"action": "approve-voter", "requirement": "required",
                    "signatures": 1, "requester_signing": "not-allowed",
                    "expires_minutes": null, "revision": 1}]),
            json!({"revocation_check": "dont-check",
                   "crl_unavailable": "accept-unchecked",
                   "registration": "security-officer-only",
                   "post_binding": "any-post", "revision": 1}),
        ),
    ] {
        let bundle = build(
            &sound(),
            &templates,
            &BuildOptions {
                base_export: Some(json!({
                    "signing_rules": rules,
                    "signing_checks": checks,
                })),
                ..BuildOptions::default()
            },
            &Sources::default(),
        )
        .unwrap();
        assert_eq!(bundle.export["signing_rules"], rules);
        assert_eq!(bundle.export["signing_checks"], checks);
        // And the importer reads it.
        let schema: crate::election_config::schema::ImportElectionEventSchema =
            serde_json::from_value(bundle.export.clone()).unwrap();
        assert_eq!(schema.signing_rules.unwrap().len(), 1);
    }
}

#[test]
fn a_base_exports_approval_matrix_is_carried_over() {
    let templates = TemplateSet::builtin().unwrap();
    let matrix = json!({
        "compared_fields": ["firstName", "lastName", "dateOfBirth"],
        "rules": [{"when": {"differing": "none"}, "then": {"decision": "ACCEPTED"}}],
        "otherwise": {"decision": "PENDING", "reason": "NO_VOTER"},
    });

    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({"approval_matrix": matrix})),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();

    assert_eq!(bundle.export["approval_matrix"], matrix);
    let schema: crate::election_config::schema::ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    assert_eq!(schema.approval_matrix, Some(matrix));
    assert!(built(&sound()).export.get("approval_matrix").is_none());
}

#[test]
fn without_a_base_export_a_bundle_has_no_signing_configuration() {
    let export = built(&sound()).export;
    assert!(export.get("signing_rules").is_none());
    assert!(export.get("signing_checks").is_none());
}

#[test]
fn a_base_export_with_nothing_useful_in_it_changes_nothing() {
    let templates = TemplateSet::builtin().unwrap();
    let with_base = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({"elections": [], "election_event": {}})),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_string(&with_base.export).unwrap(),
        serde_json::to_string(&built(&sound()).export).unwrap()
    );
}

// -- templates ------------------------------------------------------------

#[test]
fn an_overridden_template_is_what_gets_built() {
    // The split that keeps client configuration out of the code.
    let templates = TemplateSet::with_overrides(&[(
        "area",
        r#"{"id": "{{id}}", "name": "", "description": "", "presentation": {"allow_early_voting": "early_voting_allowed"}}"#,
    )])
    .unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(
        bundle.export["areas"][0]["presentation"]["allow_early_voting"],
        json!("early_voting_allowed")
    );
    // And the row's own columns still win over the override.
    assert_eq!(bundle.export["areas"][0]["name"], json!("North"));
}

#[test]
fn a_template_that_renders_broken_json_is_reported_not_panicked() {
    let templates =
        TemplateSet::with_overrides(&[("area", "{\"oops\": }")]).unwrap();
    let report = build(
        &sound(),
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .expect_err("a broken template must refuse the build");
    assert!(has_error_saying(&report, "did not render valid JSON"));
}

// -- shape conflicts ------------------------------------------------------

#[test]
fn columns_that_disagree_about_a_shape_are_reported_against_the_cell() {
    let report = refused(&with_sheet(
        "Elections",
        vec![
            vec![
                text("external_id"),
                text("presentation"),
                text("presentation.i18n"),
            ],
            vec![text("statewide"), text("plain"), text("{}")],
        ],
    ));
    let problem = report.errors().next().unwrap();
    assert_eq!(problem.code, Code::ConflictingColumns);
    assert!(problem.path.contains("sheet 'Elections' row 2"));
}

// -- voters ---------------------------------------------------------------

/// The sound document with a Voters sheet added.
fn with_voters(grid: Vec<Vec<Cell>>) -> Workbook {
    with_sheet("Voters", grid)
}

#[test]
fn a_voter_row_becomes_a_csv_row_the_importer_understands() {
    let bundle = built(&with_voters(vec![
        vec![
            text("username"),
            text("email"),
            text("first_name"),
            text("last_name"),
            text("area.external_id"),
        ],
        vec![
            text("m-1001"),
            text("alice@example.org"),
            text("Alice"),
            text("Adams"),
            text("area-north"),
        ],
    ]));

    let voters = &bundle.voters;
    let column = |name: &str| voters.column(name).expect(name);
    let row = &voters.rows[0];

    assert_eq!(row[column("username")], "m-1001");
    assert_eq!(row[column("email")], "alice@example.org");
    // The area travels as a name, because that is what the importer resolves by.
    assert_eq!(row[column("area_name")], "North");
    assert!(!row[column("id")].is_empty());
}

#[test]
fn a_voter_with_an_address_is_treated_as_verified() {
    // An unverified address blocks delivery of the one-time code, and a census
    // address is one the client asserts is correct.
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("email"), text("area.external_id")],
        vec![text("with"), text("a@example.org"), text("area-north")],
        vec![text("without"), Cell::Blank, text("area-north")],
    ]));
    let verified = bundle.voters.column("email_verified").unwrap();
    assert_eq!(bundle.voters.rows[0][verified], "true");
    assert_eq!(bundle.voters.rows[1][verified], "false");
}

#[test]
fn a_voter_is_enabled_unless_the_source_says_otherwise() {
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("enabled"), text("area.external_id")],
        vec![text("default"), Cell::Blank, text("area-north")],
        vec![text("ticked"), text("x"), text("area-north")],
        vec![text("off"), text("no"), text("area-north")],
    ]));
    let enabled = bundle.voters.column("enabled").unwrap();
    assert_eq!(bundle.voters.rows[0][enabled], "true");
    assert_eq!(bundle.voters.rows[1][enabled], "true");
    assert_eq!(bundle.voters.rows[2][enabled], "false");
}

#[test]
fn a_voter_with_no_election_restriction_gets_no_election_ids() {
    // The area says which contests a voter sees. The elections attribute is a
    // *restriction*, so writing one where the census expressed none states
    // something the census did not — and it goes stale as soon as an election is
    // added. A blank cell and an absent column mean the same thing.
    for grid in [
        vec![
            vec![text("username"), text("area.external_id")],
            vec![text("m-1001"), text("area-north")],
        ],
        vec![
            vec![
                text("username"),
                text("authorized-election-ids"),
                text("area.external_id"),
            ],
            vec![text("m-1001"), Cell::Blank, text("area-north")],
        ],
        vec![
            vec![
                text("username"),
                text("authorized-election-ids"),
                text("area.external_id"),
            ],
            vec![text("m-1001"), text("   "), text("area-north")],
        ],
    ] {
        let bundle = built(&with_voters(grid));
        let column = bundle.voters.column("authorized-election-ids").unwrap();
        assert_eq!(bundle.voters.rows[0][column], "");
    }
}

/// meta#15784, the ERT event's shape: four Post areas, each linked to its
/// Post's election and that election's TEST twin, and two synthetic voters in
/// each that give only their area. The ERT census names each voter's area and
/// leaves `authorized-election-ids` empty, so the import stores no election
/// attribute and the area decides: both elections of the voter's Post.
#[test]
fn ert_voters_with_only_an_area_get_both_elections_of_their_post() {
    use std::collections::{BTreeMap, BTreeSet};
    const POSTS: [&str; 4] = ["bangkok", "canberra", "riyadh", "tokyo"];
    let mut elections =
        vec![vec![text("external_id"), text("presentation.i18n.en.name")]];
    let mut contests = vec![vec![
        text("external_id"),
        text("election.external_id"),
        text("presentation.i18n.en.name"),
        text("max_votes"),
    ]];
    let mut candidates = vec![vec![
        text("external_id"),
        text("contest.external_id"),
        text("presentation.i18n.en.name"),
    ]];
    let mut areas = vec![vec![text("external_id"), text("name")]];
    let mut links =
        vec![vec![text("area.external_id"), text("contest.external_id")]];
    let mut voters = vec![vec![
        text("username"),
        text("authorized-election-ids"),
        text("area.external_id"),
    ]];
    for post in POSTS {
        let area = format!("{post}-area");
        areas.push(vec![text(&area), text(&post.to_uppercase())]);
        for election in [post.to_string(), format!("{post}:test")] {
            let contest = format!("{election}:seat");
            elections.push(vec![text(&election), text(&election)]);
            contests.push(vec![
                text(&contest),
                text(&election),
                text("Seat"),
                Cell::Int(1),
            ]);
            candidates.push(vec![
                text(&format!("{election}:candidate")),
                text(&contest),
                text("Candidate"),
            ]);
            links.push(vec![text(&area), text(&contest)]);
        }
        // A blank cell and a cell of spaces: neither restricts its voter.
        voters.push(vec![
            text(&format!("ert-{post}-1")),
            Cell::Blank,
            text(&area),
        ]);
        voters.push(vec![
            text(&format!("ert-{post}-2")),
            text("  "),
            text(&area),
        ]);
    }
    let bundle = built(&workbook(vec![
        (
            "ElectionEvent",
            vec![
                vec![text("external_id"), text("presentation.i18n.en.name")],
                vec![text("ert-2027"), text("ERT 2027")],
            ],
        ),
        ("Elections", elections),
        ("Contests", contests),
        ("Candidates", candidates),
        ("Areas", areas),
        ("AreaContests", links),
        ("ErtVoters", voters),
    ]));

    let ert = bundle.ert_voters.as_ref().expect("the ERT census");
    let at = |column: &str| ert.column(column).unwrap();
    assert_eq!(ert.rows.len(), 8);
    for (n, row) in ert.rows.iter().enumerate() {
        let post = POSTS[n / 2];
        assert_eq!(row[at("username")], format!("ert-{post}-{}", n % 2 + 1));
        assert_eq!(row[at("area_name")], post.to_uppercase());
        assert_eq!(row[at("authorized-election-ids")], "", "{n}");
    }

    // What the area decides: its Post's election and that election's twin.
    let field_by_id = |key: &str, field: &str| -> BTreeMap<String, String> {
        bundle.export[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entity| {
                (
                    entity["id"].as_str().unwrap().to_string(),
                    entity[field].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let area_names = field_by_id("areas", "name");
    let contest_elections = field_by_id("contests", "election_id");
    let election_external_ids = field_by_id("elections", "external_id");
    let mut elections_of_area: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for link in bundle.export["area_contests"].as_array().unwrap() {
        let area = &area_names[link["area_id"].as_str().unwrap()];
        let contest = link["contest_id"].as_str().unwrap();
        let election = &election_external_ids[&contest_elections[contest]];
        elections_of_area
            .entry(area.as_str())
            .or_default()
            .insert(election.as_str());
    }
    for post in POSTS {
        let twin = format!("{post}:test");
        assert_eq!(
            elections_of_area[post.to_uppercase().as_str()],
            BTreeSet::from([post, twin.as_str()]),
            "{post}"
        );
    }
}

#[test]
fn a_restricted_voter_keeps_the_canonical_election_external_id() {
    let bundle = built(&with_voters(vec![
        vec![
            text("username"),
            text("authorized-election-ids"),
            text("area.external_id"),
        ],
        vec![text("m-1001"), text("statewide"), text("area-north")],
    ]));
    let column = bundle.voters.column("authorized-election-ids").unwrap();
    assert_eq!(bundle.voters.rows[0][column], "statewide");
}

#[test]
fn a_voter_naming_an_election_nobody_configured_is_refused() {
    let report = refused(&with_voters(vec![
        vec![
            text("username"),
            text("authorized-election-ids"),
            text("area.external_id"),
        ],
        vec![text("m-1001"), text("no-such-election"), text("area-north")],
    ]));
    assert!(has_error_saying(
        &report,
        "no election has external_id 'no-such-election'"
    ));
}

#[test]
fn a_voter_needs_a_username_and_an_area() {
    let report = refused(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![Cell::Blank, text("area-north")],
        vec![text("m-1002"), Cell::Blank],
        vec![text("m-1003"), text("nowhere")],
    ]));
    assert!(has_error_saying(&report, "a voter needs a username"));
    assert!(has_error_saying(&report, "a voter needs an area"));
    assert!(has_error_saying(
        &report,
        "no area has external_id 'nowhere'"
    ));
}

#[test]
fn two_voters_may_not_share_a_username() {
    let report = refused(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![text("m-1001"), text("area-north")],
        vec![text("m-1001"), text("area-south")],
    ]));
    assert!(has_error_saying(&report, "already used by row 2"));
}

#[test]
fn a_username_used_again_names_the_row_that_used_it_first_every_time() {
    let report = refused(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![text("m-1001"), text("area-north")],
        vec![text("m-1002"), text("area-south")],
        vec![text("m-1001"), text("area-south")],
        vec![text("m-1003"), text("area-north")],
        vec![text("m-1002"), text("area-north")],
        vec![text("m-1001"), text("area-north")],
    ]));
    let duplicates: Vec<&str> = report
        .errors()
        .filter(|problem| problem.code == Code::DuplicateId)
        .map(|problem| problem.message.as_str())
        .collect();
    assert_eq!(
        duplicates,
        vec![
            "username 'm-1001' is already used by row 2",
            "username 'm-1002' is already used by row 3",
            "username 'm-1001' is already used by row 2",
        ]
    );
}

#[test]
fn voters_keep_the_sheet_order_in_the_census() {
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![text("m-3"), text("area-north")],
        vec![text("m-1"), text("area-south")],
        vec![text("m-2"), text("area-north")],
    ]));
    let username = bundle.voters.column("username").expect("username");
    let usernames: Vec<&str> = bundle
        .voters
        .rows
        .iter()
        .map(|row| row[username].as_str())
        .collect();
    assert_eq!(usernames, vec!["m-3", "m-1", "m-2"]);
}

#[test]
fn an_unknown_column_is_carried_through_as_a_voter_attribute() {
    // How a client adds a reporting breakout column with no code change.
    let bundle = built(&with_voters(vec![
        vec![
            text("username"),
            text("area.external_id"),
            text("local-number"),
        ],
        vec![text("m-1001"), text("area-north"), text("1000")],
    ]));
    let column = bundle.voters.column("local-number").expect("local-number");
    assert_eq!(bundle.voters.rows[0][column], "1000");
    // And it lands after the derived columns, not among them.
    assert!(column >= VOTER_LEADING_COLUMNS.len());
}

#[test]
fn a_passthrough_column_blank_for_every_voter_is_dropped() {
    // Not cosmetic: get_copy_from_query treats the mere presence of a `password`
    // header as "hash a password for each of these voters", so a blank one would
    // give every voter an empty credential.
    let bundle = built(&with_voters(vec![
        vec![
            text("username"),
            text("area.external_id"),
            text("password"),
            text("local-number"),
        ],
        vec![
            text("m-1001"),
            text("area-north"),
            Cell::Blank,
            text("1000"),
        ],
    ]));
    assert!(bundle.voters.column("password").is_none());
    assert!(bundle.voters.column("local-number").is_some());
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("password")));
}

#[test]
fn a_derived_column_is_kept_even_when_every_voter_leaves_it_blank() {
    // The importer expects them, and an absent `email` header is not the same as
    // an empty one.
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![text("m-1001"), text("area-north")],
    ]));
    for column in VOTER_LEADING_COLUMNS {
        assert!(bundle.voters.column(column).is_some(), "{column}");
    }
}

#[test]
fn voters_with_no_way_to_receive_a_code_are_warned_about() {
    // Not an error: credentials are sometimes distributed on paper.
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("email"), text("area.external_id")],
        vec![text("reachable"), text("a@example.org"), text("area-north")],
        vec![text("not"), Cell::Blank, text("area-north")],
    ]));
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("1 of 2 voters have neither an email address")));
}

#[test]
fn a_census_with_no_contact_column_at_all_makes_every_voter_unreachable() {
    // `email` is a derived column, so it is in the table whether or not the
    // source has it — which is why there is no separate "no contact column"
    // case. Every voter simply has an empty one.
    let bundle = built(&with_voters(vec![
        vec![text("username"), text("area.external_id")],
        vec![text("m-1001"), text("area-north")],
        vec![text("m-1002"), text("area-south")],
    ]));
    assert!(bundle.voters.column("email").is_some());
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("2 of 2 voters have neither an email address")));
}

#[test]
fn a_column_name_the_importer_would_reject_is_caught_before_the_upload() {
    // Otherwise it fails mid-import with nothing naming the column.
    let report = refused(&with_voters(vec![
        vec![
            text("username"),
            text("area.external_id"),
            text("home address"),
        ],
        vec![text("m-1001"), text("area-north"), text("1 Main St")],
    ]));
    assert!(has_error_saying(
        &report,
        "the importer rejects this column name"
    ));
}

// -- scheduled events -----------------------------------------------------

fn with_schedule(grid: Vec<Vec<Cell>>) -> Workbook {
    with_sheet("ScheduledEvents", grid)
}

#[test]
fn two_rows_scheduling_one_processor_for_one_election_are_rejected() {
    // Both the uuid5 and the task id derive from the processor and the election
    // alone, so the second row would import as the first and its time would be lost.
    let report = refused(&with_schedule(vec![
        vec![
            text("event_type"),
            text("scheduled_datetime"),
            text("election.external_id"),
        ],
        vec![
            text("START_VOTING_PERIOD"),
            text("2027-03-01T16:00:00Z"),
            text("statewide"),
        ],
        vec![
            text("START_VOTING_PERIOD"),
            text("2027-03-02T16:00:00Z"),
            text("statewide"),
        ],
    ]));

    assert!(
        report
            .errors()
            .any(|problem| problem.code == Code::DuplicateId),
        "expected a duplicate identity to be reported, got:\n{report}"
    );
}

#[test]
fn a_voting_window_becomes_two_rows_of_the_scheduled_events_csv() {
    let bundle = built(&with_schedule(vec![
        vec![
            text("event_type"),
            text("scheduled_datetime"),
            text("election.external_id"),
        ],
        vec![
            text("START_VOTING_PERIOD"),
            text("2027-03-01T16:00:00Z"),
            text("statewide"),
        ],
        vec![
            text("END_VOTING_PERIOD"),
            text("2027-03-15T23:59:00Z"),
            text("statewide"),
        ],
    ]));
    assert_eq!(bundle.scheduled_events.len(), 2);

    let row = &bundle.scheduled_events.rows[0];
    assert_eq!(row.len(), 12);
    assert_eq!(row[8], JsonField::string("START_VOTING_PERIOD"));
    assert_eq!(
        row[9],
        JsonField::Value(json!({
            "cron": Value::Null,
            "scheduled_date": "2027-03-01T16:00:00Z",
        }))
    );
    // A SQL NULL, written bare rather than as a quoted JSON null.
    assert_eq!(row[4], JsonField::Null);
}

#[test]
fn the_payload_names_the_election_and_the_task_id_matches_the_platform() {
    // The platform looks its task up by this name; a different shape means a task
    // that never fires.
    let bundle = built(&with_schedule(vec![
        vec![
            text("event_type"),
            text("scheduled_datetime"),
            text("election.external_id"),
        ],
        vec![
            text("START_VOTING_PERIOD"),
            text("2027-03-01T16:00:00Z"),
            text("statewide"),
        ],
    ]));
    let election_id = bundle.export["elections"][0]["id"].as_str().unwrap();
    let row = &bundle.scheduled_events.rows[0];

    assert_eq!(
        row[10],
        JsonField::Value(json!({"election_id": election_id}))
    );
    assert_eq!(
        row[11],
        JsonField::string(format!(
            "tenant_{}_event_{}_election_{election_id}_START_VOTING_PERIOD",
            bundle.tenant_id, bundle.event_id
        ))
    );
}

#[test]
fn an_event_wide_schedule_leaves_the_election_out_of_both() {
    let bundle = built(&with_schedule(vec![
        vec![text("event_type"), text("scheduled_datetime")],
        vec![text("START_VOTING_PERIOD"), text("2027-03-01T16:00:00Z")],
    ]));
    let row = &bundle.scheduled_events.rows[0];
    assert_eq!(row[10], JsonField::Value(json!({"election_id": null})));
    assert_eq!(
        row[11],
        JsonField::string(format!(
            "tenant_{}_event_{}_START_VOTING_PERIOD",
            bundle.tenant_id, bundle.event_id
        ))
    );
}

#[test]
fn an_author_may_write_an_event_type_the_way_they_speak_it() {
    let bundle = built(&with_schedule(vec![
        vec![text("event_type"), text("scheduled_datetime")],
        vec![text("start voting period"), text("2027-03-01T16:00:00Z")],
        vec![text("end-voting-period"), text("2027-03-15T23:59:00Z")],
    ]));
    assert_eq!(
        bundle.scheduled_events.rows[0][8],
        JsonField::string("START_VOTING_PERIOD")
    );
    assert_eq!(
        bundle.scheduled_events.rows[1][8],
        JsonField::string("END_VOTING_PERIOD")
    );
}

#[test]
fn an_event_type_nothing_processes_is_refused_with_the_list() {
    let report = refused(&with_schedule(vec![
        vec![text("event_type"), text("scheduled_datetime")],
        vec![text("OPEN_THE_POLLS"), text("2027-03-01T16:00:00Z")],
    ]));
    assert!(has_error_saying(&report, "is not an event processor"));
    assert!(has_error_saying(&report, "START_VOTING_PERIOD"));
}

#[test]
fn a_scheduled_event_with_no_time_is_refused() {
    let report = refused(&with_schedule(vec![
        vec![text("event_type"), text("scheduled_datetime")],
        vec![text("START_VOTING_PERIOD"), Cell::Blank],
    ]));
    assert!(has_error_saying(&report, "needs a scheduled_datetime"));
}

#[test]
fn an_event_name_is_kept_as_an_annotation_so_the_csv_reads_like_the_source() {
    let bundle = built(&with_schedule(vec![
        vec![
            text("event_name"),
            text("event_type"),
            text("scheduled_datetime"),
        ],
        vec![
            text("Polls open"),
            text("START_VOTING_PERIOD"),
            text("2027-03-01T16:00:00Z"),
        ],
    ]));
    assert_eq!(
        bundle.scheduled_events.rows[0][7],
        JsonField::Value(json!({"janitor.event_name": "Polls open"}))
    );
}

#[test]
fn an_election_whose_window_never_opens_is_warned_about() {
    // It imports fine and then quietly never opens.
    let bundle = built(&with_schedule(vec![
        vec![
            text("event_type"),
            text("scheduled_datetime"),
            text("election.external_id"),
        ],
        vec![
            text("START_VOTING_PERIOD"),
            text("2027-03-01T16:00:00Z"),
            text("statewide"),
        ],
    ]));
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("no END_VOTING_PERIOD scheduled event")));
}

#[test]
fn an_event_wide_window_covers_every_election() {
    let bundle = built(&with_schedule(vec![
        vec![text("event_type"), text("scheduled_datetime")],
        vec![text("START_VOTING_PERIOD"), text("2027-03-01T16:00:00Z")],
        vec![text("END_VOTING_PERIOD"), text("2027-03-15T23:59:00Z")],
    ]));
    assert!(
        !bundle
            .warnings
            .warnings()
            .any(|problem| problem.message.contains("voting period will not")),
        "{}",
        bundle.warnings
    );
}

#[test]
fn a_document_with_no_schedule_at_all_says_it_will_need_hands() {
    let bundle = built(&sound());
    assert!(bundle.scheduled_events.is_empty());
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("by hand in the Admin Portal")));
}

// -- reports --------------------------------------------------------------

#[test]
fn no_reports_sheet_means_no_reports_member() {
    // Absent and empty are the same thing, and an empty CSV is not a valid one.
    assert!(built(&sound()).reports.is_none());
}

#[test]
fn a_report_row_becomes_a_positional_csv_row() {
    let bundle = built(&with_sheet(
        "Reports",
        vec![
            vec![
                text("report_type"),
                text("election.external_id"),
                text("encryption_policy"),
                text("permission_label"),
            ],
            vec![
                text("tally"),
                text("statewide"),
                text("configured_password"),
                text("statewide-officers || auditors"),
            ],
        ],
    ));
    let reports = bundle.reports.expect("a reports table");
    let row = &reports.rows[0];

    assert_eq!(row.len(), 10);
    assert_eq!(row[8], "", "no copies means the default");
    assert_eq!(row[9], "", "no formats means the type's default");
    assert_eq!(
        row[1],
        bundle.export["elections"][0]["id"].as_str().unwrap()
    );
    assert_eq!(row[2], "tally");
    // Read from the row, not from the template's default: this is the field that
    // silently became `unencrypted` once.
    assert_eq!(row[5], "configured_password");
    // Option<Vec<String>>, split on "|" by process_reports_file.
    assert_eq!(row[7], "statewide-officers|auditors");
}

#[test]
fn a_reports_copies_and_formats_travel_in_their_own_columns() {
    let bundle = built(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("copies"), text("output_formats")],
            vec![
                text("ELECTORAL_RESULTS"),
                text("7"),
                text("PDF | xml | pdf"),
            ],
        ],
    ));
    let row = &bundle.reports.expect("a reports table").rows[0];
    assert_eq!(row[8], "7");
    assert_eq!(row[9], "pdf|xml");
}

#[test]
fn a_reports_formats_may_be_written_as_a_json_list() {
    let bundle = built(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("output_formats")],
            vec![text("ELECTORAL_RESULTS"), text(r#"["xml", "PDF"]"#)],
        ],
    ));
    let row = &bundle.reports.expect("a reports table").rows[0];
    assert_eq!(row[9], "xml|pdf");
}

#[test]
fn a_report_needs_at_least_one_copy() {
    for copies in ["0", "two", "-1"] {
        let report = refused(&with_sheet(
            "Reports",
            vec![
                vec![text("report_type"), text("copies")],
                vec![text("ELECTORAL_RESULTS"), text(copies)],
            ],
        ));
        assert!(has_error_saying(
            &report,
            &format!(
                "copies must be a whole number of at least 1, not '{copies}'"
            )
        ));
    }
}

#[test]
fn a_format_the_report_type_cannot_be_generated_in_is_refused() {
    let report = refused(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("output_formats")],
            vec![text("BALLOT_RECEIPT"), text("csv")],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "a BALLOT_RECEIPT report can't be generated as csv"
    ));
}

#[test]
fn an_unknown_format_is_refused() {
    let report = refused(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("output_formats")],
            vec![text("ELECTORAL_RESULTS"), text("docx")],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "'docx' is not a report format: use pdf, csv, xml or sql"
    ));
}

#[test]
fn a_report_with_no_policy_falls_back_to_unencrypted() {
    let bundle = built(&with_sheet(
        "Reports",
        vec![vec![text("report_type")], vec![text("tally")]],
    ));
    let reports = bundle.reports.expect("a reports table");
    assert_eq!(reports.rows[0][5], "unencrypted");
}

#[test]
fn a_report_needs_a_type() {
    let report = refused(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("election.external_id")],
            vec![Cell::Blank, text("statewide")],
        ],
    ));
    assert!(has_error_saying(&report, "a report needs a report_type"));
}

#[test]
fn a_report_naming_a_template_nobody_defined_is_refused() {
    let report = refused(&with_sheet(
        "Reports",
        vec![
            vec![text("report_type"), text("template.alias")],
            vec![text("tally"), text("no-such-template")],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "no Templates row has alias 'no-such-template'"
    ));
}

#[test]
fn a_report_password_is_flagged_as_a_secret() {
    let mut sheets: Vec<Sheet> = sound().sheets().to_vec();
    sheets.push(
        Sheet::from_grid(
            "Reports",
            &[
                vec![text("report_type"), text("password")],
                vec![text("tally"), text("s3cret")],
            ],
        )
        .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("clear text")));
}

// -- admin users, permissions, templates ----------------------------------

#[test]
fn admin_users_keep_their_own_columns() {
    // Not an event-import member: the sheet is the shape, whatever it holds.
    let bundle = built(&with_sheet(
        "Admin Users",
        vec![
            vec![text("username"), text("email"), text("permission_labels")],
            vec![
                text("admin1"),
                text("admin@example.org"),
                text("statewide-officers || auditors"),
            ],
        ],
    ));
    let admins = bundle.admin_users.expect("an admin users table");
    assert_eq!(admins.columns, ["username", "email", "permission_labels"]);
    // "||" in, "|" out.
    assert_eq!(admins.rows[0][2], "statewide-officers|auditors");
}

#[test]
fn an_admin_user_needs_a_username() {
    let report = refused(&with_sheet(
        "Admin Users",
        vec![
            vec![text("username"), text("email")],
            vec![Cell::Blank, text("a@b.c")],
        ],
    ));
    assert!(has_error_saying(&report, "an admin user needs a username"));
}

#[test]
fn ordinary_build_refuses_admin_and_trustee_passwords_without_echoing_them() {
    for (sheet, identity) in [("Admin Users", "username"), ("Trustees", "name")]
    {
        let report = refused(&with_sheet(
            sheet,
            vec![
                vec![text(identity), text("Password")],
                vec![text("demo-identity"), text("synthetic-password-canary")],
            ],
        ));
        assert!(has_error_saying(&report, "explicitly enabled demo package"));
        assert!(!format!("{report:?}").contains("synthetic-password-canary"));
    }
}

#[test]
fn the_permission_matrix_is_transposed_into_the_platform_shape() {
    // A matrix is what a human can check at a glance; role,permissions is what
    // export_tenant_config.rs writes.
    let bundle = built(&with_sheet(
        "Permissions",
        vec![
            vec![text("permission"), text("admin"), text("auditor")],
            vec![text("election:read"), text("x"), text("x")],
            vec![text("election:write"), text("x"), Cell::Blank],
        ],
    ));
    let permissions = bundle.role_permissions.expect("a permissions table");
    assert_eq!(permissions.columns, ["role", "permissions"]);
    assert_eq!(
        permissions.rows,
        vec![
            vec![
                "admin".to_string(),
                "election:read|election:write".to_string()
            ],
            vec!["auditor".to_string(), "election:read".to_string()],
        ]
    );
}

#[test]
fn an_unticked_permission_is_not_granted() {
    // The Architect's Roles screen writes FALSE for a role left unticked; a
    // spreadsheet holds it as a boolean or as text.
    let bundle = built(&with_sheet(
        "Permissions",
        vec![
            vec![text("permission"), text("admin"), text("auditor")],
            vec![text("election:read"), text("x"), Cell::Bool(false)],
            vec![text("election:write"), text("x"), text("FALSE")],
            vec![text("election:delete"), text("x"), text(" false ")],
        ],
    ));
    let permissions = bundle.role_permissions.expect("a permissions table");
    assert_eq!(
        permissions.rows,
        vec![
            vec![
                "admin".to_string(),
                "election:read|election:write|election:delete".to_string()
            ],
            vec!["auditor".to_string(), String::new()],
        ]
    );
}

#[test]
fn a_no_or_a_zero_is_unticked_too() {
    let bundle = built(&with_sheet(
        "Permissions",
        vec![
            vec![text("permission"), text("admin"), text("auditor")],
            vec![text("election:read"), text("x"), text("no")],
            vec![text("election:write"), text("x"), text(" NO ")],
            vec![text("election:delete"), text("x"), text("No")],
            vec![text("tally:read"), text("x"), text("0")],
            vec![text("tally:start"), text("x"), text(" 0 ")],
            vec![text("keys:read"), text("x"), Cell::Int(0)],
            vec![text("logs:read"), text("x"), Cell::Float(0.0)],
        ],
    ));
    let permissions = bundle.role_permissions.expect("a permissions table");
    assert_eq!(
        permissions.rows,
        vec![
            vec![
                "admin".to_string(),
                "election:read|election:write|election:delete|tally:read|\
                 tally:start|keys:read|logs:read"
                    .to_string()
            ],
            vec!["auditor".to_string(), String::new()],
        ]
    );
}

#[test]
fn every_other_tick_still_grants_its_permission() {
    let bundle = built(&with_sheet(
        "Permissions",
        vec![
            vec![text("permission"), text("auditor")],
            vec![text("election:read"), text("TRUE")],
            vec![text("election:write"), Cell::Bool(true)],
            vec![text("keys:read"), text("X")],
            vec![text("tally:read"), text("yes")],
            vec![text("tally:start"), Cell::Int(1)],
            vec![text("logs:read"), text("\u{2713}")],
        ],
    ));
    let permissions = bundle.role_permissions.expect("a permissions table");
    assert_eq!(
        permissions.rows,
        vec![vec![
            "auditor".to_string(),
            "election:read|election:write|keys:read|tally:read|tally:start|\
             logs:read"
                .to_string()
        ]]
    );
}

#[test]
fn a_permission_matrix_with_no_roles_says_what_it_expected() {
    let report = refused(&with_sheet(
        "Permissions",
        vec![vec![text("permission")], vec![text("election:read")]],
    ));
    assert!(has_error_saying(&report, "has no role columns"));
}

#[test]
fn a_template_becomes_a_file_beside_the_bundle() {
    // The event zip has no member for communication templates.
    let bundle = built(&with_sheet(
        "Templates",
        vec![
            vec![
                text("name"),
                text("alias"),
                text("type"),
                text("communication_method"),
                text("template.document"),
            ],
            vec![
                text("Voter Credentials"),
                text("voter_credentials"),
                text("VOTER_CREDENTIALS"),
                text("EMAIL"),
                text(r"Dear {{name}},\n\nYour code is {{code}}."),
            ],
        ],
    ));
    assert_eq!(bundle.templates.len(), 1);
    let template = &bundle.templates[0];
    assert_eq!(template.alias, "voter_credentials");
    assert_eq!(template.name, "Voter Credentials");
    assert_eq!(template.template_type.as_deref(), Some("VOTER_CREDENTIALS"));
    assert_eq!(template.communication_method.as_deref(), Some("EMAIL"));
    // The literal \n a copy-paste out of a JSON export leaves behind.
    assert_eq!(
        template.document,
        "Dear {{name}},\n\nYour code is {{code}}."
    );
    assert_eq!(template.file_name(), "voter_credentials.hbs");
}

#[test]
fn a_template_falls_back_to_its_name_when_it_has_no_alias() {
    let bundle = built(&with_sheet(
        "Templates",
        vec![
            vec![text("name"), text("template.document")],
            vec![text("Reminder"), text("hello")],
        ],
    ));
    assert_eq!(bundle.templates[0].alias, "Reminder");
    assert_eq!(bundle.templates[0].name, "Reminder");
}

#[test]
fn a_template_needs_a_name_and_a_document() {
    let report = refused(&with_sheet(
        "Templates",
        vec![
            vec![text("name"), text("alias"), text("template.document")],
            vec![Cell::Blank, Cell::Blank, text("orphan")],
            vec![text("No document"), text("nodoc"), Cell::Blank],
        ],
    ));
    assert!(has_error_saying(&report, "needs a name or an alias"));
    assert!(has_error_saying(&report, "a template needs a document"));
}

#[test]
fn two_templates_may_not_share_an_alias() {
    let report = refused(&with_sheet(
        "Templates",
        vec![
            vec![text("alias"), text("template.document")],
            vec![text("otp"), text("one")],
            vec![text("otp"), text("two")],
        ],
    ));
    assert!(has_error_saying(&report, "already used by row 2"));
}

// -- everything together --------------------------------------------------

#[test]
fn a_full_document_builds_every_member_and_still_validates() {
    // The whole surface at once, because the members share resolved ids and a
    // mistake in one shows up in another.
    let mut sheets: Vec<Sheet> = sound().sheets().to_vec();
    for (name, grid) in [
        (
            "Voters",
            vec![
                vec![
                    text("username"),
                    text("email"),
                    text("area.external_id"),
                    text("local-number"),
                ],
                vec![
                    text("m-1001"),
                    text("alice@example.org"),
                    text("area-north"),
                    text("1000"),
                ],
                vec![
                    text("m-1002"),
                    text("bob@example.org"),
                    text("area-south"),
                    text("2000"),
                ],
            ],
        ),
        (
            "ScheduledEvents",
            vec![
                vec![text("event_type"), text("scheduled_datetime")],
                vec![text("START_VOTING_PERIOD"), text("2027-03-01T16:00:00Z")],
                vec![text("END_VOTING_PERIOD"), text("2027-03-15T23:59:00Z")],
            ],
        ),
        (
            "Templates",
            vec![
                vec![text("alias"), text("template.document")],
                vec![text("tally_report"), text("Results for {{election}}")],
            ],
        ),
        (
            "Reports",
            vec![
                vec![text("report_type"), text("template.alias")],
                vec![text("tally"), text("tally_report")],
            ],
        ),
        (
            "Admin Users",
            vec![
                vec![text("username"), text("permission_labels")],
                vec![text("admin1"), text("statewide-officers")],
            ],
        ),
        (
            "Permissions",
            vec![
                vec![text("permission"), text("admin")],
                vec![text("election:read"), text("x")],
            ],
        ),
    ] {
        sheets.push(Sheet::from_grid(name, &grid).unwrap());
    }

    let bundle = built(&Workbook::new(sheets).unwrap());

    assert_eq!(bundle.voters.len(), 2);
    assert_eq!(bundle.scheduled_events.len(), 2);
    assert_eq!(bundle.reports.as_ref().map(PlainTable::len), Some(1));
    assert_eq!(bundle.admin_users.as_ref().map(PlainTable::len), Some(1));
    assert_eq!(
        bundle.role_permissions.as_ref().map(PlainTable::len),
        Some(1)
    );
    assert_eq!(bundle.templates.len(), 1);

    // And the JSON document is still one the platform accepts.
    let schema: crate::election_config::ImportElectionEventSchema =
        serde_json::from_value(bundle.export.clone()).unwrap();
    let report = crate::election_config::validate(&schema);
    assert!(!report.has_errors(), "{report}");
}

#[test]
fn the_csv_members_render_through_the_shared_writers() {
    // The tables exist to be written by emit, so the join has to hold.
    use crate::election_config::emit::{json_csv, plain_csv};

    let bundle = built(&with_voters(vec![
        vec![text("username"), text("email"), text("area.external_id")],
        vec![
            text("m-1001"),
            text("alice@example.org"),
            text("area-north"),
        ],
    ]));

    let columns: Vec<&str> =
        bundle.voters.columns.iter().map(String::as_str).collect();
    let rendered = plain_csv(&columns, &bundle.voters.rows);
    assert!(rendered.starts_with("id,email,email_verified"));
    assert!(rendered.contains("alice@example.org"));
    assert!(rendered.ends_with('\n'));

    let schedule_columns: Vec<&str> = bundle
        .scheduled_events
        .columns
        .iter()
        .map(String::as_str)
        .collect();
    let schedule = json_csv(&schedule_columns, &bundle.scheduled_events.rows);
    assert!(schedule.starts_with("id,tenant_id,election_event_id"));
}

// -- the realm ------------------------------------------------------------

/// A realm with the pieces the presets expect, small enough to read.
fn base_realm() -> Value {
    json!({
        "realm": "some-other-realm",
        "id": "99999999-9999-4999-8999-999999999999",
        "identityProviders": [{"alias": "environment-idp", "enabled": true}],
        "authenticationFlows": [{
            "alias": "browser",
            "authenticationExecutions": [
                {"authenticator": "message-otp-authenticator"},
            ],
        }, {
            "alias": "saml-first-broker-flow",
            "authenticationExecutions": [],
        }],
        "authenticatorConfig": [{"alias": "deferred", "config": {}}],
        "components": {
            "org.keycloak.userprofile.UserProfileProvider": [{
                "config": {"kc.user.profile.config": [
                    r#"{"attributes":[{"name":"username"},{"name":"dateOfBirth"}]}"#
                ]},
            }],
        },
        "clients": [{
            "clientId": "voting-portal",
            "rootUrl": "https://vote.example.org/99999999-9999-4999-8999-999999999999",
        }],
    })
}

fn with_options(workbook: &Workbook, options: BuildOptions) -> Bundle {
    let templates = TemplateSet::builtin().unwrap();
    match build(workbook, &templates, &options, &Sources::default()) {
        Ok(bundle) => bundle,
        Err(report) => panic!("expected a clean build, got:\n{report}"),
    }
}

#[test]
fn no_base_export_means_no_realm_at_all() {
    // The importer takes keycloak_event_realm wholesale, so a realm invented here
    // would replace the environment's provisioned default rather than merge into
    // it. Emitting none is the safe answer.
    let bundle = built(&sound());
    assert_eq!(bundle.export["keycloak_event_realm"], Value::Null);
}

#[test]
fn what_the_document_asked_of_the_realm_is_kept_even_with_no_realm_to_apply_it_to(
) {
    // Otherwise an auth_type or a login stylesheet is silently lost.
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("otp_email_or_sms"),
            ],
        ],
    ));
    assert_eq!(bundle.auth_preset, Some("otp_email_or_sms"));
    assert!(!bundle.realm_patch.patch.is_empty());
    assert!(bundle.realm_patch.bind_authenticator_config.is_some());
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains(
            "no base export, so nothing here configures the login page"
        )));
}

#[test]
fn the_realms_name_is_derived_from_the_tenant_and_the_event() {
    // Structural: the voting portal and the smart-link URLs derive it the same
    // way, so it is not a free choice.
    let bundle = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(
        realm["realm"],
        json!(format!(
            "tenant-{}-event-{}",
            bundle.tenant_id, bundle.event_id
        ))
    );
    assert_eq!(realm["id"], json!(bundle.event_id));
}

#[test]
fn a_stale_event_id_in_the_realms_urls_is_swapped_for_this_events() {
    // Hosts belong to the environment and stay, but the base export embeds its own
    // event id in those URLs, and import remaps every UUID it finds — so a stale
    // one would be remapped to something unrelated.
    let bundle = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({
                "keycloak_event_realm": base_realm(),
                "election_event": {"id": "99999999-9999-4999-8999-999999999999"},
            })),
            ..BuildOptions::default()
        },
    );
    let root = bundle.export["keycloak_event_realm"]["clients"][0]["rootUrl"]
        .as_str()
        .unwrap();
    assert!(root.starts_with("https://vote.example.org/"), "{root}");
    assert!(root.ends_with(&bundle.event_id), "{root}");
    assert!(!root.contains("99999999-9999-4999-8999-999999999999"));
}

#[test]
fn a_preset_adds_its_provider_without_removing_the_environments() {
    // identityProviders is referenced by alias from elsewhere in the realm;
    // replacing the list would strip what the environment configured on purpose.
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("saml_sso_idp_initiated"),
            ],
            vec![
                text("settings"),
                text("saml_idp_metadata_url"),
                text("https://idp.example.org/metadata"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );

    let providers = bundle.export["keycloak_event_realm"]["identityProviders"]
        .as_array()
        .unwrap();
    let aliases: Vec<&str> = providers
        .iter()
        .map(|provider| provider["alias"].as_str().unwrap())
        .collect();
    assert_eq!(aliases, ["environment-idp", "client-saml-idp"]);
}

#[test]
fn the_otp_preset_binds_its_config_to_the_authenticator_in_the_realm() {
    // Registering the config without binding it leaves the step unconfigured, and
    // nothing about the realm would say so.
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("otp_email_or_sms"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );

    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(
        realm["authenticationFlows"][0]["authenticationExecutions"][0]
            ["authenticatorConfig"],
        json!("janitor-otp-by-availability")
    );
    // And the config it points at is present alongside the realm's own.
    let aliases: Vec<&str> = realm["authenticatorConfig"]
        .as_array()
        .unwrap()
        .iter()
        .map(|config| config["alias"].as_str().unwrap())
        .collect();
    assert!(aliases.contains(&"deferred"));
    assert!(aliases.contains(&"janitor-otp-by-availability"));
}

// -- voters per contact ---------------------------------------------------

/// A realm with two code steps, a step of another kind, and the reset actions.
///
/// The code steps differ the way real realms do: one config already states a
/// limit, one leaves it to Keycloak's default.
fn realm_with_code_steps() -> Value {
    json!({
        "realm": "some-other-realm",
        "authenticationFlows": [{
            "alias": "browser",
            "authenticationExecutions": [
                {
                    "authenticator": "message-otp-authenticator",
                    "authenticatorConfig": "sign-in-code",
                },
                {
                    "authenticator": "deferred-authenticator",
                    "authenticatorConfig": "deferred",
                },
            ],
        }, {
            "alias": "registration",
            "authenticationExecutions": [{
                "authenticator": "message-otp-authenticator",
                "authenticatorConfig": "enrollment-code",
            }],
        }],
        "authenticatorConfig": [
            {"alias": "sign-in-code", "config": {"length": "6"}},
            {
                "alias": "enrollment-code",
                "config": {"length": "8", "max-receiver-reuse": "1"},
            },
            {"alias": "deferred", "config": {"some-setting": "x"}},
        ],
        "requiredActions": [
            {"alias": "message-channel-ra", "config": {"max_auth_age": "300"}},
            {"alias": "messaging-app-otp-ra"},
            {"alias": "mobile-otp-ra", "config": {}},
        ],
    })
}

fn reuse_parameter(value: &str) -> Workbook {
    with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![text("settings"), text("max_receiver_reuse"), text(value)],
        ],
    )
}

fn over_code_steps(workbook: &Workbook) -> Bundle {
    with_options(
        workbook,
        BuildOptions {
            base_export: Some(
                json!({"keycloak_event_realm": realm_with_code_steps()}),
            ),
            ..BuildOptions::default()
        },
    )
}

fn config_of<'a>(realm: &'a Value, alias: &str) -> &'a Value {
    realm["authenticatorConfig"]
        .as_array()
        .unwrap()
        .iter()
        .find(|config| config["alias"] == alias)
        .map(|config| &config["config"])
        .unwrap_or_else(|| panic!("no '{alias}' config"))
}

fn required_action<'a>(realm: &'a Value, alias: &str) -> &'a Value {
    realm["requiredActions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["alias"] == alias)
        .unwrap_or_else(|| panic!("no '{alias}' required action"))
}

#[test]
fn the_limit_on_voters_per_contact_reaches_every_code_step() {
    // Keycloak reads the limit from whichever code step it finds first, so a
    // limit set on one step and not another is a limit that holds or not
    // depending on the order the realm lists its flows in.
    let bundle = over_code_steps(&reuse_parameter("3"));
    let realm = &bundle.export["keycloak_event_realm"];

    assert_eq!(config_of(realm, "sign-in-code")["max-receiver-reuse"], "3");
    assert_eq!(
        config_of(realm, "enrollment-code")["max-receiver-reuse"],
        "3"
    );
    // Everything else the step says is untouched.
    assert_eq!(config_of(realm, "sign-in-code")["length"], "6");
    assert_eq!(config_of(realm, "enrollment-code")["length"], "8");
    // A step of another kind has no such setting.
    assert_eq!(config_of(realm, "deferred"), &json!({"some-setting": "x"}));
}

#[test]
fn the_limit_on_voters_per_contact_reaches_the_messaging_app_reset() {
    // Changing a messaging-app contact reads its own required-action settings,
    // never a code step's, so it would keep the default limit otherwise. The
    // first release's id is still served and gets it too.
    let bundle = over_code_steps(&reuse_parameter("3"));
    let realm = &bundle.export["keycloak_event_realm"];

    assert_eq!(
        required_action(realm, "message-channel-ra")["config"],
        json!({"max_auth_age": "300", "max-receiver-reuse": "3"})
    );
    assert_eq!(
        required_action(realm, "messaging-app-otp-ra")["config"],
        json!({"max-receiver-reuse": "3"})
    );
    // The mobile and email resets read the code step's, which is set above.
    assert_eq!(required_action(realm, "mobile-otp-ra")["config"], json!({}));
}

#[test]
fn no_limit_on_voters_per_contact_is_a_limit_of_zero() {
    // Keycloak's own meaning of 0, carried as it is.
    let bundle = over_code_steps(&reuse_parameter("0"));
    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(config_of(realm, "sign-in-code")["max-receiver-reuse"], "0");
    assert_eq!(
        config_of(realm, "enrollment-code")["max-receiver-reuse"],
        "0"
    );
}

#[test]
fn without_the_parameter_the_environments_limit_stays() {
    let bundle = over_code_steps(&sound());
    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(config_of(realm, "sign-in-code"), &json!({"length": "6"}));
    assert_eq!(
        config_of(realm, "enrollment-code")["max-receiver-reuse"],
        "1"
    );
    assert_eq!(
        required_action(realm, "messaging-app-otp-ra").get("config"),
        None
    );
}

#[test]
fn the_limit_on_voters_per_contact_reaches_the_code_step_a_preset_adds() {
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("otp_email_or_sms"),
            ],
            vec![text("settings"), text("max_receiver_reuse"), text("2")],
        ],
    );
    let bundle = over_code_steps(&workbook);
    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(
        config_of(realm, "janitor-otp-by-availability")["max-receiver-reuse"],
        "2"
    );
}

#[test]
fn a_limit_on_voters_per_contact_that_is_not_a_whole_number_is_refused() {
    for wrong in ["three", "-1", "2.5"] {
        let report = refused(&reuse_parameter(wrong));
        assert!(
            has_error_saying(&report, "max_receiver_reuse"),
            "{wrong}: {report}"
        );
    }
}

#[test]
fn a_code_step_with_no_settings_of_its_own_is_warned_about() {
    // Keycloak does not merge a step's settings over its defaults, so a config
    // holding the limit alone would reset every other setting of that step. The
    // step keeps Keycloak's default of one voter per contact, and the author is
    // told.
    let bundle = with_options(
        &reuse_parameter("3"),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(
        realm["authenticationFlows"][0]["authenticationExecutions"][0]
            .get("authenticatorConfig"),
        None
    );
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("'browser'")
            && problem.message.contains("max_receiver_reuse")));
}

#[test]
fn a_limit_on_voters_per_contact_with_no_realm_to_apply_it_to_is_warned_about()
{
    let bundle = built(&reuse_parameter("3"));
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("max_receiver_reuse")
            && problem.message.contains("no realm")));
    // And it is not also reported as a parameter nothing acted on.
    assert!(!bundle.export["election_event"]["annotations"]
        .to_string()
        .contains("max_receiver_reuse"));
}

#[test]
fn the_link_preset_patches_the_user_profile_inside_its_stringified_blob() {
    // It lives inside a Keycloak component as a single JSON string, so it has to
    // be parsed, patched and re-serialised rather than merged.
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("voter_link_plus_dob"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );

    let raw = bundle.export["keycloak_event_realm"]["components"]
        ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
        ["kc.user.profile.config"][0]
        .as_str()
        .unwrap();
    let profile: Value = serde_json::from_str(raw).unwrap();
    let attributes = profile["attributes"].as_array().unwrap();

    let date_of_birth = attributes
        .iter()
        .find(|attribute| attribute["name"] == json!("dateOfBirth"))
        .unwrap();
    assert_eq!(
        date_of_birth["annotations"]["loginHintPrefillPolicy"],
        json!("IGNORE")
    );
    let username = attributes
        .iter()
        .find(|attribute| attribute["name"] == json!("username"))
        .unwrap();
    assert_eq!(
        username["annotations"]["loginHintPrefillPolicy"],
        json!("READ_ONLY")
    );
}

#[test]
fn a_preset_whose_flow_the_realm_lacks_is_warned_about_rather_than_applied_blindly(
) {
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("digital_certificates"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("has no flow 'certificate-first-login-flow'")));
}

fn biometric_workbook() -> Workbook {
    let setting =
        |key: &str, value: &str| vec![text("settings"), text(key), text(value)];
    with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            setting("auth_type", "biometric_authentication"),
            setting("scanovate_ocr_url", "https://ocr.example.org"),
            setting("scanovate_liveness_url", "https://liveness.example.org"),
            setting("scanovate_face_match_url", "https://match.example.org"),
        ],
    )
}

/// A realm that already runs the biometric registration: its own flow under the
/// same alias, and the liveness secret and URL the deployment set.
fn biometric_realm() -> Value {
    let mut realm = base_realm();
    realm["registrationFlow"] = json!("registration");
    realm["supportedLocales"] = json!(["en", "tl"]);
    realm["authenticationFlows"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "alias": "biometric-registration",
            "authenticationExecutions": [
                {"authenticator": "scanovate-authenticator"},
                {"authenticator": "conditional-auth-note"},
                {"authenticator": "deny-access-authenticator"},
            ],
        }));
    realm["authenticatorConfig"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "alias": "scanovate-registration",
            "config": {
                "liveness-secret": "kept-by-the-deployment",
                "liveness-url": "https://login.example.org/biometric",
            },
        }));
    realm
}

#[test]
fn biometric_authentication_switches_the_realm_to_its_registration_flow() {
    let bundle = with_options(
        &biometric_workbook(),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    assert_eq!(bundle.auth_preset, Some("biometric_authentication"));

    let realm = &bundle.export["keycloak_event_realm"];
    assert_eq!(realm["registrationFlow"], json!("biometric-registration"));
    assert_eq!(realm["loginTheme"], json!("sequent-ui-voting"));
    let flows: Vec<&str> = realm["authenticationFlows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flow| flow["alias"].as_str().unwrap())
        .collect();
    // Added beside the environment's flows, not in place of them.
    for alias in [
        "browser",
        "saml-first-broker-flow",
        "biometric-registration",
        "biometric-registration registration form",
        "passport-country-check",
    ] {
        assert!(flows.contains(&alias), "{alias} in {flows:?}");
    }
    // The login flow's own OTP step is left alone.
    assert!(
        realm["authenticationFlows"][0]["authenticationExecutions"][0]
            .get("authenticatorConfig")
            .is_none()
    );
}

#[test]
fn a_realm_that_lacks_the_biometric_providers_is_warned_about() {
    let bundle = with_options(
        &biometric_workbook(),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    for provider in [
        "scanovate-authenticator",
        "conditional-auth-note",
        "deny-access-authenticator",
    ] {
        assert!(
            bundle.warnings.warnings().any(|problem| problem
                .message
                .contains(&format!("has no authenticator '{provider}'"))),
            "{provider}"
        );
    }
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("needs 'liveness-secret'")));
}

#[test]
fn the_deployments_liveness_secret_survives_the_biometric_preset() {
    let bundle = with_options(
        &biometric_workbook(),
        BuildOptions {
            base_export: Some(
                json!({"keycloak_event_realm": biometric_realm()}),
            ),
            ..BuildOptions::default()
        },
    );
    let realm = &bundle.export["keycloak_event_realm"];
    let scanovate = realm["authenticatorConfig"]
        .as_array()
        .unwrap()
        .iter()
        .find(|config| config["alias"] == json!("scanovate-registration"))
        .unwrap();
    assert_eq!(
        scanovate["config"]["liveness-secret"],
        json!("kept-by-the-deployment")
    );
    // A workbook that still names an OCR URL builds, and the value is not
    // written: Keycloak no longer calls OCR.
    assert!(scanovate["config"].get("ocr-url").is_none());
    // A parameter wins over the realm's own value.
    assert_eq!(
        scanovate["config"]["liveness-url"],
        json!("https://liveness.example.org")
    );
    // The flow under the same alias is the preset's now, whole.
    let registration = realm["authenticationFlows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|flow| flow["alias"] == json!("biometric-registration"))
        .unwrap();
    assert_eq!(
        registration["authenticationExecutions"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert_eq!(realm["supportedLocales"], json!(["en", "tl"]));
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("liveness-secret")
            || problem.message.contains("has no authenticator")));
}

fn biometric_workbook_without_urls() -> Workbook {
    with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("biometric_authentication"),
            ],
        ],
    )
}

fn scanovate_config(bundle: &Bundle) -> &Value {
    &bundle.export["keycloak_event_realm"]["authenticatorConfig"]
        .as_array()
        .unwrap()
        .iter()
        .find(|config| config["alias"] == json!("scanovate-registration"))
        .unwrap()["config"]
}

#[test]
fn biometric_authentication_adds_its_configuration_to_a_realm_without_any() {
    // A realm with no authenticatorConfig yet gets the preset's, so the
    // Scanovate step finds its settings by alias.
    let mut realm = biometric_realm();
    realm.as_object_mut().unwrap().remove("authenticatorConfig");
    let bundle = with_options(
        &biometric_workbook(),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": realm})),
            ..BuildOptions::default()
        },
    );
    let scanovate = scanovate_config(&bundle);
    assert_eq!(
        scanovate["liveness-url"],
        json!("https://liveness.example.org")
    );
    assert!(scanovate.get("liveness-secret").is_none());
}

#[test]
fn biometric_authentication_builds_without_its_service_urls() {
    let bundle = with_options(
        &biometric_workbook_without_urls(),
        BuildOptions {
            base_export: Some(
                json!({"keycloak_event_realm": biometric_realm()}),
            ),
            ..BuildOptions::default()
        },
    );
    let scanovate = scanovate_config(&bundle);
    assert!(scanovate.get("ocr-url").is_none());
    assert_eq!(
        scanovate["face-match-url"],
        json!("http://scanovate-face-match:3000")
    );
    assert_eq!(
        scanovate["liveness-url"],
        json!("https://login.example.org/biometric")
    );
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("liveness-url")));
}

#[test]
fn a_realm_without_a_liveness_url_is_warned_about() {
    let bundle = with_options(
        &biometric_workbook_without_urls(),
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("needs 'liveness-url'")
        && problem
            .message
            .contains("'scanovate_liveness_url' parameter")));
}

#[test]
fn a_preset_missing_a_required_parameter_refuses_the_build() {
    // The SEIU document's own case: it declares SAML and leaves the IdP metadata
    // URL blank pending the client's identity provider.
    let report = refused(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("saml_sso_idp_initiated"),
            ],
        ],
    ));
    assert!(has_error_saying(
        &report,
        "needs a 'saml_idp_metadata_url' parameter"
    ));
}

#[test]
fn selecting_the_none_preset_ignores_what_the_document_declares() {
    // Which is how a document declaring SAML still builds while the client has not
    // supplied their metadata URL.
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("saml_sso_idp_initiated"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            auth_preset: Some("none".to_string()),
            ..BuildOptions::default()
        },
    );
    assert_eq!(bundle.auth_preset, None);
    assert!(bundle.realm_patch.bind_authenticator_config.is_none());
}

#[test]
fn a_preset_nobody_wrote_is_refused_with_the_list() {
    let report = refused(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![text("settings"), text("auth_type"), text("magic_link")],
        ],
    ));
    assert!(has_error_saying(&report, "is not an authentication preset"));
    assert!(has_error_saying(&report, "otp_email_or_sms"));
}

#[test]
fn a_preset_that_authenticates_the_voter_elsewhere_stops_asking_for_contacts() {
    // Under SAML the client's IdP authenticates the voter, so "no voter can be
    // sent a code" is noise rather than a finding.
    let mut sheets: Vec<Sheet> = sound().sheets().to_vec();
    sheets.push(
        Sheet::from_grid(
            "Voters",
            &[
                vec![text("username"), text("area.external_id")],
                vec![text("m-1001"), text("area-north")],
            ],
        )
        .unwrap(),
    );
    sheets.push(
        Sheet::from_grid(
            "Parameters",
            &[
                vec![text("type"), text("key"), text("value")],
                vec![
                    text("settings"),
                    text("auth_type"),
                    text("saml_sso_idp_initiated"),
                ],
                vec![
                    text("settings"),
                    text("saml_idp_metadata_url"),
                    text("https://idp.example.org/metadata"),
                ],
            ],
        )
        .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    assert!(
        !bundle
            .warnings
            .warnings()
            .any(|problem| problem.message.contains("one-time code")),
        "{}",
        bundle.warnings
    );
}

#[test]
fn the_event_languages_become_the_login_pages() {
    // The platform never syncs supportedLocales, so this is the only thing that
    // puts a language in Keycloak's picker.
    let bundle = built(&with_sheet(
        "ElectionEvent",
        vec![
            vec![
                text("external_id"),
                text("presentation.i18n.en.name"),
                text("presentation.language_conf.enabled_language_codes"),
                text("presentation.language_conf.default_language_code"),
            ],
            vec![
                text("union-2027"),
                text("Union Election 2027"),
                text(r#"["eng", "spa"]"#),
                text("spa"),
            ],
        ],
    ));
    assert_eq!(
        bundle.realm_patch.patch["supportedLocales"],
        json!(["en", "es"])
    );
    assert_eq!(bundle.realm_patch.patch["defaultLocale"], json!("es"));
    assert_eq!(
        bundle.realm_patch.patch["internationalizationEnabled"],
        json!(true)
    );
}

#[test]
fn the_event_title_becomes_the_realms_display_name() {
    // Otherwise every client's voters see "Election Event" above the login form.
    let bundle = built(&sound());
    assert_eq!(
        bundle.realm_patch.patch["displayName"],
        json!("Union Election 2027")
    );
}

#[test]
fn login_css_reaches_every_enabled_language_escaped_for_message_format() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("login_custom_css"),
                text(".logo { display: none; }"),
            ],
        ],
    ));
    let texts = &bundle.realm_patch.patch["localizationTexts"];
    assert_eq!(
        texts["en"]["loginCustomCss"],
        json!(".logo '{' display: none; '}'")
    );
}

#[test]
fn an_explicit_realm_parameter_wins_over_anything_derived() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("keycloak_event_realm.displayName"),
                text("Chosen By Hand"),
            ],
        ],
    ));
    assert_eq!(
        bundle.realm_patch.patch["displayName"],
        json!("Chosen By Hand")
    );
}

#[test]
fn a_realm_attribute_parameter_joins_the_attributes_the_realm_already_has() {
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("event"),
                text("keycloak_event_realm.attributes.scanovate-injection-check-policy"),
                text("ADVISORY"),
            ],
        ],
    );
    let bundle = built(&workbook);
    assert_eq!(
        bundle.realm_patch.patch["attributes"]
            ["scanovate-injection-check-policy"],
        json!("ADVISORY")
    );

    let mut realm = base_realm();
    realm["attributes"] = json!({"frontendUrl": "https://vote.example.org"});
    let bundle = over(&workbook, realm).expect("builds");
    let attributes = &bundle.export["keycloak_event_realm"]["attributes"];
    assert_eq!(
        attributes["scanovate-injection-check-policy"],
        json!("ADVISORY")
    );
    assert_eq!(attributes["frontendUrl"], json!("https://vote.example.org"));
}

#[test]
fn admin_realm_parameters_travel_separately_because_they_are_tenant_scoped() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("keycloak_admin_realm.smtpServer.host"),
                text("smtp.example.org"),
            ],
        ],
    ));
    assert_eq!(
        bundle.admin_realm_patch["smtpServer"]["host"],
        json!("smtp.example.org")
    );
    // And not into the event's realm patch.
    assert!(bundle.realm_patch.patch.get("smtpServer").is_none());
}

#[test]
fn a_parameter_a_preset_consumes_is_not_also_reported_as_uninterpreted() {
    // Reporting it as ignored while a preset acts on it contradicts itself.
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("otp_email_or_sms"),
            ],
            vec![text("settings"), text("otp_length"), Cell::Int(8)],
        ],
    ));
    // Nothing was carried, so annotations stays whatever the template said —
    // null, not an object with the preset's own parameters in it.
    let annotations = &bundle.export["election_event"]["annotations"];
    let carried: Vec<&String> = annotations
        .as_object()
        .map(|annotations| annotations.keys().collect())
        .unwrap_or_default();
    assert!(
        carried.is_empty(),
        "a preset's own parameters were carried as uninterpreted: {carried:?}"
    );
}

// -- permission labels ----------------------------------------------------

#[test]
fn a_permission_label_no_administrator_holds_is_warned_about() {
    // The failure this guards against is quiet and expensive: the event imports
    // cleanly and the Elections list is empty. It happened on the first real
    // import, where a document labelled an election 'dlc-officers-dburs' while its
    // own administrators carried 'dlc-officers'.
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "Elections")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "Elections",
            &[
                vec![text("external_id"), text("permission_label")],
                vec![text("statewide"), text("dlc-officers-dburs")],
            ],
        )
        .unwrap(),
    );
    sheets.push(
        Sheet::from_grid(
            "Admin Users",
            &[
                vec![text("username"), text("permission_labels")],
                vec![text("admin1"), text("dlc-officers")],
            ],
        )
        .unwrap(),
    );

    let bundle = built(&Workbook::new(sheets).unwrap());
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("no administrator in the Admin Users sheet carries it")));
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("permission labels in use")));
}

#[test]
fn a_label_an_administrator_does_hold_is_not_flagged_twice() {
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "Elections")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "Elections",
            &[
                vec![text("external_id"), text("permission_label")],
                vec![text("statewide"), text("statewide-officers")],
            ],
        )
        .unwrap(),
    );
    sheets.push(
        Sheet::from_grid(
            "Admin Users",
            &[
                vec![text("username"), text("permission_labels")],
                vec![text("admin1"), text("statewide-officers")],
            ],
        )
        .unwrap(),
    );

    let bundle = built(&Workbook::new(sheets).unwrap());
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("carries it")));
    // The schema validator supplies the target-account reminder once; the
    // workbook layer must not flag labels already covered by its roster.
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("permission labels in use")));
}

#[test]
fn a_document_that_grants_no_labels_at_all_says_so_differently() {
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "Elections")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "Elections",
            &[
                vec![text("external_id"), text("permission_label")],
                vec![text("statewide"), text("statewide-officers")],
            ],
        )
        .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("grants no permission labels to anyone")));
}

#[test]
fn a_document_with_no_labels_says_nothing_about_them() {
    let bundle = built(&sound());
    assert!(!bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("permission label")));
}

// -- inherited branding ---------------------------------------------------

#[test]
fn voter_facing_copy_inherited_from_a_base_export_is_named() {
    // Useful when the base is a reference event and wrong when it is another
    // client's: their login title and instruction copy would come along silently.
    let bundle = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({
                "election_event": {
                    "presentation": {
                        "i18n": {"en": {
                            "login_instructions": "Ring the other client's helpdesk",
                        }},
                        "theme": "other-client",
                    },
                },
            })),
            ..BuildOptions::default()
        },
    );
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("presentation.i18n.en.login_instructions")));
    assert!(bundle.warnings.warnings().any(|problem| problem
        .message
        .contains("presentation settings inherited from the base export")));
}

#[test]
fn copy_the_document_sets_itself_is_not_reported_as_inherited() {
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "ElectionEvent")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "ElectionEvent",
            &[
                vec![
                    text("external_id"),
                    text("presentation.i18n.en.name"),
                    text("presentation.i18n.en.login_instructions"),
                ],
                vec![
                    text("union-2027"),
                    text("Union Election 2027"),
                    text("Ring our helpdesk"),
                ],
            ],
        )
        .unwrap(),
    );

    let bundle = with_options(
        &Workbook::new(sheets).unwrap(),
        BuildOptions {
            base_export: Some(json!({
                "election_event": {"presentation": {"i18n": {"en": {
                    "login_instructions": "Ring the other client's helpdesk",
                }}}},
            })),
            ..BuildOptions::default()
        },
    );
    assert!(
        !bundle
            .warnings
            .warnings()
            .any(|problem| problem.message.contains("login_instructions")),
        "{}",
        bundle.warnings
    );
    assert_eq!(
        bundle.export["election_event"]["presentation"]["i18n"]["en"]
            ["login_instructions"],
        json!("Ring our helpdesk")
    );
}

/// The gap `EA-81` closed: a census column Keycloak never hears about.
///
/// A column the wizard has no field for becomes a **Keycloak user attribute** — that
/// passthrough is why a client can carry a reporting breakout without a code change.
/// But Keycloak only stores an attribute its user profile declares; an undeclared one
/// is dropped or refused depending on the realm's unmanaged-attribute policy. Either
/// way the column is in the file, in the import, and not on the voter, and nothing
/// said so.
#[test]
fn a_census_column_of_its_own_is_declared_in_the_realms_user_profile() {
    let workbook = with_sheet(
        "Voters",
        vec![
            vec![
                text("username"),
                text("email"),
                text("area.external_id"),
                text("branch_code"),
                text("seniority"),
            ],
            vec![
                text("ada"),
                text("ada@example.org"),
                text("area-north"),
                text("B-14"),
                text("1998"),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );

    let raw = bundle.export["keycloak_event_realm"]["components"]
        ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
        ["kc.user.profile.config"][0]
        .as_str()
        .unwrap();
    let profile: Value = serde_json::from_str(raw).unwrap();
    let names: Vec<&str> = profile["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|attribute| attribute["name"].as_str().unwrap())
        .collect();

    assert!(names.contains(&"branch_code"), "got {names:?}");
    assert!(names.contains(&"seniority"), "got {names:?}");

    // Readable and writable by an administrator, and nothing more. This knows the
    // column exists and nothing about what belongs in it — a guessed validator or a
    // `required` flag would refuse data the client's own file contains.
    let branch = profile["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|attribute| attribute["name"] == json!("branch_code"))
        .unwrap();
    assert_eq!(branch["permissions"]["edit"], json!(["admin"]));
    assert_eq!(branch["required"], Value::Null);
    assert_eq!(branch["validations"], Value::Null);
}

/// A census column becomes a realm attribute whichever side it is read from.
///
/// **The silent regression this change had to walk past.** `census_attributes` now
/// prefers `CensusSource::columns()` where a build is handed a source, and keeps
/// reading the Voters sheet's headers where it is not — the workbook path has no
/// source and never will. Two readers of one fact is how a fact drifts, and the
/// drift here has no symptom: Keycloak drops an attribute its user profile does not
/// declare, so the sign-in flow reads a value the census plainly contains as
/// absent, and nothing anywhere says why.
#[test]
fn the_realm_declares_the_same_attributes_either_way() {
    let workbook = with_sheet(
        "Voters",
        vec![
            vec![
                text("username"),
                text("email"),
                text("area.external_id"),
                text("branch_code"),
                text("seniority"),
            ],
            vec![
                text("ada"),
                text("ada@example.org"),
                text("area-north"),
                text("B-14"),
                text("1998"),
            ],
        ],
    );

    let declared = |sources: &Sources| -> Vec<String> {
        let templates = TemplateSet::builtin().unwrap();
        let bundle = build(
            &workbook,
            &templates,
            &BuildOptions {
                base_export: Some(
                    json!({"keycloak_event_realm": base_realm()}),
                ),
                ..BuildOptions::default()
            },
            sources,
        )
        .expect("a clean build");
        let raw = bundle.export["keycloak_event_realm"]["components"]
            ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
            ["kc.user.profile.config"][0]
            .as_str()
            .unwrap()
            .to_string();
        let profile: Value = serde_json::from_str(&raw).unwrap();
        profile["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|attribute| attribute["name"].as_str().unwrap().to_string())
            .collect()
    };

    // The same census twice: once as the sheet the workbook carries, once as a
    // source beside it. The sheet stays either way — `build_voters` still reads it.
    let from_sheet = declared(&Sources::default());
    let from_source = declared(&Sources {
        census: Some(std::sync::Arc::new(VecCensus::new(vec![PlannedVoter {
            username: "ada".into(),
            email: "ada@example.org".into(),
            area_external_id: "area-north".into(),
            extra: [
                ("branch_code".to_string(), "B-14".to_string()),
                ("seniority".to_string(), "1998".to_string()),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        }]))),
        ..Sources::default()
    });

    assert_eq!(from_sheet, from_source);
    // And it is not vacuously equal because neither declared anything.
    assert!(
        from_sheet.contains(&"branch_code".to_string()),
        "{from_sheet:?}"
    );
    assert!(
        from_sheet.contains(&"seniority".to_string()),
        "{from_sheet:?}"
    );
}

/// Source-backed and direct workbook paths preserve the same account values.
#[test]
fn a_source_preserves_the_account_fields_the_voters_sheet_says() {
    let columns: Vec<String> = [
        "username",
        "area.external_id",
        "enabled",
        "email_verified",
        "authorized-election-ids",
    ]
    .iter()
    .map(|name| (*name).to_string())
    .collect();

    let voter = RowShape::of(&columns).voter(
        &[
            "ada".to_string(),
            "area-north".to_string(),
            "FALSE".to_string(),
            "FALSE".to_string(),
            "statewide".to_string(),
        ],
        &std::collections::BTreeMap::new(),
    );

    assert_eq!(voter.username, "ada");
    assert_eq!(voter.area_external_id, "area-north");
    assert_eq!(
        voter.extra.get("enabled").map(String::as_str),
        Some("FALSE")
    );
    assert_eq!(
        voter.extra.get("email_verified").map(String::as_str),
        Some("FALSE")
    );
    assert_eq!(
        voter
            .extra
            .get("authorized-election-ids")
            .map(String::as_str),
        Some("statewide")
    );

    // The same row through the direct workbook path.
    let bundle = built(&with_sheet(
        "Voters",
        vec![
            vec![
                text("username"),
                text("area.external_id"),
                text("enabled"),
                text("email_verified"),
                text("authorized-election-ids"),
            ],
            vec![
                text("ada"),
                text("area-north"),
                text("FALSE"),
                text("FALSE"),
                text("statewide"),
            ],
        ],
    ));

    let at = |column: &str| {
        bundle
            .voters
            .column(column)
            .map(|index| bundle.voters.rows[0][index].clone())
    };
    assert_eq!(at("enabled").as_deref(), Some("false"));
    assert_eq!(at("email_verified").as_deref(), Some("false"));
    assert!(
        at("authorized-election-ids").is_some_and(|ids| !ids.is_empty()),
        "the sheet's restriction should reach the CSV"
    );
}

#[test]
fn the_platforms_own_census_columns_are_not_redeclared() {
    // `username`, `email` and the rest are already in every realm. Adding them again
    // would produce two attributes of one name, and Keycloak reads the first.
    let workbook = with_sheet(
        "Voters",
        vec![
            vec![text("username"), text("email"), text("area.external_id")],
            vec![text("ada"), text("ada@example.org"), text("area-north")],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );

    let raw = bundle.export["keycloak_event_realm"]["components"]
        ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
        ["kc.user.profile.config"][0]
        .as_str()
        .unwrap();
    let profile: Value = serde_json::from_str(raw).unwrap();
    let usernames = profile["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|attribute| attribute["name"] == json!("username"))
        .count();
    assert_eq!(usernames, 1);
}

/// The point of the locator, asserted where it is actually produced.
///
/// `Problem::path` has said this all along, as the sentence `sheet 'Voters' row 3
/// column 'username'`. A screen that wants to group four hundred complaints by tab
/// and point at a cell would have to parse that back apart, which is the thing the
/// structured field exists to prevent.
#[test]
fn a_workbook_problem_names_the_cell_it_came_from() {
    // A voter row missing the one column the builder requires.
    let workbook = with_sheet(
        "Voters",
        vec![
            vec![Cell::text("username"), Cell::text("email")],
            vec![Cell::Blank, Cell::text("nobody@example.org")],
        ],
    );

    let report = refused(&workbook);
    let located = report
        .problems
        .iter()
        .find(|problem| problem.at.is_some())
        .expect("at least one problem points at a cell");
    let at = located.at.as_ref().unwrap();

    assert_eq!(at.sheet, "Voters");
    assert!(at.row.is_some(), "a row problem has a row");
    // And the sentence still says the same thing, so nothing reading `path` has
    // to change.
    assert!(located.path.contains("sheet 'Voters'"));
}

/// A workbook that says nothing about re-votes gets one vote per voter.
///
/// The count is of casts, and zero is unlimited — the Voting Portal's rule and
/// the cast-vote trigger's. The template said "one vote per voter by default" and
/// wrote `0`, so every event built from a workbook without the column let voters
/// cast as often as they liked.
#[test]
fn a_workbook_that_says_nothing_about_revotes_allows_one_vote() {
    let bundle = built(&sound());

    assert_eq!(bundle.export["elections"][0]["num_allowed_revotes"], 1);
}

// -- the realm, where the base export is not the shape a preset assumes ------

/// `base_realm()` with its user-profile component replaced (or removed, for `None`).
fn realm_with_profile(component: Option<Value>) -> Value {
    let mut realm = base_realm();
    match component {
        Some(component) => {
            realm["components"]
                ["org.keycloak.userprofile.UserProfileProvider"] =
                json!([component]);
        }
        None => {
            realm.as_object_mut().unwrap().remove("components");
        }
    }
    realm
}

/// The sound document with a census carrying one column of the client's own.
fn with_census_column() -> Workbook {
    with_sheet(
        "Voters",
        vec![
            vec![
                text("username"),
                text("area.external_id"),
                text("seniority"),
            ],
            vec![text("ada"), text("area-north"), text("1998")],
        ],
    )
}

/// The sound document asking for the date-of-birth preset, which patches the
/// realm's user profile.
fn with_dob_preset() -> Workbook {
    with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("auth_type"),
                text("voter_link_plus_dob"),
            ],
        ],
    )
}

fn over(workbook: &Workbook, realm: Value) -> Result<Bundle, Report> {
    let templates = TemplateSet::builtin().unwrap();
    build(
        workbook,
        &templates,
        &BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": realm})),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
}

fn warned(bundle: &Bundle, fragment: &str) -> bool {
    bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains(fragment))
}

fn declared_profile(bundle: &Bundle) -> Value {
    let raw = &bundle.export["keycloak_event_realm"]["components"]
        ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
        ["kc.user.profile.config"];
    let text = match raw {
        Value::Array(items) => items[0].as_str().unwrap().to_string(),
        Value::String(text) => text.clone(),
        other => panic!("not a profile: {other}"),
    };
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_census_column_with_no_user_profile_to_declare_it_in_is_named() {
    let bundle = over(&with_census_column(), realm_with_profile(None))
        .expect("a warning, not a refusal");
    assert!(
        warned(&bundle, "no user profile component, so the census's own columns (seniority)"),
        "{:?}",
        bundle.warnings
    );
}

#[test]
fn a_census_column_is_declared_in_a_profile_written_as_bare_text() {
    let bundle = over(
        &with_census_column(),
        realm_with_profile(Some(json!({"config": {
            "kc.user.profile.config": r#"{"attributes":[{"name":"username"}]}"#
        }}))),
    )
    .expect("builds");
    let profile = declared_profile(&bundle);
    let names: Vec<&str> = profile["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|attribute| attribute["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["username", "seniority"]);
}

#[test]
fn a_census_column_already_declared_is_not_declared_twice() {
    let bundle = over(
        &with_census_column(),
        realm_with_profile(Some(json!({"config": {
            "kc.user.profile.config": [
                r#"{"attributes":[{"name":"username"},{"name":"seniority","displayName":"Years"}]}"#
            ]
        }}))),
    )
    .expect("builds");
    let profile = declared_profile(&bundle);
    let attributes = profile["attributes"].as_array().unwrap();
    assert_eq!(attributes.len(), 2);
    assert_eq!(
        attributes[1]["displayName"],
        json!("Years"),
        "left as it was"
    );
}

#[test]
fn an_unreadable_profile_is_left_alone_by_the_census() {
    // `patch_user_profile` is the one that reports it; with no preset nothing
    // does, and the census does not invent a profile.
    for config in [json!("{not json"), json!(7)] {
        let bundle = over(
            &with_census_column(),
            realm_with_profile(Some(json!({"config": {
                "kc.user.profile.config": config.clone()
            }}))),
        )
        .expect("builds");
        assert_eq!(
            bundle.export["keycloak_event_realm"]["components"]
                ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
                ["kc.user.profile.config"],
            config
        );
    }
}

#[test]
fn a_preset_with_no_user_profile_to_patch_says_so() {
    let bundle = over(&with_dob_preset(), realm_with_profile(None))
        .expect("a warning, not a refusal");
    assert!(
        warned(&bundle, "could not set which login fields are typeable"),
        "{:?}",
        bundle.warnings
    );
}

#[test]
fn a_preset_over_an_empty_profile_component_says_so() {
    for config in [json!({}), json!({"kc.user.profile.config": 3})] {
        let bundle = over(
            &with_dob_preset(),
            realm_with_profile(Some(json!({ "config": config }))),
        )
        .expect("a warning, not a refusal");
        assert!(
            warned(&bundle, "user profile component is empty"),
            "{:?}",
            bundle.warnings
        );
    }
}

#[test]
fn a_preset_over_a_profile_that_is_not_json_refuses_the_build() {
    let report = over(
        &with_dob_preset(),
        realm_with_profile(Some(json!({"config": {
            "kc.user.profile.config": "{not json"
        }}))),
    )
    .expect_err("the preset cannot be applied to a profile nobody can read");
    assert!(has_error_saying(&report, "not readable JSON"));
}

#[test]
fn a_preset_over_a_profile_with_no_attributes_says_so() {
    let bundle = over(
        &with_dob_preset(),
        realm_with_profile(Some(json!({"config": {
            "kc.user.profile.config": r#"{"groups": []}"#
        }}))),
    )
    .expect("a warning, not a refusal");
    assert!(
        warned(&bundle, "lists no attributes"),
        "{:?}",
        bundle.warnings
    );
}

#[test]
fn a_preset_named_by_the_caller_wins_and_an_unknown_one_is_refused_there() {
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            auth_preset: Some("  otp_email_or_sms ".to_string()),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .expect("builds");
    assert_eq!(bundle.auth_preset, Some("otp_email_or_sms"));

    let report = build(
        &sound(),
        &templates,
        &BuildOptions {
            auth_preset: Some("carrier-pigeon".to_string()),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .expect_err("no such preset");
    let problem = report
        .problems
        .iter()
        .find(|problem| problem.message.contains("'carrier-pigeon'"))
        .expect("the preset is named");
    assert_eq!(problem.at.as_ref().unwrap().sheet, "auth preset option");
}

#[test]
fn realm_parameters_that_contradict_each_other_are_refused() {
    for prefix in ["keycloak_event_realm", "keycloak_admin_realm"] {
        let report = refused(&with_sheet(
            "Parameters",
            vec![
                vec![text("type"), text("key"), text("value")],
                vec![
                    text("settings"),
                    text(&format!("{prefix}.displayName")),
                    text("Union"),
                ],
                vec![
                    text("settings"),
                    text(&format!("{prefix}.displayName.en")),
                    text("Union"),
                ],
            ],
        ));
        assert!(report.has_errors(), "{prefix}: {report}");
    }
}

#[test]
fn a_permission_label_on_many_elections_lists_the_first_four() {
    let mut rows = vec![vec![
        text("external_id"),
        text("presentation.i18n.en.name"),
        text("permission_label"),
    ]];
    for n in 1..=6 {
        rows.push(vec![
            text(&format!("e{n}")),
            text(&format!("Election {n}")),
            text("board"),
        ]);
    }
    // The sound contest points at `statewide`, so that one stays: seven in all.
    rows.push(vec![text("statewide"), text("Statewide"), text("board")]);

    let bundle = built(&with_sheet("Elections", rows));
    assert!(
        warned(
            &bundle,
            "and 3 more, and this document grants no permission labels"
        ),
        "{:?}",
        bundle.warnings
    );
}

#[test]
fn a_base_exports_many_inherited_settings_are_listed_with_a_count() {
    let english: serde_json::Map<String, Value> = (1..=8)
        .map(|n| (format!("copy_{n}"), json!(format!("Text {n}"))))
        .collect();
    let mut presentation: serde_json::Map<String, Value> = (1..=10)
        .map(|n| (format!("setting_{n}"), json!(n)))
        .collect();
    presentation.insert("i18n".to_string(), json!({"en": english}));
    // Empty values are not settings anybody inherits.
    presentation.insert("blank".to_string(), json!(""));
    presentation.insert("nothing".to_string(), Value::Null);
    presentation.insert("empty_map".to_string(), json!({}));
    presentation.insert("empty_list".to_string(), json!([]));

    let bundle = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({
                "election_event": {"presentation": presentation},
            })),
            ..BuildOptions::default()
        },
    );
    assert!(
        warned(&bundle, "and 2 more. Use a reference event"),
        "{:?}",
        bundle.warnings
    );
    assert!(warned(&bundle, " and 2 more"), "{:?}", bundle.warnings);
    assert!(
        !bundle
            .warnings
            .warnings()
            .any(|problem| problem.message.contains("empty_map")
                || problem.message.contains("blank")),
        "{:?}",
        bundle.warnings
    );
}

// -- smaller refusals and pass-throughs in the builder -----------------------

#[test]
fn a_support_material_with_no_identifier_is_refused() {
    let report = refused(&with_sheet(
        "Materials",
        vec![
            vec![text("external_id"), text("kind"), text("file")],
            vec![Cell::Blank, text("PDF"), text("guide.pdf")],
        ],
    ));
    assert!(
        report
            .problems
            .iter()
            .any(|problem| problem.id.as_deref()
                == Some("material.no-identifier")),
        "{report}"
    );
}

#[test]
fn a_spoken_prompt_reaches_the_candidate_as_a_string_and_an_empty_one_does_not()
{
    let bundle = built(&with_sheet(
        "Candidates",
        vec![
            vec![
                text("external_id"),
                text("contest.external_id"),
                text("presentation.i18n.en.name"),
                text(IVR_I18N_COLUMN),
                text("annotations.note"),
            ],
            vec![
                text("alice"),
                text("president"),
                text("Alice"),
                text(r#"{"en": {"prompt": "Press one"}}"#),
                text("kept"),
            ],
            vec![
                text("bob"),
                text("president"),
                text("Bob"),
                text("  Press two  "),
                Cell::Blank,
            ],
            vec![
                text("carol"),
                text("president"),
                text("Carol"),
                text("{}"),
                Cell::Blank,
            ],
        ],
    ));
    let candidates = bundle.export["candidates"].as_array().unwrap();
    let by_id = |id: &str| {
        candidates
            .iter()
            .find(|candidate| candidate["external_id"] == json!(id))
            .unwrap()
    };

    let alice = &by_id("alice")["annotations"];
    let prompt: Value =
        serde_json::from_str(alice["ivr:i18n"].as_str().unwrap()).unwrap();
    assert_eq!(prompt["en"]["prompt"], json!("Press one"));
    assert_eq!(
        alice["note"],
        json!("kept"),
        "the row's own annotations stay"
    );
    assert_eq!(by_id("bob")["annotations"]["ivr:i18n"], json!("Press two"));
    assert!(by_id("carol")
        .get("annotations")
        .and_then(|annotations| annotations.get("ivr:i18n"))
        .is_none());
}

#[test]
fn a_parameter_nothing_reads_is_carried_as_text_whatever_it_was() {
    let bundle = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![Cell::Blank, text("seats_per_table"), Cell::Int(42)],
        ],
    ));
    assert_eq!(
        bundle.export["election_event"]["annotations"]
            ["janitor.param.event.seats_per_table"],
        json!("42")
    );
}

#[test]
fn the_tenant_comes_from_the_parameters_or_else_the_base_export() {
    let from_sheet = built(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("tenant_id"),
                text("22222222-2222-4222-8222-222222222222"),
            ],
        ],
    ));
    assert_eq!(from_sheet.tenant_id, "22222222-2222-4222-8222-222222222222");

    let from_base = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({
                "tenant_id": "33333333-3333-4333-8333-333333333333"
            })),
            ..BuildOptions::default()
        },
    );
    assert_eq!(from_base.tenant_id, "33333333-3333-4333-8333-333333333333");

    // A blank one in the base is no answer.
    let derived = with_options(
        &sound(),
        BuildOptions {
            base_export: Some(json!({"tenant_id": ""})),
            ..BuildOptions::default()
        },
    );
    assert_eq!(derived.tenant_id, built(&sound()).tenant_id);
}

#[test]
fn event_parameters_that_contradict_each_other_are_refused() {
    let report = refused(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("election_event.presentation.theme"),
                text("dark"),
            ],
            vec![
                text("settings"),
                text("election_event.presentation.theme.name"),
                text("dark"),
            ],
        ],
    ));
    assert!(report.has_errors(), "{report}");
}

#[test]
fn the_events_telephone_columns_join_the_annotations_it_already_has() {
    let mut sheets: Vec<Sheet> = sound()
        .sheets()
        .iter()
        .filter(|sheet| sheet.name != "ElectionEvent")
        .cloned()
        .collect();
    sheets.push(
        Sheet::from_grid(
            "ElectionEvent",
            &[
                vec![
                    text("external_id"),
                    text("presentation.i18n.en.name"),
                    text("annotations.owner"),
                    text(IVR_PHONE_COLUMN),
                    text(IVR_PROMPTS_COLUMN),
                    text(IVR_CONFIG_COLUMN),
                ],
                vec![
                    text("union-2027"),
                    text("Union Election 2027"),
                    text("returning-officer"),
                    text(" +1 555 0100 "),
                    text("null"),
                    text(r#"{"assistance_phone": "+1 555 0199"}"#),
                ],
            ],
        )
        .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    let annotations = &bundle.export["election_event"]["annotations"];
    assert_eq!(annotations["owner"], json!("returning-officer"));
    assert_eq!(annotations["ivr:phone-number"], json!("+1 555 0100"));
    assert!(
        annotations.get("ivr:prompts").is_none(),
        "null is no prompts"
    );
    let config: Value =
        serde_json::from_str(annotations["ivr:config"].as_str().unwrap())
            .unwrap();
    assert_eq!(config["assistance_phone"], json!("+1 555 0199"));
}

#[test]
fn an_area_with_no_identifier_is_refused_and_the_rest_still_read() {
    let report = refused(&with_sheet(
        "Areas",
        vec![
            vec![text("external_id"), text("name")],
            vec![text("area-north"), text("North")],
            vec![text("area-south"), text("South")],
            vec![Cell::Blank, text("Nowhere")],
        ],
    ));
    let problem = report
        .problems
        .iter()
        .find(|problem| {
            problem.message.contains("an area needs an external_id")
        })
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(problem.at.as_ref().unwrap().row, Some(4));
}

#[test]
fn a_reference_cell_holding_null_is_no_reference() {
    assert_eq!(value_as_text(&Value::Null), "");
    assert_eq!(value_as_text(&json!("x")), "x");
    assert_eq!(value_as_text(&json!(1001)), "1001");
    assert_eq!(value_as_text(&json!(true)), "true");
}

#[test]
fn a_realm_parameter_that_is_not_a_realm_is_refused() {
    let report = refused(&with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("keycloak_event_realm"),
                text("realm"),
            ],
        ],
    ));
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.message.contains("must be a whole realm")));
}

#[test]
fn a_realm_parameter_wins_over_the_base_exports_realm_and_says_so() {
    let mut realm = base_realm();
    realm["emailTheme"] = json!("from-the-document");
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("type"), text("key"), text("value")],
            vec![
                text("settings"),
                text("keycloak_event_realm"),
                text(&realm.to_string()),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(json!({"keycloak_event_realm": base_realm()})),
            ..BuildOptions::default()
        },
    );
    assert_eq!(
        bundle.export["keycloak_event_realm"]["emailTheme"],
        json!("from-the-document")
    );
    assert!(bundle
        .warnings
        .warnings()
        .any(|problem| problem.message.contains("not the base export's")));
}

fn messaging_config() -> Value {
    json!({
        "version": 1,
        "channels": [
            {"channel": "SMS", "account_id": "sms-account", "purposes": ["OTP", "NOTICE"], "templates": [], "out_of_window": "DISABLED"},
            {"channel": "EMAIL", "account_id": "email-account", "purposes": ["OTP", "NOTICE"], "templates": [], "out_of_window": "DISABLED"}
        ],
        "election_channels": {}
    })
}

fn with_messaging(config: &Value) -> Workbook {
    with_sheet(
        "Parameters",
        vec![
            vec![text("key"), text("value")],
            vec![text("messaging_config"), text(&config.to_string())],
        ],
    )
}

#[test]
fn messaging_parameter_reaches_the_operational_export_not_metadata() {
    let config = messaging_config();
    let bundle = built(&with_messaging(&config));
    assert_eq!(bundle.export["messaging_config"], config);
    assert!(bundle.export["election_event"]["annotations"]
        .get("janitor.param.event.messaging_config")
        .is_none());
}

#[test]
fn messaging_restrictions_resolve_external_ids_and_current_ids() {
    let id = built(&sound()).export["elections"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for key in ["statewide", id.as_str()] {
        let mut config = messaging_config();
        config["election_channels"] = json!({key: ["SMS"]});
        let workbook = with_messaging(&config);
        let read =
            crate::election_config::plan_from_workbook::plan_from_workbook(
                &workbook,
            )
            .unwrap();
        let reopened = crate::election_config::architect::to_workbook(
            &read.plan,
            &Sources::default(),
        )
        .unwrap();
        let result = built(&reopened);
        assert_eq!(
            result.export["messaging_config"]["election_channels"],
            json!({&id: ["SMS"]})
        );
    }
}

#[test]
fn messaging_base_fallback_remaps_ids_and_explicit_null_clears_it() {
    let mut base = built(&sound()).export;
    base["elections"][0]["id"] = json!("old-election-id");
    let mut config = messaging_config();
    config["election_channels"] = json!({"old-election-id": ["EMAIL"]});
    base["messaging_config"] = config;
    let options = BuildOptions {
        base_export: Some(base),
        ..Default::default()
    };
    let run = |workbook: &Workbook| {
        build(
            workbook,
            &TemplateSet::builtin().unwrap(),
            &options,
            &Sources::default(),
        )
        .unwrap()
        .export
    };
    let preserved = run(&sound());
    let id = preserved["elections"][0]["id"].as_str().unwrap();
    assert_eq!(
        preserved["messaging_config"]["channels"],
        messaging_config()["channels"]
    );
    assert_eq!(
        preserved["messaging_config"]["election_channels"],
        json!({id: ["EMAIL"]})
    );
    assert!(run(&with_messaging(&Value::Null))["messaging_config"].is_null());
    let empty = json!({"version": 1, "channels": [], "election_channels": {}});
    assert_eq!(run(&with_messaging(&empty))["messaging_config"], empty);
}

#[test]
fn messaging_rejects_bad_data_and_dangling_elections_without_account_lookup() {
    let mut bad_version = messaging_config();
    bad_version["version"] = json!(999);
    let mut duplicate = messaging_config();
    duplicate["channels"]
        .as_array_mut()
        .unwrap()
        .push(messaging_config()["channels"][0].clone());
    let mut dangling = messaging_config();
    dangling["election_channels"] = json!({"missing-election": ["SMS"]});
    let mut disabled = messaging_config();
    disabled["election_channels"] = json!({"statewide": ["WHATSAPP"]});
    let mut missing_account = messaging_config();
    missing_account["channels"][0]["account_id"] = json!("");
    for config in [
        json!("not a config"),
        bad_version,
        duplicate,
        dangling,
        disabled,
        missing_account,
    ] {
        let report = refused(&with_messaging(&config));
        assert!(
            report
                .problems
                .iter()
                .any(|problem| problem.path.contains("messaging_config")),
            "{report}"
        );
    }
    // No tenant access is available in Architect; the importer checks the account IDs.
    assert_eq!(
        built(&with_messaging(&messaging_config())).export["messaging_config"],
        messaging_config()
    );
}

#[test]
fn messaging_native_export_and_saved_plan_round_trip_with_new_election_ids() {
    use crate::election_config::{
        architect, plan_from_event::plan_from_event,
        plan_from_workbook::plan_from_workbook,
    };
    let mut export = built(&sound()).export;
    export["elections"][0]["id"] = json!("old-election-id");
    for contest in export["contests"].as_array_mut().unwrap() {
        contest["election_id"] = json!("old-election-id");
    }
    let mut config = messaging_config();
    config["election_channels"] = json!({"old-election-id": ["SMS"]});
    export["messaging_config"] = config;
    let read = plan_from_event(&export).unwrap();
    let saved = serde_json::to_value(&read.plan).unwrap();
    let plan = architect::read_plan_value(saved).unwrap().plan;
    let workbook = architect::to_workbook(&plan, &Sources::default()).unwrap();
    let reopened = plan_from_workbook(&workbook).unwrap();
    let workbook =
        architect::to_workbook(&reopened.plan, &Sources::default()).unwrap();
    let result = built(&workbook);
    let id = result.export["elections"][0]["id"].as_str().unwrap();
    assert_eq!(
        result.export["messaging_config"]["channels"],
        messaging_config()["channels"]
    );
    assert_eq!(
        result.export["messaging_config"]["election_channels"],
        json!({id: ["SMS"]})
    );
}

#[test]
fn messaging_legacy_annotation_is_not_promoted_into_operational_configuration()
{
    let mut export = built(&sound()).export;
    export["election_event"]["annotations"]["messaging:config"] =
        json!(messaging_config().to_string());
    let plan =
        crate::election_config::plan_from_event::plan_from_event(&export)
            .unwrap()
            .plan;
    let workbook = crate::election_config::architect::to_workbook(
        &plan,
        &Sources::default(),
    )
    .unwrap();
    assert!(built(&workbook).export.get("messaging_config").is_none());
}

#[test]
fn messaging_rejects_duplicate_or_ambiguous_election_references() {
    let id = built(&sound()).export["elections"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut config = messaging_config();
    config["election_channels"] = json!({"statewide": ["SMS"], id: ["EMAIL"]});
    assert!(refused(&with_messaging(&config))
        .errors()
        .any(|p| p.code == Code::ConflictingColumns));

    let mut base = built(&sound()).export;
    base["elections"][0]["id"] = json!("another-election");
    config["election_channels"] = json!({"another-election": ["SMS"]});
    let mut sheets = with_messaging(&config).sheets().to_vec();
    let elections = sheets
        .iter_mut()
        .find(|s| s.key == SHEET_ELECTIONS)
        .unwrap();
    let mut another = elections.rows[0].clone();
    another.number += 1;
    for (key, value) in &mut another.cells {
        if key == "external_id" {
            *value = json!("another-election");
        }
    }
    elections.rows.push(another);
    let error = build(
        &Workbook::new(sheets).unwrap(),
        &TemplateSet::builtin().unwrap(),
        &BuildOptions {
            base_export: Some(base),
            ..Default::default()
        },
        &Sources::default(),
    )
    .unwrap_err();
    assert!(error.errors().any(|p| p.code == Code::ConflictingColumns
        && p.path == "messaging_config.election_channels"));
}

#[test]
fn messaging_blank_parameter_keeps_base_and_template_bindings_survive() {
    let mut config = messaging_config();
    config["channels"][0]["templates"] = json!([{
        "purpose": "NOTICE", "key": "announcement", "language": "en",
        "provider_template": "election_notice", "provider_language": "en_US"
    }]);
    let mut base = built(&sound()).export;
    base["messaging_config"] = config.clone();
    let blank = with_sheet(
        "Parameters",
        vec![
            vec![text("key"), text("value")],
            vec![text("messaging_config"), Cell::Blank],
        ],
    );
    let output = build(
        &blank,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions {
            base_export: Some(base),
            ..Default::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(output.export["messaging_config"], config);
    let read = crate::election_config::plan_from_event::plan_from_event(
        &output.export,
    )
    .unwrap();
    let workbook = crate::election_config::architect::to_workbook(
        &read.plan,
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(built(&workbook).export["messaging_config"], config);
}

#[test]
fn messaging_duplicate_parameters_and_invalid_native_data_are_refused() {
    let config = messaging_config();
    let duplicate = with_sheet(
        "Parameters",
        vec![
            vec![text("key"), text("value")],
            vec![text("messaging_config"), text(&config.to_string())],
            vec![text("messaging_config"), text("null")],
        ],
    );
    assert!(refused(&duplicate)
        .errors()
        .any(|p| p.code == Code::DuplicateId && p.path == "messaging_config"));
    let mut export = built(&sound()).export;
    export["messaging_config"] = json!({"version": 999});
    let error =
        crate::election_config::plan_from_event::plan_from_event(&export)
            .unwrap_err();
    assert!(error.errors().any(|p| p.path == "messaging_config"
        && p.message.contains("UNSUPPORTED_VERSION")));
}

#[test]
fn messaging_invalid_base_is_rejected_without_a_workbook_cell_location() {
    use crate::election_config::{architect, plan_from_workbook};

    let mut base = built(&sound()).export;
    base["messaging_config"] = messaging_config();
    let templates = TemplateSet::builtin().unwrap();
    let sources = Sources::default();
    let run = |workbook: &Workbook, base: &Value| {
        build(
            workbook,
            &templates,
            &BuildOptions {
                base_export: Some(base.clone()),
                ..Default::default()
            },
            &sources,
        )
    };
    assert_eq!(
        run(&sound(), &base).unwrap().export["messaging_config"],
        messaging_config()
    );
    base["messaging_config"]["version"] = json!(999);
    let blank = with_sheet(
        "Parameters",
        vec![
            vec![text("key"), text("value")],
            vec![text("messaging_config"), Cell::Blank],
        ],
    );
    for workbook in [sound(), blank] {
        let direct = run(&workbook, &base).unwrap_err();
        let mut plan = plan_from_workbook::plan_from_workbook(&workbook)
            .unwrap()
            .plan;
        plan.base_export = Some(base.clone());
        let wizard = architect::validate_plan(&plan, &sources);
        for report in [direct, wizard] {
            let problem = report
                .errors()
                .find(|problem| problem.path == "messaging_config")
                .expect(
                    "invalid inherited configuration must stop both routes",
                );
            assert_eq!(problem.code, Code::InvalidValue);
            assert!(problem.message.contains("UNSUPPORTED_VERSION"));
            assert_eq!(problem.at, None);
        }
    }
    // An explicit replacement or clear wins even over an invalid base.
    for config in [messaging_config(), Value::Null] {
        assert_eq!(
            run(&with_messaging(&config), &base).unwrap().export
                ["messaging_config"],
            config
        );
    }
}

#[test]
fn messaging_malformed_parameter_reports_its_cell_without_echoing_input() {
    use crate::election_config::{architect, plan_from_workbook};

    let mut config = messaging_config();
    assert_eq!(
        built(&with_messaging(&config)).export["messaging_config"],
        config
    );
    let mut plan =
        plan_from_workbook::plan_from_workbook(&with_messaging(&config))
            .unwrap()
            .plan;
    // A pasted provider secret in an enum field must not leak into diagnostics.
    config["channels"][0]["channel"] = json!("synthetic-secret-do-not-echo");
    let workbook = with_messaging(&config);
    let direct = refused(&workbook);
    let read = plan_from_workbook::plan_from_workbook(&workbook).unwrap_err();
    plan.platform = workbook
        .sheets()
        .iter()
        .filter(|sheet| {
            sheet.key == crate::election_config::sheet::SHEET_PARAMETERS
        })
        .cloned()
        .collect();
    let wizard = architect::validate_plan(&plan, &Sources::default());
    for report in [direct, read, wizard] {
        let problem = report
            .errors()
            .find(|problem| problem.path == "messaging_config")
            .expect("malformed configuration must stop both routes");
        assert_eq!(problem.code, Code::InvalidValue);
        let location = problem.at.as_ref().expect("point at the supplied cell");
        assert_eq!(location.sheet, "Parameters");
        assert_eq!(location.row, Some(2));
        assert_eq!(location.column.as_deref(), Some("value"));
        assert!(!report.to_string().contains("synthetic-secret-do-not-echo"));
    }
}

#[test]
fn voter_restriction_review_rejects_pipe_election_ids_before_csv_emission() {
    let control = with_voters(vec![
        vec![
            text("username"),
            text("area.external_id"),
            text("authorized-election-ids"),
        ],
        vec![text("ada"), text("area-north"), text("statewide")],
    ]);
    assert_eq!(built(&control).voters.rows.len(), 1);
    let mut sheets = control.sheets().to_vec();
    for sheet in &mut sheets {
        for row in &mut sheet.rows {
            for (column, value) in &mut row.cells {
                if (column == "external_id" || column == "election.external_id")
                    && *value == json!("statewide")
                {
                    *value = json!("statewide|other");
                }
                if column == "authorized-election-ids" {
                    *value = json!(["statewide|other"]);
                }
            }
        }
    }
    let report = refused(&Workbook::new(sheets).unwrap());
    assert!(report.errors().any(
        |p| p.code == Code::InvalidValue && p.path.contains("external_id")
    ));
}

#[test]
fn voter_restriction_review_rejects_malformed_members_in_direct_builds() {
    for restriction in ["null", "statewide||null", "||", "[]", "{}", "true"] {
        let report = refused(&with_voters(vec![
            vec![
                text("username"),
                text("area.external_id"),
                text("authorized-election-ids"),
            ],
            vec![text("ada"), text("area-north"), text(restriction)],
        ]));
        assert!(
            report.errors().any(|p| p.code == Code::InvalidValue
                && p.path.contains("authorized-election-ids")),
            "{restriction}: {report}"
        );
    }
}

#[test]
fn masked_scanovate_settings_are_refused_in_whole_realms_and_standalone_patches(
) {
    for key in [
        "keycloak_event_realm",
        "keycloak_event_realm.authenticatorConfig",
    ] {
        let configs = json!([{"alias": "custom-enrollment", "config": {
            "liveness-secret": "*****", "future-setting": "synthetic-do-not-print"
        }}]);
        let value = if key == "keycloak_event_realm" {
            json!({"authenticatorConfig": configs})
        } else {
            configs
        };
        let workbook = with_sheet(
            "Parameters",
            vec![
                vec![text("key"), text("value")],
                vec![text(key), text(&value.to_string())],
            ],
        );
        let report = refused(&workbook);
        assert!(report.problems.iter().any(|problem| problem.id.as_deref()
            == Some("file.masked-integration-secret")));
        assert!(!report.to_string().contains("synthetic-do-not-print"));
    }
}

#[test]
fn explicit_scanovate_overrides_survive_the_preset_and_id_rewrite() {
    let config = json!([{"alias": "scanovate-registration", "config": {
        "liveness-secret": "synthetic-source-event",
        "face-match-url": "https://match.example.test/source-event",
        "document-liveness-min-probability": "0.91", "future-setting": "source-event"
    }}]);
    let workbook = with_sheet(
        "Parameters",
        vec![
            vec![text("key"), text("value")],
            vec![text("auth_type"), text("biometric_authentication")],
            vec![
                text("keycloak_event_realm.authenticatorConfig"),
                text(&config.to_string()),
            ],
        ],
    );
    let bundle = with_options(
        &workbook,
        BuildOptions {
            base_export: Some(
                json!({"keycloak_event_realm": biometric_realm(),
            "election_event": {"id": "source-event"}}),
            ),
            ..BuildOptions::default()
        },
    );
    let installed = bundle.export["keycloak_event_realm"]
        ["authenticatorConfig"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["alias"] == "scanovate-registration")
        .unwrap();
    for (key, expected) in config[0]["config"].as_object().unwrap() {
        assert_eq!(&installed["config"][key], expected);
    }
}

#[test]
fn build_options_debug_does_not_disclose_base_realm_credentials() {
    let secret = "synthetic-build-options-credential";
    let options = BuildOptions {
        base_export: Some(json!({"keycloak_event_realm": {
            "authenticatorConfig": [{"config": {"liveness-secret": secret}}]
        }})),
        ..BuildOptions::default()
    };
    assert_eq!(
        options.base_export.as_ref().unwrap()["keycloak_event_realm"]
            ["authenticatorConfig"][0]["config"]["liveness-secret"],
        secret
    );
    for diagnostic in [format!("{options:?}"), format!("{options:#?}")] {
        assert!(diagnostic.contains("BuildOptions"));
        assert!(!diagnostic.contains(secret));
        assert!(!diagnostic.contains("liveness-secret"));
    }
}

// -- ballot identity ------------------------------------------------------

/// The sound document with its event row replaced by `extra` columns.
fn with_event_columns(extra: Vec<(&str, Cell)>) -> Workbook {
    let mut headers =
        vec![text("external_id"), text("presentation.i18n.en.name")];
    let mut values = vec![text("union-2027"), text("Union Election 2027")];
    for (header, value) in extra {
        headers.push(text(header));
        values.push(value);
    }
    with_sheet("ElectionEvent", vec![headers, values])
}

fn ballot_identity_parameter(value: Cell) -> Vec<Vec<Cell>> {
    vec![
        vec![text("type"), text("key"), text("value")],
        vec![
            text("event"),
            text("election_event.presentation.ballot_identity"),
            value,
        ],
    ]
}

fn event_presentation(bundle: &Bundle) -> &Value {
    &bundle.export["election_event"]["presentation"]
}

#[test]
fn an_event_that_says_nothing_about_ballot_identity_is_pseudonymous() {
    let bundle = built(&sound());
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("pseudonym"));
    // The default joins the platform's others rather than replacing them.
    assert_eq!(presentation["otp"], json!("disabled"));
    assert_eq!(presentation["elections_order"], json!("custom"));
    assert_eq!(
        presentation["i18n"]["en"]["name"],
        json!("Union Election 2027")
    );
}

#[test]
fn an_explicit_ballot_identity_column_is_kept() {
    let bundle = built(&with_event_columns(vec![(
        "presentation.ballot_identity",
        text("voter-id"),
    )]));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
}

#[test]
fn a_ballot_identity_in_the_event_presentation_json_is_kept() {
    let bundle = built(&with_event_columns(vec![(
        "presentation",
        text(r#"{"ballot_identity": "voter-id", "theme": "dark"}"#),
    )]));
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["theme"], json!("dark"));
    assert_eq!(presentation["otp"], json!("disabled"));
}

#[test]
fn an_event_presentation_json_without_ballot_identity_is_pseudonymous() {
    let bundle = built(&with_event_columns(vec![(
        "presentation",
        text(r#"{"theme": "dark"}"#),
    )]));
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("pseudonym"));
    assert_eq!(presentation["theme"], json!("dark"));
}

#[test]
fn a_blank_or_null_ballot_identity_in_the_event_json_is_pseudonymous() {
    for json_cell in [
        r#"{"ballot_identity": ""}"#,
        r#"{"ballot_identity": "   "}"#,
        r#"{"ballot_identity": null}"#,
    ] {
        let bundle =
            built(&with_event_columns(vec![("presentation", text(json_cell))]));
        assert_eq!(
            event_presentation(&bundle)["ballot_identity"],
            json!("pseudonym"),
            "{json_cell}"
        );
    }
}

#[test]
fn a_ballot_identity_parameter_is_kept() {
    let bundle = built(&with_sheet(
        "Parameters",
        ballot_identity_parameter(text("voter-id")),
    ));
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["otp"], json!("disabled"));
}

#[test]
fn a_ballot_identity_parameter_outranks_the_event_row() {
    // Parameters patch the event last, as every other dotted parameter does.
    let mut workbook = with_event_columns(vec![(
        "presentation",
        text(r#"{"ballot_identity": "pseudonym", "theme": "dark"}"#),
    )]);
    let mut sheets: Vec<Sheet> = workbook.sheets().to_vec();
    sheets.push(
        Sheet::from_grid(
            "Parameters",
            &ballot_identity_parameter(text("voter-id")),
        )
        .unwrap(),
    );
    workbook = Workbook::new(sheets).unwrap();
    let bundle = built(&workbook);
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["theme"], json!("dark"));
}

#[test]
fn a_blank_ballot_identity_parameter_leaves_the_default() {
    for value in [Cell::Blank, text(""), text("  "), text("null")] {
        let bundle = built(&with_sheet(
            "Parameters",
            ballot_identity_parameter(value.clone()),
        ));
        assert_eq!(
            event_presentation(&bundle)["ballot_identity"],
            json!("pseudonym"),
            "{value:?}"
        );
    }
}

#[test]
fn a_blank_ballot_identity_parameter_does_not_undo_the_event_row() {
    let mut sheets: Vec<Sheet> = with_event_columns(vec![(
        "presentation.ballot_identity",
        text("voter-id"),
    )])
    .sheets()
    .to_vec();
    sheets.retain(|sheet| sheet.name != "Parameters");
    sheets.push(
        Sheet::from_grid("Parameters", &ballot_identity_parameter(text("")))
            .unwrap(),
    );
    let bundle = built(&Workbook::new(sheets).unwrap());
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
}

#[test]
fn a_base_export_keeps_its_ballot_identity() {
    // An event reopened in Architect carries its presentation through the base
    // export; its identity mode is immutable and must survive a rebuild.
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &sound(),
        &templates,
        &BuildOptions {
            base_export: Some(json!({
                "election_event": {"presentation": {
                    "ballot_identity": "voter-id",
                    "a_new_field": "from the base",
                }},
            })),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["a_new_field"], json!("from the base"));
    assert_eq!(presentation["otp"], json!("disabled"));
}

// -- ballot identity of an existing event ---------------------------------

/// The sound document built over `base`.
fn built_on(workbook: &Workbook, base: Value) -> Bundle {
    let templates = TemplateSet::builtin().unwrap();
    build(
        workbook,
        &templates,
        &BuildOptions {
            base_export: Some(base),
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap_or_else(|report| panic!("expected a clean build, got:\n{report}"))
}

/// An event exported before `ballot_identity` existed.
fn legacy_base() -> Value {
    json!({"election_event": {"presentation": {"theme": "legacy"}}})
}

#[test]
fn a_legacy_event_without_ballot_identity_stays_voter_id() {
    // The platform has always read an absent mode as voter-id, and identity
    // is immutable: the rebuild writes that mode out instead of changing it.
    let bundle = built_on(&sound(), legacy_base());
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["theme"], json!("legacy"));
    assert_eq!(presentation["otp"], json!("disabled"));
}

#[test]
fn a_legacy_event_with_a_blank_or_null_ballot_identity_stays_voter_id() {
    for named in [json!(null), json!(""), json!("  ")] {
        let base = json!({"election_event": {"presentation": {
            "ballot_identity": named,
        }}});
        assert_eq!(
            event_presentation(&built_on(&sound(), base))["ballot_identity"],
            json!("voter-id"),
            "{named}"
        );
    }
}

#[test]
fn an_existing_event_row_with_no_presentation_stays_voter_id() {
    // Only scrubbed fields: still an event row, so still an existing event.
    let base = json!({"election_event": {"id": "event-uuid"}});
    assert_eq!(
        event_presentation(&built_on(&sound(), base))["ballot_identity"],
        json!("voter-id")
    );
}

#[test]
fn a_base_export_without_an_event_row_is_a_new_configuration() {
    let bundle = built_on(&sound(), json!({"version": "v11.0.0"}));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("pseudonym")
    );
}

#[test]
fn an_explicit_ballot_identity_column_outranks_a_legacy_event() {
    let workbook = with_event_columns(vec![(
        "presentation.ballot_identity",
        text("pseudonym"),
    )]);
    assert_eq!(
        event_presentation(&built_on(&workbook, legacy_base()))
            ["ballot_identity"],
        json!("pseudonym")
    );
}

#[test]
fn an_explicit_ballot_identity_parameter_outranks_the_base_event() {
    let workbook =
        with_sheet("Parameters", ballot_identity_parameter(text("pseudonym")));
    for base in [
        legacy_base(),
        json!({"election_event": {"presentation": {
            "ballot_identity": "voter-id",
        }}}),
    ] {
        assert_eq!(
            event_presentation(&built_on(&workbook, base.clone()))
                ["ballot_identity"],
            json!("pseudonym"),
            "{base}"
        );
    }
}

#[test]
fn a_blank_or_null_parameter_keeps_an_existing_events_mode() {
    // A parameter that names no mode is not a change of mode: neither a
    // pseudonymous event nor a legacy one moves.
    for value in [Cell::Blank, text("null")] {
        let workbook =
            with_sheet("Parameters", ballot_identity_parameter(value.clone()));
        for (base, expected) in [
            (
                json!({"election_event": {"presentation": {
                    "ballot_identity": "pseudonym",
                }}}),
                "pseudonym",
            ),
            (legacy_base(), "voter-id"),
        ] {
            assert_eq!(
                event_presentation(&built_on(&workbook, base))
                    ["ballot_identity"],
                json!(expected),
                "{value:?}"
            );
        }
    }
}

// -- contest encryption policy --------------------------------------------

/// The policy every ballot style of `bundle` carries, as the publication
/// builder writes it.
fn ballot_style_policies(
    bundle: &Bundle,
) -> Vec<Option<crate::ballot::ContestEncryptionPolicy>> {
    use crate::election_config::preview::{
        preview_publication, PreviewOptions,
    };
    let preview = preview_publication(bundle, &PreviewOptions::default())
        .unwrap_or_else(|report| panic!("expected a preview, got:\n{report}"));
    assert!(!preview.ballot_styles.is_empty());
    preview
        .ballot_styles
        .iter()
        .map(|style| {
            style.election_event_presentation.as_ref().and_then(
                |presentation| presentation.contest_encryption_policy.clone(),
            )
        })
        .collect()
}

#[test]
fn an_event_that_names_no_contest_encryption_policy_encrypts_contests_apart() {
    use crate::ballot::ContestEncryptionPolicy;

    let bundle = built(&sound());
    assert_eq!(
        event_presentation(&bundle)["contest_encryption_policy"],
        json!("single-contest")
    );
    assert!(
        ballot_style_policies(&bundle)
            .iter()
            .all(|policy| *policy
                == Some(ContestEncryptionPolicy::SINGLE_CONTEST))
    );
}

#[test]
fn a_multiple_contests_policy_in_a_continued_presentation_reaches_every_ballot_style(
) {
    use crate::ballot::ContestEncryptionPolicy;

    // A workbook carries a presentation longer than a cell can hold in
    // `presentation` and the `presentation+` columns after it.
    let whole = r#"{"theme": "dark", "contest_encryption_policy": "multiple-contests"}"#;
    let (head, tail) = whole.split_at(whole.find("multiple").unwrap());
    let bundle = built(&with_event_columns(vec![
        ("presentation", text(head)),
        ("presentation+", text(tail)),
    ]));

    let presentation = event_presentation(&bundle);
    assert_eq!(
        presentation["contest_encryption_policy"],
        json!("multiple-contests")
    );
    assert_eq!(presentation["theme"], json!("dark"));
    assert!(ballot_style_policies(&bundle)
        .iter()
        .all(|policy| *policy
            == Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS)));
}

// -- what a pseudonymous default brings with it ---------------------------

#[test]
fn a_pseudonymous_default_brings_what_the_platform_requires() {
    let presentation = event_presentation(&built(&sound())).clone();
    assert_eq!(presentation["ballot_identity"], json!("pseudonym"));
    assert_eq!(
        presentation["receipts"]["policy"],
        json!("signed-by-ballot-box")
    );
    assert_eq!(
        presentation["voter_signing_policy"],
        json!("with-signature")
    );
    assert_eq!(presentation["network_data_policy"], json!("do-not-store"));
}

#[test]
fn a_pseudonymous_default_keeps_the_authors_receipt_settings() {
    let bundle = built(&with_event_columns(vec![
        (
            "presentation.receipts.checks_period_policy",
            text("enabled"),
        ),
        ("presentation.network_data_policy", text("forensic-store")),
    ]));
    let presentation = event_presentation(&bundle);
    assert_eq!(
        presentation["receipts"]["policy"],
        json!("signed-by-ballot-box")
    );
    assert_eq!(
        presentation["receipts"]["checks_period_policy"],
        json!("enabled")
    );
    assert_eq!(presentation["network_data_policy"], json!("forensic-store"));
}

#[test]
fn an_explicit_or_existing_mode_gets_no_receipt_policy() {
    for bundle in [
        built(&with_event_columns(vec![(
            "presentation.ballot_identity",
            text("voter-id"),
        )])),
        built_on(&sound(), legacy_base()),
    ] {
        assert_eq!(
            event_presentation(&bundle)["receipts"]["policy"],
            Value::Null
        );
    }
}

#[test]
fn a_new_reconciled_event_defaults_to_voter_id() {
    let bundle = built(&with_event_columns(vec![(
        "annotations.datafix:id",
        text("external-event"),
    )]));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
}

#[test]
fn an_explicit_pseudonym_gets_what_the_platform_requires() {
    let bundle = built(&with_event_columns(vec![(
        "presentation.ballot_identity",
        text("pseudonym"),
    )]));
    assert_eq!(
        event_presentation(&bundle)["receipts"]["policy"],
        json!("signed-by-ballot-box")
    );
}

#[test]
fn a_new_telephone_event_defaults_to_voter_id() {
    // A telephone vote cannot carry a voter signature, so the platform never
    // publishes a pseudonymous event with the channel on.
    let bundle = built(&with_event_columns(vec![(
        "voting_channels.telephone",
        text("true"),
    )]));
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["receipts"]["policy"], Value::Null);
}

#[test]
fn an_explicit_mode_outranks_the_telephone_default() {
    let bundle = built(&with_event_columns(vec![
        ("voting_channels.telephone", text("true")),
        ("presentation.ballot_identity", text("pseudonym")),
    ]));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("pseudonym")
    );
}

#[test]
fn a_new_event_with_a_telephone_election_defaults_to_voter_id() {
    let bundle = built(&with_sheet(
        "Elections",
        vec![
            vec![
                text("external_id"),
                text("presentation.i18n.en.name"),
                text("voting_channels.telephone"),
            ],
            vec![text("statewide"), text("Statewide Officers"), text("true")],
        ],
    ));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
}

#[test]
fn an_existing_pseudonymous_event_keeps_its_own_settings() {
    // Nothing is filled in on an event that already exists, even one that
    // lacks what a pseudonym requires: that is the validator's to report.
    let base = json!({"election_event": {"presentation": {
        "ballot_identity": "pseudonym",
        "receipts": {"checks_period_policy": "enabled"},
    }}});
    let bundle = built_on(&sound(), base);
    let presentation = event_presentation(&bundle);
    assert_eq!(presentation["ballot_identity"], json!("pseudonym"));
    assert_eq!(presentation["receipts"]["policy"], Value::Null);
    assert_eq!(
        presentation["receipts"]["checks_period_policy"],
        json!("enabled")
    );
    assert_eq!(presentation["network_data_policy"], Value::Null);
}

#[test]
fn a_legacy_default_is_reported() {
    let bundle = built_on(&sound(), legacy_base());
    assert!(
        bundle.warnings.problems.iter().any(|problem| problem.path
            == "election_event.presentation.ballot_identity"),
        "{}",
        bundle.warnings
    );
    // A named mode, or a new configuration, says nothing.
    for bundle in [
        built(&sound()),
        built_on(
            &sound(),
            json!({"election_event": {"presentation": {
                "ballot_identity": "voter-id",
            }}}),
        ),
    ] {
        assert!(!bundle.warnings.problems.iter().any(|problem| problem.path
            == "election_event.presentation.ballot_identity"));
    }
}

#[test]
fn a_telephone_channel_written_as_text_still_means_voter_id() {
    let bundle = built(&with_sheet(
        "Elections",
        vec![
            vec![
                text("external_id"),
                text("presentation.i18n.en.name"),
                text("voting_channels"),
            ],
            vec![
                text("statewide"),
                text("Statewide Officers"),
                text(r#"{"telephone": "true"}"#),
            ],
        ],
    ));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
}

/// The marker a workbook written from a reopened event carries beside its
/// realm (`keycloak_event_realm_source_event_id`).
fn with_source_event_marker(extra: Option<(&str, &str)>) -> Workbook {
    let mut grid = vec![
        vec![text("type"), text("key"), text("value")],
        vec![
            text("settings"),
            text("keycloak_event_realm_source_event_id"),
            text("3f6b9f52-0000-4000-8000-000000000001"),
        ],
    ];
    if let Some((key, value)) = extra {
        grid.push(vec![text("event"), text(key), text(value)]);
    }
    with_sheet("Parameters", grid)
}

#[test]
fn a_workbook_from_an_existing_event_without_a_mode_stays_voter_id() {
    // Written before the plan stated its mode: no base export, no column,
    // but the event it came from is named beside its realm.
    let bundle = built(&with_source_event_marker(None));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("voter-id")
    );
    assert_eq!(
        event_presentation(&bundle)["receipts"]["policy"],
        Value::Null
    );
    assert!(bundle
        .warnings
        .problems
        .iter()
        .any(|problem| problem.path
            == "election_event.presentation.ballot_identity"));
}

#[test]
fn a_mode_named_beside_the_source_event_marker_is_kept() {
    let bundle = built(&with_source_event_marker(Some((
        "election_event.presentation.ballot_identity",
        "pseudonym",
    ))));
    assert_eq!(
        event_presentation(&bundle)["ballot_identity"],
        json!("pseudonym")
    );
}

#[test]
fn a_new_event_with_no_presentation_gets_complete_pseudonym_defaults() {
    let mut event = Map::new();
    assert_eq!(
        default_ballot_identity(&mut event, EventOrigin::New, &json!([])),
        IdentityDefault::Kept,
    );
    assert_eq!(
        event["presentation"],
        json!({
            "ballot_identity": "pseudonym",
            "voter_signing_policy": "with-signature",
            "network_data_policy": "do-not-store",
            "receipts": {"policy": "signed-by-ballot-box"},
        }),
    );
}

#[test]
fn a_null_presentation_is_defaulted_but_a_malformed_one_is_not_replaced() {
    let mut event = Map::from_iter([("presentation".to_string(), Value::Null)]);
    assert_eq!(
        default_ballot_identity(
            &mut event,
            EventOrigin::Existing(None),
            &json!([]),
        ),
        IdentityDefault::LegacyVoterId,
    );
    assert_eq!(
        event["presentation"],
        json!({"ballot_identity": "voter-id"})
    );

    event.insert("presentation".to_string(), json!("not an object"));
    assert_eq!(
        default_ballot_identity(&mut event, EventOrigin::New, &json!([])),
        IdentityDefault::Kept,
    );
    assert_eq!(event["presentation"], json!("not an object"));
}

#[test]
fn null_receipts_get_a_default_but_malformed_receipts_are_left_for_validation()
{
    for (receipts, expected) in [
        (Value::Null, json!({"policy": "signed-by-ballot-box"})),
        (json!("not an object"), json!("not an object")),
    ] {
        let mut event = Map::from_iter([(
            "presentation".to_string(),
            json!({"receipts": receipts}),
        )]);
        default_ballot_identity(&mut event, EventOrigin::New, &json!([]));
        assert_eq!(event["presentation"]["receipts"], expected);
    }
}

/// An event whose page names an image on the Internet builds, with a warning:
/// a site with no Internet would show an empty space there.
#[test]
fn an_internet_image_is_a_warning() {
    let address = "https://images.example.org/seal.svg";
    let event = |logo: &str| {
        with_sheet(
            "ElectionEvent",
            vec![
                vec![
                    text("external_id"),
                    text("presentation.i18n.en.name"),
                    text("presentation.logo_url"),
                ],
                vec![
                    text("union-2027"),
                    text("Union Election 2027"),
                    text(logo),
                ],
            ],
        )
    };
    let warned: Vec<_> = built(&event(address))
        .warnings
        .problems
        .into_iter()
        .filter(|p| p.id.as_deref() == Some("page.internet-image"))
        .collect();
    assert_eq!(warned.len(), 1);
    assert_eq!(warned[0].details["address"], address);

    let embedded = "data:image/png;base64,iVBORw0KGgo=";
    assert!(!built(&event(embedded))
        .warnings
        .problems
        .iter()
        .any(|p| p.id.as_deref() == Some("page.internet-image")));
}
