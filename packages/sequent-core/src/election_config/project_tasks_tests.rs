// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::election_config::paths::Cell;
use crate::election_config::sheet::{Sheet, Workbook};
use serde_json::json;

fn task(id: &str, start: &str, end: &str) -> ProjectTask {
    ProjectTask {
        id: id.into(),
        kind: ProjectTaskKind::Task,
        title: format!("Task {id}"),
        start: start.into(),
        end: Some(end.into()),
    }
}

fn milestone(id: &str, at: &str) -> ProjectTask {
    ProjectTask {
        id: id.into(),
        kind: ProjectTaskKind::Milestone,
        title: format!("Milestone {id}"),
        start: at.into(),
        end: None,
    }
}

fn sound() -> Vec<ProjectTask> {
    vec![
        task(
            "train-staff",
            "2027-02-01T09:00:00+01:00",
            "2027-02-03T17:00:00+01:00",
        ),
        milestone("go-live", "2027-03-01T00:00:00Z"),
    ]
}

fn ids(problems: &[Problem]) -> Vec<&str> {
    problems.iter().filter_map(|p| p.id.as_deref()).collect()
}

fn workbook_of(grid: Vec<Vec<Cell>>) -> Workbook {
    Workbook::new(vec![Sheet::from_grid("Project Tasks", &grid).unwrap()])
        .unwrap()
}

fn header() -> Vec<Cell> {
    COLUMNS.iter().map(|c| Cell::text(*c)).collect()
}

fn texts(cells: &[&str]) -> Vec<Cell> {
    cells.iter().map(|c| Cell::text(*c)).collect()
}

// -- the rule set -------------------------------------------------------------

#[test]
fn a_sound_list_and_an_empty_one_are_valid() {
    assert!(validate(&sound(), "project_tasks").is_empty());
    assert!(validate(&[], "project_tasks").is_empty());
}

#[test]
fn ids_are_lowercase_ascii_letters_digits_and_dashes_up_to_64() {
    let longest = "x".repeat(64);
    let too_long = "x".repeat(65);
    for good in ["a", "0", "kick-off-2027", longest.as_str()] {
        assert!(is_valid_id(good), "{good}");
    }
    for bad in [
        "",
        "Kickoff",
        "kick_off",
        "kick off",
        "kick.off",
        "é",
        too_long.as_str(),
    ] {
        assert!(!is_valid_id(bad), "{bad}");
        let entry = ProjectTask {
            title: "Go live".into(),
            ..milestone(bad, "2027-03-01T00:00:00Z")
        };
        let problems = validate(&[entry], "project_tasks");
        assert_eq!(ids(&problems), ["project-tasks.bad-id"], "{bad}");
        assert_eq!(problems[0].path, "project_tasks[0].id");
    }
}

#[test]
fn ids_are_unique() {
    let mut tasks = sound();
    tasks.push(milestone("go-live", "2027-04-01T00:00:00Z"));
    let problems = validate(&tasks, "project_tasks");
    assert_eq!(ids(&problems), ["project-tasks.duplicate-id"]);
    assert_eq!(problems[0].path, "project_tasks[2].id");
    assert_eq!(problems[0].code, Code::DuplicateId);
}

#[test]
fn times_need_rfc3339_with_an_offset() {
    for bad in [
        "",
        "2027-03-01",
        "2027-03-01T09:00:00",
        "2027-03-01 09:00",
        "01/03/2027",
        "tomorrow",
    ] {
        let problems = validate(&[milestone("m", bad)], "p");
        assert_eq!(ids(&problems), ["project-tasks.bad-start"], "{bad:?}");
    }
    for good in [
        "2027-03-01T09:00:00Z",
        "2027-03-01T09:00:00+05:30",
        "2027-03-01T09:00:00.250-03:00",
    ] {
        assert!(validate(&[milestone("m", good)], "p").is_empty(), "{good}");
    }
    let problems =
        validate(&[task("t", "2027-03-01T09:00:00Z", "2027-03-02")], "p");
    assert_eq!(ids(&problems), ["project-tasks.bad-end"]);
}

