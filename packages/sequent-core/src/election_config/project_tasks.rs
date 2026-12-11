// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The delivery project plan: an optional `ProjectTasks` workbook tab, the
//! plan field [`Blueprint::project_tasks`] and the root package member
//! [`MEMBER`] (`projects_tasks.json`).
//!
//! **Not an election schedule.** These are the tasks and milestones of the
//! project that delivers an election (training, ballot proofing, sign-off).
//! Nothing here touches `ScheduledEvents`, the voting window, the ceremony
//! dates or the `Milestones` tab, which stays the reporting handout it was.
//! The package contract classifies the member as record-only until a
//! Projects consumer exists; no section applies it.
//!
//! **Present and absent are different answers**, kept apart on every path,
//! the way [`super::signing_sheet`] keeps them:
//!
//! | Source says | Plan holds | Package carries |
//! | --- | --- | --- |
//! | no `ProjectTasks` tab / no `project_tasks` key | `None` | no member |
//! | the tab with only a header / `"project_tasks": []` | `Some([])` | the member, `"tasks": []` |
//! | rows / entries | `Some(tasks)` | the member, those tasks |
//!
//! So an explicit empty plan is a signed, authenticated empty list, and a
//! missing one is no claim at all. `"project_tasks": null` reads as absent.
//!
//! One policy for every door. [`validate`] is the single rule set, run by the
//! workbook reader ([`from_workbook`], which the historical conversion, the
//! plan reader and the build all use), by `read_plan_value` for a plan opened
//! as JSON, by `validate_plan`, and by [`parse_member`] for a reader of the
//! package. The rules:
//!
//! - at most [`MAX_TASKS`] entries;
//! - `id`: author-supplied, stable, `[a-z0-9-]{1,64}`, unique in the list;
//! - `kind`: `task` or `milestone`;
//! - `title`: required, at most [`MAX_TITLE_CHARS`] characters, no control
//!   characters, no leading or trailing whitespace (a workbook cell would
//!   trim it, and the two doors must agree);
//! - `start`: required, RFC 3339 with an explicit offset (`Z` or `±hh:mm`);
//! - `end`: a task's is required, RFC 3339 with an offset, and strictly after
//!   `start` (duration > 0); a milestone has none.
//!
//! Timestamps are kept exactly as written, so a reopen and a rebuild give the
//! same bytes. A spreadsheet *date* cell carries no zone; project-task cells
//! must be text rather than guessing a timezone or coercing a numeric ID.
//!
//! [`Blueprint::project_tasks`]: super::architect::Blueprint::project_tasks

use super::paths::{cell_text, Cell};
use super::problem::{Code, Problem};
use super::sheet::{Origin, Row, Sheet, Workbook};
use chrono::{DateTime, Datelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Normalised sheet key, as [`Workbook::sheet`] looks it up.
pub const SHEET_PROJECT_TASKS: &str = "projecttasks";

/// The tab's canonical name, as the writer names it.
pub const SHEET_NAME: &str = "ProjectTasks";

/// The root package member. Loose at the delivery root, never inside the
/// importable zip nor the Admin Portal settings zip.
pub const MEMBER: &str = "projects_tasks.json";

/// [`ProjectTasksDocument::version`]. A reader refuses any other.
pub const DOCUMENT_VERSION: u32 = 1;

/// Most entries one plan may carry.
pub const MAX_TASKS: usize = 1000;

/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 200;

/// Longest id, in bytes (ASCII, so characters).
pub const MAX_ID_LEN: usize = 64;

/// Largest [`MEMBER`] a reader accepts. Comfortably above the largest valid
/// document ([`MAX_TASKS`] entries at their longest).
pub const MAX_MEMBER_BYTES: usize = 1024 * 1024;

/// The tab's columns, in order. Any other header is refused.
pub const COLUMNS: [&str; 5] = ["id", "kind", "title", "start", "end"];

/// Whether an entry has a duration or is an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectTaskKind {
    Task,
    Milestone,
}

impl ProjectTaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProjectTaskKind::Task => "task",
            ProjectTaskKind::Milestone => "milestone",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "task" => Some(ProjectTaskKind::Task),
            "milestone" => Some(ProjectTaskKind::Milestone),
            _ => None,
        }
    }
}

