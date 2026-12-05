// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Use cases consume scoped capabilities, never election or platform tables.
use crate::{
    csv_io,
    domain::{instant, Project, ProjectState, Task, MAX_TASKS},
    schedule::{self, PlanTask, Planned, ScheduleSource},
};
use async_trait::async_trait;
use sequent_plugin_api::{
    HistoryScope, HostPorts, Manifest, Operation, Plugin, PluginError, Record,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

/// Operation names, part of the plugin's versioned API.
pub mod operations {
    pub const LIST_PROJECTS: &str = "list-projects";
    pub const GET_PROJECT: &str = "get-project";
    pub const CREATE_PROJECT: &str = "create-project";
    pub const SET_PROJECT_STATE: &str = "set-project-state";
    pub const SAVE_TASK: &str = "save-task";
    pub const DELETE_TASK: &str = "delete-task";
    pub const PREVIEW_IMPORT: &str = "preview-import";
    pub const COMMIT_IMPORT: &str = "commit-import";
    pub const EXPORT: &str = "export";
    pub const HISTORY: &str = "history";
    pub const PREVIEW_SCHEDULE_IMPORT: &str = "preview-schedule-import";
    pub const IMPORT_SCHEDULE: &str = "import-schedule";
}
use operations::*;

pub const READ: &str = "projects-read";
pub const WRITE: &str = "projects-write";
pub const MANAGE: &str = "projects-manage";
const PROJECT: &str = "project";
const TASK: &str = "task";
const ACTION_IMPORT: &str = "import";
const ACTION_EXPORT: &str = "export";
const ACTION_IMPORT_SCHEDULE: &str = "import-schedule";
const DEFAULT_PAGE_SIZE: u32 = 50;

pub static MANIFEST: Manifest = Manifest {
    id: "projects",
    version: "1.2.0",
    api_major: 1,
    data_version: 1,
    label_key: "projects.title",
    route: "/plugins/projects",
    read_permission: READ,
    permissions: &[READ, WRITE, MANAGE],
    record_kinds: &[PROJECT, TASK],
    operations: &[
        Operation {
            name: LIST_PROJECTS,
            permission: READ,
        },
        Operation {
            name: GET_PROJECT,
            permission: READ,
        },
        Operation {
            name: CREATE_PROJECT,
            permission: MANAGE,
        },
        Operation {
            name: SET_PROJECT_STATE,
            permission: MANAGE,
        },
        Operation {
            name: SAVE_TASK,
            permission: WRITE,
        },
        Operation {
            name: DELETE_TASK,
            permission: WRITE,
        },
        Operation {
            name: PREVIEW_IMPORT,
            permission: WRITE,
        },
        Operation {
            name: COMMIT_IMPORT,
            permission: WRITE,
        },
        Operation {
            name: EXPORT,
            permission: READ,
        },
        Operation {
            name: HISTORY,
            permission: READ,
        },
    ],
    // The schedule, revision and digest come from a signed configuration
    // package the host read and verified itself, so no client can call these.
    // An import can create a project and delete the tasks it created earlier,
    // so both need the permission that creates projects.
    host_operations: &[
        Operation {
            name: PREVIEW_SCHEDULE_IMPORT,
            permission: MANAGE,
        },
        Operation {
            name: IMPORT_SCHEDULE,
            permission: MANAGE,
        },
    ],
};

pub struct Projects;

fn input<T: DeserializeOwned>(value: Value) -> Result<T, PluginError> {
    serde_json::from_value(value).map_err(|error| PluginError::InvalidInput(error.to_string()))
}

fn output<T: Serialize>(value: T) -> Result<Value, PluginError> {
    serde_json::to_value(value).map_err(|error| PluginError::Storage(error.to_string()))
}

fn invalid(message: &str) -> PluginError {
    PluginError::InvalidInput(message.into())
}

fn default_page_size() -> u32 {
    DEFAULT_PAGE_SIZE
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Id {
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    #[serde(default)]
    offset: u32,
    #[serde(default = "default_page_size")]
    limit: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewProject {
    name: String,
    timezone: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetProjectState {
    id: Uuid,
    expected_version: i32,
    state: ProjectState,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveTask {
    project_id: Uuid,
    id: Option<Uuid>,
    expected_version: Option<i32>,
    task: Task,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteTask {
    project_id: Uuid,
    id: Uuid,
    expected_version: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Csv {
    csv: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    name: String,
    timezone: String,
    csv: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    project_id: Uuid,
    /// A task of the project, which may have been deleted. Without it, the
    /// history covers the project and every task it has had.
    task_id: Option<Uuid>,
    before_id: Option<i64>,
    #[serde(default = "default_page_size")]
    limit: u32,
}

/// One row of the projects list.
#[derive(Serialize)]
struct ProjectSummary {
    #[serde(flatten)]
    project: Record,
    task_count: usize,
    start: Option<String>,
    end: Option<String>,
}

async fn project(host: &dyn HostPorts, id: Uuid) -> Result<(Record, Project), PluginError> {
    let saved = host.get(PROJECT, id).await?;
    let data: Project = input(saved.data.clone())?;
    Ok((saved, data))
}

async fn editable(host: &dyn HostPorts, id: Uuid) -> Result<(), PluginError> {
    if project(host, id).await?.1.state == ProjectState::Archived {
        return Err(invalid(
            "Restore this archived project before editing tasks",
        ));
    }
    Ok(())
}

async fn tasks(host: &dyn HostPorts, project: Uuid) -> Result<Vec<Record>, PluginError> {
    let limit =
        u32::try_from(MAX_TASKS).map_err(|error| PluginError::Storage(error.to_string()))?;
    let mut rows = host.list(TASK, Some(project), 0, limit).await?;
    rows.sort_by_key(|row| {
        (
            row.data.get("order").and_then(Value::as_i64).unwrap_or(0),
            row.created_at,
            row.id,
        )
    });
    Ok(rows)
}

async fn task_in_project(
    host: &dyn HostPorts,
    project: Uuid,
    id: Uuid,
) -> Result<Record, PluginError> {
    let task = host.get(TASK, id).await?;
    if task.parent_id != Some(project) {
        return Err(PluginError::NotFound);
    }
    Ok(task)
}

async fn create_project(
    host: &dyn HostPorts,
    name: String,
    timezone: String,
) -> Result<Record, PluginError> {
    let data = Project {
        name: name.trim().into(),
        timezone,
        state: ProjectState::Active,
        source: None,
    };
    data.validate()?;
    host.create(PROJECT, host.new_id(), None, output(data)?)
        .await
}

async fn summary(host: &dyn HostPorts, project: Record) -> Result<ProjectSummary, PluginError> {
    let tasks: Vec<Task> = tasks(host, project.id)
        .await?
        .into_iter()
        .map(|row| input(row.data))
        .collect::<Result<_, _>>()?;
    let (start, end) = Task::span(&tasks)?;
    Ok(ProjectSummary {
        project,
        task_count: tasks.len(),
        start,
        end,
    })
}

#[async_trait]
impl Plugin for Projects {
    fn manifest(&self) -> &'static Manifest {
        &MANIFEST
    }

    async fn execute(
        &self,
        operation: &str,
        value: Value,
        host: &dyn HostPorts,
    ) -> Result<Value, PluginError> {
        match operation {
            LIST_PROJECTS => {
                let page: Page = input(value)?;
                let mut items = Vec::new();
                for project in host.list(PROJECT, None, page.offset, page.limit).await? {
                    items.push(summary(host, project).await?);
                }
                output(json!({ "items": items }))
            }
            GET_PROJECT => {
                let request: Id = input(value)?;
                let (project, _) = project(host, request.id).await?;
                output(json!({
                    "project": project,
                    "tasks": tasks(host, request.id).await?,
                }))
            }
            CREATE_PROJECT => {
                let request: NewProject = input(value)?;
                output(create_project(host, request.name, request.timezone).await?)
            }
            SET_PROJECT_STATE => {
                let request: SetProjectState = input(value)?;
                let (_, mut data) = project(host, request.id).await?;
                data.state = request.state;
                output(
                    host.replace(PROJECT, request.id, request.expected_version, output(data)?)
                        .await?,
                )
            }
            SAVE_TASK => {
                let mut request: SaveTask = input(value)?;
                request.task.validate()?;
                editable(host, request.project_id).await?;
                let saved = match (request.id, request.expected_version) {
                    (Some(id), Some(version)) if version > 0 => {
                        let stored = task_in_project(host, request.project_id, id).await?;
                        let stored: Task = input(stored.data)?;
                        request.task.source = keep_source(request.task.source, stored.source)?;
                        host.replace(TASK, id, version, output(request.task)?)
                            .await?
                    }
                    (None, None) => {
                        keep_source(request.task.source.take(), None)?;
                        if tasks(host, request.project_id).await?.len() >= MAX_TASKS
                        {
                            return Err(invalid(
                                "A project can contain at most 1000 tasks",
                            ));
                        }
                        host.create(
                            TASK,
                            host.new_id(),
                            Some(request.project_id),
                            output(request.task)?,
                        )
                        .await?
                    }
                    _ => {
                        return Err(invalid(
                            "Updating a task requires its id and expected version; new tasks supply neither",
                        ))
                    }
                };
                output(saved)
            }
            DELETE_TASK => {
                let request: DeleteTask = input(value)?;
                editable(host, request.project_id).await?;
                task_in_project(host, request.project_id, request.id).await?;
                host.delete(TASK, request.id, request.expected_version)
                    .await?;
                Ok(json!({ "deleted": request.id }))
            }
            PREVIEW_IMPORT => {
                let request: Csv = input(value)?;
                output(csv_io::preview(&request.csv)?)
            }
            COMMIT_IMPORT => {
                let request: Import = input(value)?;
                // Revalidation and all writes occur inside one host transaction.
                // A preview response is never accepted as proof of validity.
                let preview = csv_io::preview(&request.csv)?;
                if !preview.valid {
                    return Err(invalid(
                        "The CSV has invalid rows or contains no tasks. Correct it and preview again",
                    ));
                }
                let project = create_project(host, request.name, request.timezone).await?;
                let count = preview.rows.len();
                for row in preview.rows {
                    let task = row.task.ok_or_else(|| invalid("Invalid CSV row"))?;
                    host.create(TASK, host.new_id(), Some(project.id), output(task)?)
                        .await?;
                }
                host.record(
                    ACTION_IMPORT,
                    Some(project.id),
                    None,
                    Some(json!({ "task_count": count })),
                )
                .await?;
                output(project)
            }
            EXPORT => {
                let request: Id = input(value)?;
                let (_, data) = project(host, request.id).await?;
                let tasks: Vec<(Uuid, Task)> = tasks(host, request.id)
                    .await?
                    .into_iter()
                    .map(|row| Ok((row.id, input(row.data)?)))
                    .collect::<Result<_, PluginError>>()?;
                let csv = csv_io::export(&tasks, &data.timezone)?;
                host.record(
                    ACTION_EXPORT,
                    Some(request.id),
                    None,
                    Some(json!({ "task_count": tasks.len() })),
                )
                .await?;
                Ok(json!({
                    "csv": csv,
                    "filename": csv_io::filename(&data.name),
                }))
            }
            HISTORY => {
                let request: History = input(value)?;
                project(host, request.project_id).await?;
                let scope = match request.task_id {
                    Some(id) => HistoryScope::Child {
                        parent: request.project_id,
                        id,
                    },
                    None => HistoryScope::RecordAndChildren(request.project_id),
                };
                output(json!({
                    "events": host
                        .history(scope, request.before_id, request.limit)
                        .await?,
                }))
            }
            PREVIEW_SCHEDULE_IMPORT => {
                let request: ScheduleImport = input(value)?;
                output(plan_schedule(host, &request).await?.preview)
            }
            IMPORT_SCHEDULE => {
                let request: ScheduleImport = input(value)?;
                // Planned again inside the operation's transaction; a preview
                // response is never accepted as the plan.
                let plan = plan_schedule(host, &request).await?;
                if !plan.preview.valid {
                    return Err(invalid(
                        "The schedule can't be imported. Preview it to see why",
                    ));
                }
                output(commit_schedule(host, plan).await?)
            }
            _ => Err(PluginError::NotFound),
        }
    }
}

/// Only an import links a task to a source (a schedule key or `plan/<id>`):
/// a client save keeps the stored link and can neither set nor move it.
fn keep_source(
    requested: Option<String>,
    stored: Option<String>,
) -> Result<Option<String>, PluginError> {
    if requested.is_some() && requested != stored {
        return Err(invalid(
            "A task's schedule source is set by schedule imports only",
        ));
    }
    Ok(stored)
}

/// A present field must hold a value: `null` is refused rather than read as
/// absent, because absence and an empty list mean different things here.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleImport {
    source: ScheduleSource,
    /// The name of a new project; a reimport keeps the project's own name.
    name: String,
    /// The timezone of a new project, when the schedule does not name a
    /// single one; a reimport keeps the project's own timezone.
    timezone: Option<String>,
    /// The `export_scheduled_events` member of the package, as it is.
    /// Absent: this import does not instruct the schedule, and the tasks
    /// earlier imports planned from it are left exactly as they are.
    #[serde(default, deserialize_with = "present")]
    schedule: Option<String>,
    /// Election names by id, for task titles.
    #[serde(default)]
    elections: HashMap<String, String>,
    /// The package's workbook task list. Absent: the package carries none,
    /// and the `plan/` tasks earlier imports created are left as they are.
    /// Present (even empty): the signed list those tasks now follow; tasks
    /// it no longer names are deleted. Schedule and people's tasks are never
    /// affected by it.
    #[serde(default, deserialize_with = "present")]
    tasks: Option<Vec<PlanTask>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    Create,
    Update,
    Unchanged,
    Delete,
}

#[derive(Serialize)]
struct TaskChange {
    id: Uuid,
    key: String,
    change: Change,
    /// What the task will be (or, for a deletion, what it is).
    task: Task,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    processors: Vec<String>,
    #[serde(skip)]
    version: i32,
}

#[derive(Debug, Default, PartialEq, Serialize)]
struct Counts {
    create: usize,
    update: usize,
    unchanged: usize,
    delete: usize,
    /// Tasks added by people, which an import never touches.
    kept: usize,
    /// Imported tasks this import does not instruct (the package carries no
    /// schedule, or no task list), left exactly as they are.
    preserved: usize,
}

#[derive(Serialize)]
struct SchedulePreview {
    project_id: Uuid,
    project_exists: bool,
    name: String,
    timezone: Option<String>,
    source: ScheduleSource,
    /// The source recorded by the previous import, if any.
    previous_source: Option<ScheduleSource>,
    valid: bool,
    errors: Vec<schedule::RowError>,
    skipped: Vec<schedule::RowError>,
    tasks: Vec<TaskChange>,
    counts: Counts,
}

struct SchedulePlan {
    preview: SchedulePreview,
    project: Option<(Record, Project)>,
    /// The project already plans exactly this signed package (same key,
    /// revision and digest). Replaying it is harmless and writes nothing: no
    /// task is created, updated or deleted, so people's edits to imported
    /// tasks survive, and no project version or history entry is added.
    replay: bool,
}

fn problem(message: impl ToString) -> schedule::RowError {
    schedule::RowError {
        line: 0,
        message: message.to_string(),
    }
}

/// The schedule's fields an import owns; status, notes and order belong to
/// the people planning and survive every reimport.
fn same_plan(current: &Task, planned: &Task) -> Result<bool, PluginError> {
    let end = |task: &Task| task.end.as_deref().map(instant).transpose();
    Ok(current.title == planned.title
        && current.kind == planned.kind
        && instant(&current.start)? == instant(&planned.start)?
        && end(current)? == end(planned)?)
}

async fn plan_schedule(
    host: &dyn HostPorts,
    request: &ScheduleImport,
) -> Result<SchedulePlan, PluginError> {
    request.source.validate()?;
    if request.schedule.is_none() && request.tasks.is_none() {
        return Err(invalid(
            "The package carries neither a schedule nor a task list to plan",
        ));
    }
    let (scheduled, skipped, mut errors, named_timezone) = match &request.schedule {
        Some(text) => {
            let mapping = schedule::map(text, &request.elections)?;
            (
                Some(mapping.tasks),
                mapping.skipped,
                mapping.errors,
                mapping.timezone,
            )
        }
        None => (None, Vec::new(), Vec::new(), None),
    };
    let first = scheduled.as_ref().map_or(0, Vec::len);
    let planned = request
        .tasks
        .as_deref()
        .map(|tasks| schedule::map_plan(tasks, first))
        .transpose()?;
    let project_id = request.source.project_id();
    let project = match host.get(PROJECT, project_id).await {
        Ok(saved) => {
            let data: Project = input(saved.data.clone())?;
            Some((saved, data))
        }
        Err(PluginError::NotFound) => None,
        Err(error) => return Err(error),
    };

    let replay = matches!(
        &project,
        Some((_, data)) if data.source.as_ref() == Some(&request.source)
    );
    let (name, timezone, previous_source) = match &project {
        Some((_, data)) => {
            match &data.source {
                Some(previous) if previous.key == request.source.key => {
                    if request.source.revision < previous.revision {
                        errors.push(problem(format!(
                            "Revision {} is older than revision {}, which this project already plans",
                            request.source.revision, previous.revision
                        )));
                    } else if request.source.revision == previous.revision
                        && request.source.sha256 != previous.sha256
                    {
                        errors.push(problem(format!(
                            "Revision {} was imported before from a different package",
                            request.source.revision
                        )));
                    }
                }
                _ => return Err(invalid("This project was not imported from that schedule")),
            }
            // Replaying the package an archived project already plans writes
            // nothing, so it is harmless; anything newer needs it restored.
            if data.state == ProjectState::Archived && !replay {
                errors.push(problem(
                    "Restore this archived project before importing its schedule again",
                ));
            }
            (
                data.name.clone(),
                Some(data.timezone.clone()),
                data.source.clone(),
            )
        }
        None => {
            let timezone = request.timezone.clone().or(named_timezone);
            let candidate = Project {
                name: request.name.trim().into(),
                timezone: timezone.clone().unwrap_or_default(),
                state: ProjectState::Active,
                source: Some(request.source.clone()),
            };
            if timezone.is_none() {
                errors.push(problem(
                    "The schedule doesn't name a single timezone. Choose the project's timezone",
                ));
            } else if let Err(error) = candidate.validate() {
                errors.push(problem(error));
            }
            (candidate.name, timezone, None)
        }
    };

    let rows = if project.is_some() {
        tasks(host, project_id).await?
    } else {
        Vec::new()
    };
    let (changes, counts) = reconcile(project_id, rows, scheduled, planned, replay)?;
    // A first import needs something to plan. A reimport whose schedule or
    // task list is now empty is valid: it deletes the tasks that instruction
    // created earlier and keeps every other task.
    if project.is_none() && counts.create == 0 {
        errors.push(problem(
            "The package has no scheduled events or tasks to plan",
        ));
    }
    if counts.kept + counts.preserved + counts.create + counts.update + counts.unchanged > MAX_TASKS
    {
        errors.push(problem("A project can contain at most 1000 tasks"));
    }

    Ok(SchedulePlan {
        preview: SchedulePreview {
            project_id,
            project_exists: project.is_some(),
            name,
            timezone,
            source: request.source.clone(),
            previous_source,
            valid: errors.is_empty(),
            errors,
            skipped,
            tasks: changes,
            counts,
        },
        project,
        replay,
    })
}

/// One instruction's changes: the tasks it plans against the rows it created
/// earlier. Updates rewrite only the fields an import owns (`same_plan`), so
/// status, notes and order survive; rows it no longer plans are deleted.
///
/// A `replay` of the package the project already plans changes nothing:
/// every row it created earlier is reported unchanged exactly as it is now
/// (including a person's edits to its title or times), a row someone deleted
/// is not created again, and nothing is deleted.
fn diff(
    project: Uuid,
    wanted: Vec<Planned>,
    mut current: BTreeMap<String, Record>,
    replay: bool,
) -> Result<Vec<TaskChange>, PluginError> {
    let mut changes = Vec::new();
    for planned in wanted {
        let (change, task, id, version) = match current.remove(&planned.key) {
            Some(row) => {
                let mut task: Task = input(row.data)?;
                if replay || same_plan(&task, &planned.task)? {
                    (Change::Unchanged, task, row.id, row.version)
                } else {
                    task.title = planned.task.title;
                    task.kind = planned.task.kind;
                    task.start = planned.task.start;
                    task.end = planned.task.end;
                    (Change::Update, task, row.id, row.version)
                }
            }
            None if replay => continue,
            None => (
                Change::Create,
                planned.task,
                schedule::task_id(project, &planned.key),
                0,
            ),
        };
        changes.push(TaskChange {
            id,
            key: planned.key,
            change,
            task,
            processors: planned.processors,
            version,
        });
    }
    // Planned by an earlier revision and gone from this one.
    for (key, row) in current {
        changes.push(TaskChange {
            id: row.id,
            key,
            change: if replay {
                Change::Unchanged
            } else {
                Change::Delete
            },
            task: input(row.data)?,
            processors: Vec::new(),
            version: row.version,
        });
    }
    Ok(changes)
}

/// Reconciles a project's rows with what an import instructs. The schedule
/// and the workbook task list each reconcile only the rows they created
/// (schedule keys and `plan/` keys respectively); an instruction the import
/// does not carry (`None`) leaves its rows as they are; people's tasks (no
/// key) are never touched. Pure, so manual and automatic imports of the same
/// verified input plan exactly the same changes. A `replay` (see `diff`)
/// plans no change at all.
fn reconcile(
    project: Uuid,
    rows: Vec<Record>,
    scheduled: Option<Vec<Planned>>,
    planned: Option<Vec<Planned>>,
    replay: bool,
) -> Result<(Vec<TaskChange>, Counts), PluginError> {
    let mut by_schedule: BTreeMap<String, Record> = BTreeMap::new();
    let mut by_plan: BTreeMap<String, Record> = BTreeMap::new();
    let mut counts = Counts::default();
    for row in rows {
        let task: Task = input(row.data.clone())?;
        match task.source {
            None => counts.kept += 1,
            Some(key) if schedule::is_plan_key(&key) => {
                by_plan.insert(key, row);
            }
            Some(key) => {
                by_schedule.insert(key, row);
            }
        }
    }
    let mut changes = Vec::new();
    for (wanted, current) in [(scheduled, by_schedule), (planned, by_plan)] {
        match wanted {
            Some(wanted) => changes.extend(diff(project, wanted, current, replay)?),
            None => counts.preserved += current.len(),
        }
    }
    for change in &changes {
        match change.change {
            Change::Create => counts.create += 1,
            Change::Update => counts.update += 1,
            Change::Unchanged => counts.unchanged += 1,
            Change::Delete => counts.delete += 1,
        }
    }
    Ok((changes, counts))
}

async fn commit_schedule(host: &dyn HostPorts, plan: SchedulePlan) -> Result<Value, PluginError> {
    let preview = plan.preview;
    let summary = json!({
        "source": preview.source,
        "previous_source": preview.previous_source,
        "counts": preview.counts,
    });
    if plan.replay {
        // Exactly this package is planned already: the same answer, and not
        // a single write (no task, project version or history entry).
        let (project, _) = plan
            .project
            .ok_or_else(|| PluginError::Storage("A schedule replay has no project".into()))?;
        if preview
            .tasks
            .iter()
            .any(|change| change.change != Change::Unchanged)
        {
            return Err(PluginError::Storage(
                "A schedule replay planned a change".into(),
            ));
        }
        return output(json!({ "project": project, "import": summary }));
    }
    let project = match plan.project {
        None => {
            let data = Project {
                name: preview.name.clone(),
                timezone: preview.timezone.clone().unwrap_or_default(),
                state: ProjectState::Active,
                source: Some(preview.source.clone()),
            };
            data.validate()?;
            host.create(PROJECT, preview.project_id, None, output(data)?)
                .await?
        }
        Some((saved, mut data)) => {
            data.source = Some(preview.source.clone());
            host.replace(PROJECT, saved.id, saved.version, output(data)?)
                .await?
        }
    };
    for change in preview.tasks {
        match change.change {
            Change::Unchanged => {}
            Change::Create => {
                host.create(TASK, change.id, Some(project.id), output(change.task)?)
                    .await?;
            }
            Change::Update => {
                host.replace(TASK, change.id, change.version, output(change.task)?)
                    .await?;
            }
            Change::Delete => {
                host.delete(TASK, change.id, change.version).await?;
            }
        }
    }
    host.record(
        ACTION_IMPORT_SCHEDULE,
        Some(project.id),
        None,
        Some(summary.clone()),
    )
    .await?;
    output(json!({ "project": project, "import": summary }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{TaskKind, TaskStatus};
    use chrono::Utc;
    use std::collections::HashSet;

    const DAY_1: &str = "2028-03-01T09:00:00+08:00";
    const DAY_2: &str = "2028-03-02T09:00:00+08:00";
    const DAY_3: &str = "2028-03-03T09:00:00+08:00";

    /// An import of a new package (not a replay of the one already planned).
    fn reconcile(
        project: Uuid,
        rows: Vec<Record>,
        scheduled: Option<Vec<Planned>>,
        planned: Option<Vec<Planned>>,
    ) -> Result<(Vec<TaskChange>, Counts), PluginError> {
        super::reconcile(project, rows, scheduled, planned, false)
    }

    fn source() -> ScheduleSource {
        ScheduleSource {
            key: "CFG-PH-2028".into(),
            revision: 3,
            sha256: "a".repeat(64),
        }
    }

    fn project() -> Uuid {
        source().project_id()
    }

    fn scheduled(key: &str, start: &str) -> Planned {
        Planned {
            key: key.into(),
            processors: vec!["ALLOW_TALLY".into()],
            task: Task {
                title: format!("Scheduled {key}"),
                kind: TaskKind::Milestone,
                start: start.into(),
                end: None,
                status: TaskStatus::NotStarted,
                notes: "Planning copy".into(),
                order: 0,
                source: Some(key.into()),
            },
        }
    }

    fn item(id: &str, title: &str, start: &str) -> PlanTask {
        PlanTask {
            id: id.into(),
            kind: TaskKind::Milestone,
            title: title.into(),
            start: start.into(),
            end: None,
        }
    }

    fn workbook(items: &[PlanTask]) -> Option<Vec<Planned>> {
        Some(schedule::map_plan(items, 0).unwrap())
    }

    fn row(id: Uuid, task: &Task) -> Record {
        Record {
            id,
            kind: TASK.into(),
            parent_id: Some(project()),
            data: serde_json::to_value(task).unwrap(),
            version: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            updated_by: "planner".into(),
            updated_by_name: "planner".into(),
        }
    }

    fn manual(n: u128) -> Record {
        row(
            Uuid::from_u128(n),
            &Task {
                title: format!("Book venue {n}"),
                kind: TaskKind::Milestone,
                start: DAY_1.into(),
                end: None,
                status: TaskStatus::InProgress,
                notes: "Added by a planner".into(),
                order: 5,
                source: None,
            },
        )
    }

    /// The rows the next import reads after `changes` were committed.
    fn committed(previous: Vec<Record>, changes: &[TaskChange]) -> Vec<Record> {
        let touched: HashSet<Uuid> = changes.iter().map(|change| change.id).collect();
        let mut rows: Vec<Record> = previous
            .into_iter()
            .filter(|row| !touched.contains(&row.id))
            .collect();
        for change in changes {
            if change.change != Change::Delete {
                rows.push(row(change.id, &change.task));
            }
        }
        rows
    }

    fn changes_by_key(changes: &[TaskChange]) -> BTreeMap<String, Change> {
        changes
            .iter()
            .map(|change| (change.key.clone(), change.change))
            .collect()
    }

    /// A project with one schedule task, two workbook tasks and a planner's.
    fn mixed_project() -> Vec<Record> {
        let (changes, _) = reconcile(
            project(),
            Vec::new(),
            Some(vec![scheduled("allow-tally/event", DAY_3)]),
            workbook(&[
                item("kickoff", "Kick-off", DAY_1),
                item("training", "Training", DAY_2),
            ]),
        )
        .unwrap();
        let mut rows = committed(Vec::new(), &changes);
        rows.push(manual(7));
        rows
    }

    #[test]
    fn a_missing_task_list_leaves_workbook_tasks_as_they_are() {
        let (changes, counts) = reconcile(
            project(),
            mixed_project(),
            Some(vec![scheduled("allow-tally/event", DAY_3)]),
            None,
        )
        .unwrap();
        assert_eq!(
            changes_by_key(&changes),
            BTreeMap::from([("allow-tally/event".to_string(), Change::Unchanged)])
        );
        assert_eq!(
            counts,
            Counts {
                unchanged: 1,
                kept: 1,
                preserved: 2,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn an_explicit_empty_task_list_clears_only_workbook_tasks() {
        // An extras-only import: no schedule instruction, an empty list.
        let (changes, counts) =
            reconcile(project(), mixed_project(), None, Some(Vec::new())).unwrap();
        assert_eq!(
            changes_by_key(&changes),
            BTreeMap::from([
                ("plan/kickoff".to_string(), Change::Delete),
                ("plan/training".to_string(), Change::Delete),
            ])
        );
        // The schedule task and the planner's task are not touched.
        assert_eq!(
            counts,
            Counts {
                delete: 2,
                kept: 1,
                preserved: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn an_empty_schedule_never_clears_workbook_tasks() {
        let (changes, counts) =
            reconcile(project(), mixed_project(), Some(Vec::new()), None).unwrap();
        assert_eq!(
            changes_by_key(&changes),
            BTreeMap::from([("allow-tally/event".to_string(), Change::Delete)])
        );
        assert_eq!((counts.kept, counts.preserved), (1, 2));
    }

    #[test]
    fn workbook_ids_are_namespaced_apart_from_schedule_keys_and_stable() {
        // The project stays the one every revision of the configuration plans.
        assert_eq!(
            project(),
            Uuid::new_v5(&schedule::NAMESPACE, b"schedule:CFG-PH-2028")
        );
        // A workbook id that spells a schedule key is still its own task.
        let (changes, _) = reconcile(
            project(),
            Vec::new(),
            Some(vec![scheduled("allow-tally/event", DAY_3)]),
            workbook(&[item("allow-tally/event", "Tally rehearsal", DAY_1)]),
        )
        .unwrap();
        let ids: HashSet<Uuid> = changes.iter().map(|change| change.id).collect();
        assert_eq!(ids.len(), 2);
        let plan = changes
            .iter()
            .find(|change| change.key == "plan/allow-tally/event")
            .unwrap();
        assert_eq!(
            plan.id,
            schedule::task_id(project(), "plan/allow-tally/event")
        );
        assert_eq!(plan.task.source.as_deref(), Some("plan/allow-tally/event"));
        // Ordered after the schedule's tasks, in the list's order.
        let orders: Vec<i32> =
            schedule::map_plan(&[item("a", "A", DAY_1), item("b", "B", DAY_1)], 2)
                .unwrap()
                .iter()
                .map(|planned| planned.task.order)
                .collect();
        assert_eq!(orders, vec![20, 30]);
    }

    #[test]
    fn reimporting_the_same_input_changes_nothing() {
        let schedule = || Some(vec![scheduled("allow-tally/event", DAY_3)]);
        let list = || workbook(&[item("kickoff", "Kick-off", DAY_1)]);
        let (first, _) = reconcile(project(), Vec::new(), schedule(), list()).unwrap();
        let rows = committed(vec![manual(7)], &first);
        let (again, counts) = reconcile(project(), rows, schedule(), list()).unwrap();
        assert!(again
            .iter()
            .all(|change| change.change == Change::Unchanged));
        assert_eq!(
            counts,
            Counts {
                unchanged: 2,
                kept: 1,
                ..Counts::default()
            }
        );
    }

    #[test]
    fn updates_keep_the_planners_status_notes_and_order() {
        let (first, _) = reconcile(
            project(),
            Vec::new(),
            None,
            workbook(&[item("kickoff", "Kick-off", DAY_1)]),
        )
        .unwrap();
        let mut task = first[0].task.clone();
        task.status = TaskStatus::Done;
        task.notes = "Venue confirmed".into();
        task.order = 999;
        let rows = vec![row(first[0].id, &task)];

        let (changes, _) = reconcile(
            project(),
            rows,
            None,
            workbook(&[item("kickoff", "Kick-off meeting", DAY_2)]),
        )
        .unwrap();
        assert_eq!(changes.len(), 1);
        let updated = &changes[0];
        assert_eq!((updated.change, updated.id), (Change::Update, first[0].id));
        assert_eq!(updated.task.title, "Kick-off meeting");
        assert_eq!(updated.task.start, DAY_2);
        assert_eq!(updated.task.status, TaskStatus::Done);
        assert_eq!(updated.task.notes, "Venue confirmed");
        assert_eq!(updated.task.order, 999);
        assert_eq!(updated.task.source.as_deref(), Some("plan/kickoff"));
    }

    #[test]
    fn mixed_sources_reconcile_independently() {
        let rows = mixed_project();
        let planner = Uuid::from_u128(7);
        let (changes, counts) = reconcile(
            project(),
            rows,
            Some(vec![scheduled("allow-tally/event", DAY_2)]),
            workbook(&[
                item("training", "Training", DAY_2),
                item("dry-run", "Dry run", DAY_3),
            ]),
        )
        .unwrap();
        assert_eq!(
            changes_by_key(&changes),
            BTreeMap::from([
                ("allow-tally/event".to_string(), Change::Update),
                ("plan/dry-run".to_string(), Change::Create),
                ("plan/kickoff".to_string(), Change::Delete),
                ("plan/training".to_string(), Change::Unchanged),
            ])
        );
        assert!(changes.iter().all(|change| change.id != planner));
        assert_eq!(counts.kept, 1);
    }

    #[test]
    fn malformed_task_lists_are_refused_not_skipped() {
        let refused = |items: &[PlanTask]| schedule::map_plan(items, 0).is_err();
        assert!(refused(&[item("a", "A", DAY_1), item("a", "Again", DAY_2)]));
        assert!(refused(&[item("", "A", DAY_1)]));
        assert!(refused(&[item(" a", "A", DAY_1)]));
        assert!(refused(&[item("a", " ", DAY_1)]));
        assert!(refused(&[item("a", "A", "2028-03-01T09:00:00")]));
        assert!(refused(&[item("a", "A", "1 March 2028")]));
        let mut with_end = item("a", "A", DAY_1);
        with_end.end = Some(DAY_2.into());
        assert!(refused(&[with_end.clone()]));
        with_end.kind = TaskKind::Task;
        assert!(!refused(&[with_end.clone()]));
        with_end.end = Some(DAY_1.into());
        assert!(refused(&[with_end.clone()]));
        with_end.end = None;
        assert!(refused(&[with_end]));

        let task = |value: Value| serde_json::from_value::<PlanTask>(value).is_ok();
        assert!(task(
            json!({"id": "a", "kind": "task", "title": "A", "start": DAY_1, "end": DAY_2})
        ));
        assert!(!task(
            json!({"id": "a", "kind": "phase", "title": "A", "start": DAY_1})
        ));
        assert!(!task(
            json!({"id": "a", "kind": "milestone", "title": "A", "start": DAY_1, "status": "done"})
        ));
        assert!(!task(
            json!({"id": "a", "kind": "milestone", "title": "A", "start": DAY_1, "source": "plan/b"})
        ));
    }

    #[test]
    fn absence_and_emptiness_are_told_apart_and_null_is_refused() {
        let request = |extra: Value| {
            let mut value = json!({
                "source": {"key": "K", "revision": 1, "sha256": "a".repeat(64)},
                "name": "Plan",
                "timezone": null,
            });
            for (key, field) in extra.as_object().unwrap() {
                value[key] = field.clone();
            }
            serde_json::from_value::<ScheduleImport>(value)
        };
        let absent = request(json!({"schedule": "id"})).unwrap();
        assert!(absent.tasks.is_none());
        let empty = request(json!({"tasks": []})).unwrap();
        assert_eq!(empty.tasks, Some(Vec::new()));
        assert!(empty.schedule.is_none());
        assert!(request(json!({"tasks": null})).is_err());
        assert!(request(json!({"schedule": null})).is_err());
        assert!(request(json!({"tasks": {}})).is_err());
    }

    #[test]
    fn clients_cannot_set_or_move_a_source() {
        // A new task: any source is refused.
        assert!(keep_source(Some("plan/a".into()), None).is_err());
        assert!(keep_source(Some("allow-tally/event".into()), None).is_err());
        assert_eq!(keep_source(None, None).unwrap(), None);
        // An edit keeps the stored link and cannot move it.
        let stored = || Some("plan/a".to_string());
        assert!(keep_source(Some("plan/b".into()), stored()).is_err());
        assert_eq!(keep_source(None, stored()).unwrap(), stored());
        assert_eq!(keep_source(stored(), stored()).unwrap(), stored());
        // A planner's task cannot be adopted into the workbook's namespace.
        assert!(keep_source(Some("plan/a".into()), None).is_err());
    }

    #[test]
    fn a_replay_plans_no_change_and_keeps_peoples_edits() {
        let schedule = || Some(vec![scheduled("allow-tally/event", DAY_3)]);
        let list = || {
            workbook(&[
                item("kickoff", "Kick-off", DAY_1),
                item("training", "Training", DAY_2),
            ])
        };
        let (first, _) = reconcile(project(), Vec::new(), schedule(), list()).unwrap();
        let mut rows = committed(vec![manual(7)], &first);
        // A planner renames and moves both import-owned kinds of task, and
        // deletes one workbook task.
        let training = schedule::task_id(project(), "plan/training");
        rows.retain(|row| row.id != training);
        for row in &mut rows {
            if row.data.get("source").is_some() {
                row.data["title"] = json!("Moved by a planner");
                row.data["start"] = json!(DAY_2);
            }
        }

        let (changes, counts) =
            super::reconcile(project(), rows.clone_rows(), schedule(), list(), true).unwrap();
        assert!(changes
            .iter()
            .all(|change| change.change == Change::Unchanged));
        assert!(changes
            .iter()
            .all(|change| change.task.title == "Moved by a planner" && change.task.start == DAY_2));
        assert!(changes.iter().all(|change| change.id != training));
        assert_eq!(
            counts,
            Counts {
                unchanged: 2,
                kept: 1,
                ..Counts::default()
            }
        );

        // The same rows under a new package would be put back and recreated.
        let (changes, _) = reconcile(project(), rows, schedule(), list()).unwrap();
        assert_eq!(
            changes_by_key(&changes),
            BTreeMap::from([
                ("allow-tally/event".to_string(), Change::Update),
                ("plan/kickoff".to_string(), Change::Update),
                ("plan/training".to_string(), Change::Create),
            ])
        );
    }

    /// Copies rows without assuming `Record: Clone`.
    trait CloneRows {
        fn clone_rows(&self) -> Vec<Record>;
    }

    impl CloneRows for Vec<Record> {
        fn clone_rows(&self) -> Vec<Record> {
            self.iter()
                .map(|row| Record {
                    id: row.id,
                    kind: row.kind.clone(),
                    parent_id: row.parent_id,
                    data: row.data.clone(),
                    version: row.version,
                    created_at: row.created_at,
                    updated_at: row.updated_at,
                    updated_by: row.updated_by.clone(),
                    updated_by_name: row.updated_by_name.clone(),
                })
                .collect()
        }
    }
}