#[test]
fn workbook_task_years_match_projects_inclusive_bounds() {
    for valid in ["1900-01-01T00:00:00+08:00", "2200-12-31T23:59:59-08:00"] {
        assert!(
            validate(&[milestone("m", valid)], "p").is_empty(),
            "{valid}"
        );
    }
    for invalid in ["1899-12-31T23:59:59-08:00", "2201-01-01T00:00:00+08:00"] {
        assert_eq!(
            ids(&validate(&[milestone("m", invalid)], "p")),
            ["project-tasks.bad-start"]
        );
    }
    assert_eq!(
        ids(&validate(
            &[task("t", "2199-01-01T00:00:00Z", "2201-01-01T00:00:00Z")],
            "p"
        )),
        ["project-tasks.bad-end"]
    );
}

#[test]
fn a_task_ends_strictly_after_it_starts_and_a_milestone_has_no_end() {
    let same = task("t", "2027-03-01T09:00:00Z", "2027-03-01T10:00:00+01:00");
    assert_eq!(
        ids(&validate(&[same], "p")),
        ["project-tasks.not-after-start"],
        "the same instant in another offset is zero duration"
    );
    let backwards = task("t", "2027-03-02T09:00:00Z", "2027-03-01T09:00:00Z");
    assert_eq!(
        ids(&validate(&[backwards], "p")),
        ["project-tasks.not-after-start"]
    );

    let mut open = task("t", "2027-03-01T09:00:00Z", "x");
    open.end = None;
    assert_eq!(
        ids(&validate(&[open], "p")),
        ["project-tasks.task-without-end"]
    );

    let mut ended = milestone("m", "2027-03-01T09:00:00Z");
    ended.end = Some("2027-03-02T09:00:00Z".into());
    assert_eq!(
        ids(&validate(&[ended], "p")),
        ["project-tasks.milestone-with-end"]
    );
}

#[test]
fn titles_are_required_bounded_and_clean() {
    let titled = |title: &str| ProjectTask {
        title: title.into(),
        ..milestone("m", "2027-03-01T09:00:00Z")
    };
    assert_eq!(
        ids(&validate(&[titled("")], "p")),
        ["project-tasks.no-title"]
    );
    assert!(validate(&[titled(&"é".repeat(MAX_TITLE_CHARS))], "p").is_empty());
    assert_eq!(
        ids(&validate(&[titled(&"é".repeat(MAX_TITLE_CHARS + 1))], "p")),
        ["project-tasks.title-too-long"]
    );
    for bad in [" padded", "padded ", "line\nbreak", "tab\there"] {
        assert_eq!(
            ids(&validate(&[titled(bad)], "p")),
            ["project-tasks.bad-title"],
            "{bad:?}"
        );
    }
}

#[test]
fn the_count_is_bounded() {
    let many: Vec<_> = (0..=MAX_TASKS)
        .map(|i| milestone(&format!("m-{i}"), "2027-03-01T09:00:00Z"))
        .collect();
    let problems = validate(&many, "project_tasks");
    assert_eq!(ids(&problems), ["project-tasks.too-many"]);
    assert_eq!(problems[0].path, "project_tasks");
    assert!(validate(&many[..MAX_TASKS], "project_tasks").is_empty());
}

// -- the workbook ---------------------------------------------------------------

#[test]
fn no_tab_is_no_plan_and_a_header_only_tab_is_an_explicit_empty_one() {
    let none = Workbook::new(vec![]).unwrap();
    assert_eq!(from_workbook(&none).unwrap(), None);
    assert_eq!(
        from_workbook(&workbook_of(vec![header()])).unwrap(),
        Some(vec![])
    );
}

#[test]
fn blank_or_incomplete_project_tasks_tabs_are_not_explicit_removals() {
    for grid in [vec![], vec![vec![Cell::Blank]], vec![texts(&["id"])]] {
        let problems = from_workbook(&workbook_of(grid)).unwrap_err();
        assert!(ids(&problems).contains(&"project-tasks.required-column"));
    }
}

#[test]
fn unheaded_data_cannot_disappear_into_an_empty_plan() {
    let mut with_gap = header();
    with_gap.insert(1, Cell::Blank);
    for (headers, row) in [
        (with_gap, vec![Cell::Blank, Cell::text("orphan")]),
        (
            header(),
            vec![
                Cell::Blank,
                Cell::Blank,
                Cell::Blank,
                Cell::Blank,
                Cell::Blank,
                Cell::text("orphan"),
            ],
        ),
    ] {
        let failure =
            Sheet::from_grid(SHEET_NAME, &[headers, row]).unwrap_err();
        assert_eq!(failure.id.as_deref(), Some("project-tasks.unheaded-data"));
    }
}