/// One task or milestone.
///
/// The same type in the plan and in [`MEMBER`]; unknown fields are refused
/// in both so a misspelt `ends` cannot quietly become a milestone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTask {
    pub id: String,
    pub kind: ProjectTaskKind,
    pub title: String,
    /// RFC 3339 with an offset, as written.
    pub start: String,
    /// RFC 3339 with an offset, as written. Required for a task, absent for a
    /// milestone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
}

/// The typed body of [`MEMBER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectTasksDocument {
    /// [`DOCUMENT_VERSION`].
    pub version: u32,
    pub tasks: Vec<ProjectTask>,
}

impl ProjectTasksDocument {
    pub fn new(tasks: &[ProjectTask]) -> Self {
        ProjectTasksDocument {
            version: DOCUMENT_VERSION,
            tasks: tasks.to_vec(),
        }
    }
}

// -- the one rule set -------------------------------------------------------

/// One rule an entry breaks: which field, a stable id, and why.
struct Breach {
    field: &'static str,
    code: Code,
    id: &'static str,
    message: String,
}

fn breach(
    field: &'static str,
    code: Code,
    id: &'static str,
    message: impl Into<String>,
) -> Breach {
    Breach {
        field,
        code,
        id,
        message: message.into(),
    }
}

/// Whether `id` is `[a-z0-9-]{1,64}`.
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// RFC 3339 with an explicit offset. `chrono`'s RFC 3339 parser already
/// refuses a value without one.
fn instant(text: &str) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .filter(|date| (1900..=2200).contains(&date.year()))
}

/// The rules one entry breaks, on its own.
fn entry_breaches(task: &ProjectTask) -> Vec<Breach> {
    let mut found = Vec::new();
    if !is_valid_id(&task.id) {
        found.push(breach(
            "id",
            Code::InvalidValue,
            "project-tasks.bad-id",
            format!(
                "'{}' is not a task id: use 1 to {MAX_ID_LEN} lowercase ASCII letters, digits or '-'",
                task.id
            ),
        ));
    }
    if task.title.is_empty() {
        found.push(breach(
            "title",
            Code::MissingField,
            "project-tasks.no-title",
            "a task needs a title",
        ));
    } else if task.title.chars().count() > MAX_TITLE_CHARS {
        found.push(breach(
            "title",
            Code::InvalidValue,
            "project-tasks.title-too-long",
            format!("a title is at most {MAX_TITLE_CHARS} characters"),
        ));
    } else if task.title.trim() != task.title
        || task.title.chars().any(char::is_control)
    {
        found.push(breach(
            "title",
            Code::InvalidValue,
            "project-tasks.bad-title",
            "a title has no control characters and no leading or trailing spaces",
        ));
    }
    let start = instant(&task.start);
    if start.is_none() {
        found.push(breach(
            "start",
            if task.start.is_empty() {
                Code::MissingField
            } else {
                Code::InvalidValue
            },
            "project-tasks.bad-start",
            format!(
                "'{}' is not an RFC 3339 date-time with an offset in years 1900 through 2200, such as 2027-03-01T09:00:00+01:00",
                task.start
            ),
        ));
    }
    match (task.kind, task.end.as_deref()) {
        (ProjectTaskKind::Milestone, None) => {}
        (ProjectTaskKind::Milestone, Some(_)) => found.push(breach(
            "end",
            Code::InvalidValue,
            "project-tasks.milestone-with-end",
            "a milestone is an instant and has no end; make it a task to give it one",
        )),
        (ProjectTaskKind::Task, None) => found.push(breach(
            "end",
            Code::MissingField,
            "project-tasks.task-without-end",
            "a task needs an end; make it a milestone if it is an instant",
        )),
        (ProjectTaskKind::Task, Some(end)) => match instant(end) {
            None => found.push(breach(
                "end",
                Code::InvalidValue,
                "project-tasks.bad-end",
                format!(
                    "'{end}' is not an RFC 3339 date-time with an offset in years 1900 through 2200"
                ),
            )),
            Some(end) => {
                if start.is_some_and(|start| end <= start) {
                    found.push(breach(
                        "end",
                        Code::InvalidValue,
                        "project-tasks.not-after-start",
                        "a task ends after it starts",
                    ));
                }
            }
        },
    }
    found
}