#[test]
fn the_tab_reads_back_exactly_what_was_written() {
    for tasks in [sound(), Vec::new()] {
        let sheet = sheet(&tasks);
        assert_eq!(sheet.name, SHEET_NAME);
        assert_eq!(sheet.key, SHEET_PROJECT_TASKS);
        assert_eq!(sheet.headers, COLUMNS);
        let workbook = Workbook::new(vec![sheet]).unwrap();
        assert_eq!(from_workbook(&workbook).unwrap(), Some(tasks));
    }
}

#[test]
fn the_tab_is_found_by_its_normalised_name() {
    let workbook = workbook_of(vec![
        header(),
        texts(&[
            "go-live",
            "milestone",
            "Go live",
            "2027-03-01T00:00:00Z",
            "",
        ]),
    ]);
    assert_eq!(from_workbook(&workbook).unwrap().unwrap()[0].id, "go-live");
}

#[test]
fn an_unknown_column_is_refused_rather_than_ignored() {
    let mut headers = header();
    headers.push(Cell::text("ends"));
    let problems = from_workbook(&workbook_of(vec![headers])).unwrap_err();
    assert_eq!(ids(&problems), ["project-tasks.unknown-column"]);
    assert_eq!(
        problems[0].at.as_ref().and_then(|at| at.column.as_deref()),
        Some("ends")
    );
}

#[test]
fn every_bad_row_is_reported_at_its_cell_and_none_is_skipped() {
    let workbook = workbook_of(vec![
        header(),
        texts(&[
            "ok",
            "task",
            "Fine",
            "2027-03-01T09:00:00Z",
            "2027-03-02T09:00:00Z",
        ]),
        texts(&[
            "meeting",
            "meeting",
            "Not a kind",
            "2027-03-01T09:00:00Z",
            "",
        ]),
        texts(&["ok", "milestone", "Duplicate", "2027-03-01T09:00:00Z", ""]),
        texts(&[
            "late",
            "task",
            "Backwards",
            "2027-03-02T09:00:00Z",
            "2027-03-01T09:00:00Z",
        ]),
        texts(&["", "milestone", "", "", ""]),
    ]);
    let problems = from_workbook(&workbook).unwrap_err();
    let located: Vec<(Option<usize>, Option<&str>, &str)> = problems
        .iter()
        .map(|p| {
            let at = p.at.as_ref().unwrap();
            (at.row, at.column.as_deref(), p.id.as_deref().unwrap())
        })
        .collect();
    for expected in [
        (Some(3), Some("kind"), "project-tasks.bad-kind"),
        (Some(4), Some("id"), "project-tasks.duplicate-id"),
        (Some(5), Some("end"), "project-tasks.not-after-start"),
        (Some(6), Some("id"), "project-tasks.bad-id"),
        (Some(6), Some("title"), "project-tasks.no-title"),
        (Some(6), Some("start"), "project-tasks.bad-start"),
    ] {
        assert!(located.contains(&expected), "{expected:?} in {located:?}");
    }
}

// -- the plan document ----------------------------------------------------------

#[test]
fn a_plan_documents_key_follows_the_same_policy_as_the_tab() {
    assert_eq!(from_plan_value(&json!({})).unwrap(), None);
    assert_eq!(
        from_plan_value(&json!({"project_tasks": null})).unwrap(),
        None
    );
    assert_eq!(
        from_plan_value(&json!({"project_tasks": []})).unwrap(),
        Some(vec![])
    );
    assert_eq!(
        from_plan_value(&json!({"project_tasks": sound()})).unwrap(),
        Some(sound())
    );

    let bad = json!({"project_tasks": [
        {"id": "Bad", "kind": "milestone", "title": "x", "start": "2027-03-01T00:00:00Z"}
    ]});
    assert_eq!(
        ids(&from_plan_value(&bad).unwrap_err()),
        ["project-tasks.bad-id"]
    );
    for unreadable in [
        json!({"project_tasks": {}}),
        json!({"project_tasks": [{"id": "a", "kind": "phase", "title": "x", "start": "2027-03-01T00:00:00Z"}]}),
        json!({"project_tasks": [{"id": "a", "kind": "milestone", "title": "x", "start": "2027-03-01T00:00:00Z", "owner": "me"}]}),
        json!({"project_tasks": [{"id": "a", "kind": "milestone", "title": "x"}]}),
    ] {
        assert_eq!(
            ids(&from_plan_value(&unreadable).unwrap_err()),
            ["project-tasks.unreadable"],
            "{unreadable}"
        );
    }
}