/// Every rule the list breaks: the bound on the count (located by `whole`),
/// each entry's own rules and unique ids (located by `at_entry`).
fn list_problems(
    tasks: &[ProjectTask],
    whole: impl Fn(Problem) -> Problem,
    at_entry: impl Fn(usize, Breach) -> Problem,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    if tasks.len() > MAX_TASKS {
        problems.push(whole(
            Problem::error(
                Code::InvalidValue,
                "",
                format!(
                    "a plan carries at most {MAX_TASKS} project tasks, not {}",
                    tasks.len()
                ),
            )
            .id("project-tasks.too-many"),
        ));
    }
    let mut seen = BTreeSet::new();
    for (index, task) in tasks.iter().enumerate() {
        for found in entry_breaches(task) {
            problems.push(at_entry(index, found));
        }
        if is_valid_id(&task.id) && !seen.insert(task.id.as_str()) {
            problems.push(at_entry(
                index,
                breach(
                    "id",
                    Code::DuplicateId,
                    "project-tasks.duplicate-id",
                    format!("another task already has the id '{}'", task.id),
                ),
            ));
        }
    }
    problems
}

/// Every rule `tasks` breaks, located by plan path under `at` (for example
/// `project_tasks`, giving `project_tasks[3].end`). Empty means valid.
pub fn validate(tasks: &[ProjectTask], at: &str) -> Vec<Problem> {
    list_problems(
        tasks,
        |mut problem| {
            problem.path = at.to_string();
            problem
        },
        |index, found| {
            Problem::error(
                found.code,
                format!("{at}[{index}].{}", found.field),
                found.message,
            )
            .id(found.id)
        },
    )
}

// -- the workbook -----------------------------------------------------------

/// The tab for `tasks`: a header row, then one row per entry. Written for an
/// empty list too, because a header-only tab is how a workbook says "an
/// explicit empty plan".
pub fn sheet(tasks: &[ProjectTask]) -> Sheet {
    let mut grid: Vec<Vec<Cell>> =
        vec![COLUMNS.iter().map(|column| Cell::text(*column)).collect()];
    grid.extend(tasks.iter().map(|task| {
        vec![
            Cell::text(task.id.clone()),
            Cell::text(task.kind.as_str()),
            Cell::text(task.title.clone()),
            Cell::text(task.start.clone()),
            task.end.clone().map_or(Cell::Blank, Cell::text),
        ]
    }));
    Sheet::from_grid(SHEET_NAME, &grid)
        .expect("a sheet written from its own fixed columns reads")
}

/// The project plan a workbook states: `Ok(None)` without the tab,
/// `Ok(Some([]))` for a tab with no rows. Every row is checked and every
/// problem reported against its cell; none is skipped.
pub fn from_workbook(
    workbook: &Workbook,
) -> Result<Option<Vec<ProjectTask>>, Vec<Problem>> {
    let Some(sheet) = workbook.sheet(SHEET_PROJECT_TASKS) else {
        return Ok(None);
    };
    let mut problems = Vec::new();
    for header in &sheet.headers {
        if !header.is_empty() && !COLUMNS.contains(&header.as_str()) {
            let origin = Origin::column(sheet.name.clone(), header.clone());
            problems.push(
                Problem::error(
                    Code::InvalidValue,
                    origin.to_string(),
                    format!(
                        "'{header}' is not a {SHEET_NAME} column; the columns are {}",
                        COLUMNS.join(", ")
                    ),
                )
                .at(&origin)
                .id("project-tasks.unknown-column"),
            );
        }
    }
    for column in COLUMNS {
        let occurrences = sheet
            .headers
            .iter()
            .filter(|header| header.as_str() == column)
            .count();
        if occurrences != 1 {
            let origin = Origin::column(sheet.name.clone(), column);
            problems.push(
                Problem::error(
                    if occurrences == 0 {
                        Code::MissingField
                    } else {
                        Code::InvalidValue
                    },
                    origin.to_string(),
                    format!(
                        "ProjectTasks requires exactly one '{column}' column"
                    ),
                )
                .at(&origin)
                .id("project-tasks.required-column"),
            );
        }
    }
    let mut tasks = Vec::with_capacity(sheet.rows.len());
    let mut rows: Vec<&Row> = Vec::with_capacity(sheet.rows.len());
    for row in &sheet.rows {
        match read_row(row) {
            Ok(task) => {
                tasks.push(task);
                rows.push(row);
            }
            Err(problem) => problems.push(problem),
        }
    }
    let origin = Origin::sheet(sheet.name.clone());
    problems.extend(list_problems(
        &tasks,
        |mut problem| {
            problem.path = origin.to_string();
            problem.at(&origin)
        },
        |index, found| {
            let cell = rows[index].origin(Some(found.field));
            Problem::error(found.code, cell.to_string(), found.message)
                .at(&cell)
                .id(found.id)
        },
    ));
    if problems.is_empty() {
        Ok(Some(tasks))
    } else {
        Err(problems)
    }
}