// -- the package member ---------------------------------------------------------

#[test]
fn the_member_is_typed_json_and_reads_back_strictly() {
    let bytes = member_bytes(&sound());
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        value,
        json!({
            "version": 1,
            "tasks": [
                {"id": "train-staff", "kind": "task", "title": "Task train-staff",
                 "start": "2027-02-01T09:00:00+01:00", "end": "2027-02-03T17:00:00+01:00"},
                {"id": "go-live", "kind": "milestone", "title": "Milestone go-live",
                 "start": "2027-03-01T00:00:00Z"}
            ]
        })
    );
    assert!(bytes.ends_with(b"}\n"));
    assert_eq!(
        parse_member(&bytes).unwrap(),
        ProjectTasksDocument::new(&sound())
    );

    let empty = member_bytes(&[]);
    assert_eq!(
        serde_json::from_slice::<Value>(&empty).unwrap(),
        json!({"version": 1, "tasks": []})
    );
    assert!(parse_member(&empty).unwrap().tasks.is_empty());
}

#[test]
fn a_member_a_reader_should_not_trust_is_refused() {
    let refused = |value: Value| {
        parse_member(&serde_json::to_vec(&value).unwrap()).unwrap_err()
    };
    assert_eq!(
        refused(json!({"version": 2, "tasks": []})).code,
        Code::IncompatibleVersion
    );
    assert_eq!(refused(json!({"version": 1})).code, Code::Unreadable);
    assert_eq!(
        refused(json!({"version": 1, "tasks": [], "extra": true})).code,
        Code::Unreadable
    );
    let duplicate = json!({"version": 1, "tasks": [
        milestone("a", "2027-03-01T00:00:00Z"),
        milestone("a", "2027-03-02T00:00:00Z"),
    ]});
    assert_eq!(refused(duplicate).code, Code::DuplicateId);

    let oversized = vec![b' '; MAX_MEMBER_BYTES + 1];
    assert!(parse_member(&oversized)
        .unwrap_err()
        .message
        .contains("larger"));
}

#[test]
fn the_largest_valid_document_fits_the_member_bound() {
    let longest: Vec<_> = (0..MAX_TASKS)
        .map(|i| ProjectTask {
            id: format!("{i:0>64}"),
            kind: ProjectTaskKind::Task,
            title: "x".repeat(MAX_TITLE_CHARS),
            start: "2027-03-01T09:00:00.000000000+05:30".into(),
            end: Some("2027-03-02T09:00:00.000000000+05:30".into()),
        })
        .collect();
    assert!(validate(&longest, "p").is_empty());
    let bytes = member_bytes(&longest);
    assert!(bytes.len() <= MAX_MEMBER_BYTES, "{}", bytes.len());
    assert!(parse_member(&bytes).is_ok());
}

#[test]
fn workbook_preserves_numeric_looking_text_and_rejects_unzoned_excel_dates() {
    use super::*;
    let header: Vec<Cell> =
        COLUMNS.iter().map(|&value| Cell::text(value)).collect();
    let row = vec![
        Cell::text("001"),
        Cell::text("milestone"),
        Cell::text("true"),
        Cell::text("2026-12-04T15:00:00+08:00"),
        Cell::Blank,
    ];
    let plan = Workbook::new(vec![Sheet::from_grid(
        SHEET_NAME,
        &[header.clone(), row.clone()],
    )
    .unwrap()])
    .unwrap();
    let tasks = from_workbook(&plan).unwrap().unwrap();
    assert_eq!(tasks[0].id, "001");
    assert_eq!(tasks[0].title, "true");

    let mut unzoned = row;
    unzoned[3] = Cell::DateTime(
        chrono::NaiveDateTime::parse_from_str(
            "2026-12-04T15:00:00",
            "%Y-%m-%dT%H:%M:%S",
        )
        .unwrap(),
    );
    let error = Sheet::from_grid(SHEET_NAME, &[header, unzoned]).unwrap_err();
    assert!(error.message.contains("text"));
    assert!(error.path.contains("row 2"));
}