/// A cell as the text it shows. Blank is empty.
fn cell(row: &Row, column: &str) -> String {
    row.get(column)
        .map(|value| cell_text(value, false))
        .unwrap_or_default()
}

/// One row as an entry, refusing only what [`validate`] cannot express: a
/// `kind` that is neither value.
fn read_row(row: &Row) -> Result<ProjectTask, Problem> {
    let kind_text = cell(row, "kind");
    let kind = ProjectTaskKind::parse(&kind_text).ok_or_else(|| {
        let origin = row.origin(Some("kind"));
        Problem::error(
            if kind_text.is_empty() {
                Code::MissingField
            } else {
                Code::InvalidValue
            },
            origin.to_string(),
            format!("'{kind_text}' is not a kind: use task or milestone"),
        )
        .at(&origin)
        .id("project-tasks.bad-kind")
    })?;
    let end = cell(row, "end");
    Ok(ProjectTask {
        id: cell(row, "id"),
        kind,
        title: cell(row, "title"),
        start: cell(row, "start"),
        end: (!end.is_empty()).then_some(end),
    })
}

// -- the plan document ------------------------------------------------------

/// `project_tasks` as a plan document states it, checked by the same rules
/// as the tab. `None` for an absent key or `null`; an unreadable or invalid
/// value is refused, never dropped.
pub fn from_plan_value(
    document: &Value,
) -> Result<Option<Vec<ProjectTask>>, Vec<Problem>> {
    let value = match document.get("project_tasks") {
        None | Some(Value::Null) => return Ok(None),
        Some(value) => value,
    };
    let tasks: Vec<ProjectTask> = serde_json::from_value(value.clone())
        .map_err(|error| {
            vec![Problem::error(
                Code::InvalidValue,
                "project_tasks",
                format!("the project tasks do not read: {error}"),
            )
            .id("project-tasks.unreadable")]
        })?;
    let problems = validate(&tasks, "project_tasks");
    if problems.is_empty() {
        Ok(Some(tasks))
    } else {
        Err(problems)
    }
}

// -- the package member -----------------------------------------------------

/// The bytes of [`MEMBER`]: [`ProjectTasksDocument`], pretty-printed with a
/// trailing newline, as every other JSON member of a delivery.
pub fn member_bytes(tasks: &[ProjectTask]) -> Vec<u8> {
    let mut text =
        serde_json::to_string_pretty(&ProjectTasksDocument::new(tasks))
            .expect("project tasks serialize");
    text.push('\n');
    text.into_bytes()
}

/// Read [`MEMBER`] strictly, for a consumer of a verified package: bounded
/// size, known version, no unknown field, and every rule [`validate`] has.
/// Its integrity is the manifest's to establish, not this function's.
pub fn parse_member(bytes: &[u8]) -> Result<ProjectTasksDocument, Problem> {
    let refuse = |code: Code, message: String| {
        Problem::error(code, MEMBER, message).id("project-tasks.member-invalid")
    };
    if bytes.len() > MAX_MEMBER_BYTES {
        return Err(refuse(
            Code::InvalidValue,
            format!("{MEMBER} is larger than {MAX_MEMBER_BYTES} bytes"),
        ));
    }
    let document: ProjectTasksDocument = serde_json::from_slice(bytes)
        .map_err(|error| {
            refuse(Code::Unreadable, format!("{MEMBER} does not read: {error}"))
        })?;
    if document.version != DOCUMENT_VERSION {
        return Err(refuse(
            Code::IncompatibleVersion,
            format!(
                "{MEMBER} is version {}, and this reader knows {DOCUMENT_VERSION}",
                document.version
            ),
        ));
    }
    if let Some(first) = validate(&document.tasks, "tasks").into_iter().next() {
        return Err(refuse(
            first.code,
            format!("{}: {}", first.path, first.message),
        ));
    }
    Ok(document)
}

#[cfg(test)]
#[path = "project_tasks_tests.rs"]
mod tests;
