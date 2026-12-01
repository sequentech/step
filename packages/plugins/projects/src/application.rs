// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Use cases consume scoped capabilities, never election or platform tables.
use crate::{
    csv_io,
    domain::{instant, Project, ProjectState, Task, MAX_TASKS},
    schedule::{self, ScheduleSource},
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
                        // Only a schedule import links a task to its source;
                        // an edit keeps the link and cannot move it.
                        let stored: Task = input(stored.data)?;
                        if request.task.source.is_some() && request.task.source != stored.source {
                            return Err(invalid(
                                "A task's schedule source is set by schedule imports only",
                            ));
                        }
                        request.task.source = stored.source;
                        host.replace(TASK, id, version, output(request.task)?)
                            .await?
                    }
                    (None, None) => {
                        if request.task.source.is_some() {
                            return Err(invalid(
                                "A task's schedule source is set by schedule imports only",
                            ));
                        }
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
    schedule: String,
    /// Election names by id, for task titles.
    #[serde(default)]
    elections: HashMap<String, String>,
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

#[derive(Default, Serialize)]
struct Counts {
    create: usize,
    update: usize,
    unchanged: usize,
    delete: usize,
    /// Tasks added by people, which an import never touches.
    kept: usize,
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
    let mapping = schedule::map(&request.schedule, &request.elections)?;
    let mut errors = mapping.errors;
    let project_id = request.source.project_id();
    let project = match host.get(PROJECT, project_id).await {
        Ok(saved) => {
            let data: Project = input(saved.data.clone())?;
            Some((saved, data))
        }
        Err(PluginError::NotFound) => None,
        Err(error) => return Err(error),
    };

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
            if data.state == ProjectState::Archived {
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
            let timezone = request.timezone.clone().or(mapping.timezone.clone());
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

    let mut current: BTreeMap<String, Record> = BTreeMap::new();
    let mut kept = 0;
    if project.is_some() {
        for row in tasks(host, project_id).await? {
            let task: Task = input(row.data.clone())?;
            match task.source {
                Some(key) => {
                    current.insert(key, row);
                }
                None => kept += 1,
            }
        }
    }

    let mut changes = Vec::new();
    for planned in mapping.tasks {
        let id = schedule::task_id(project_id, &planned.key);
        let (change, task, version) = match current.remove(&planned.key) {
            Some(row) => {
                let mut task: Task = input(row.data)?;
                if same_plan(&task, &planned.task)? {
                    (Change::Unchanged, task, row.version)
                } else {
                    task.title = planned.task.title;
                    task.kind = planned.task.kind;
                    task.start = planned.task.start;
                    task.end = planned.task.end;
                    (Change::Update, task, row.version)
                }
            }
            None => (Change::Create, planned.task, 0),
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
            change: Change::Delete,
            task: input(row.data)?,
            processors: Vec::new(),
            version: row.version,
        });
    }

    let mut counts = Counts {
        kept,
        ..Counts::default()
    };
    for change in &changes {
        match change.change {
            Change::Create => counts.create += 1,
            Change::Update => counts.update += 1,
            Change::Unchanged => counts.unchanged += 1,
            Change::Delete => counts.delete += 1,
        }
    }
    // A first import needs something to plan. A reimport of a schedule that
    // is now empty is valid: it deletes the tasks earlier imports created and
    // keeps the ones people added.
    if project.is_none() && counts.create == 0 {
        errors.push(problem("The schedule has no scheduled events to plan"));
    }
    if counts.kept + counts.create + counts.update + counts.unchanged > MAX_TASKS {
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
            skipped: mapping.skipped,
            tasks: changes,
            counts,
        },
        project,
    })
}

async fn commit_schedule(host: &dyn HostPorts, plan: SchedulePlan) -> Result<Value, PluginError> {
    let preview = plan.preview;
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
            if data.source.as_ref() == Some(&preview.source) {
                saved
            } else {
                data.source = Some(preview.source.clone());
                host.replace(PROJECT, saved.id, saved.version, output(data)?)
                    .await?
            }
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
    let summary = json!({
        "source": preview.source,
        "previous_source": preview.previous_source,
        "counts": preview.counts,
    });
    host.record(
        ACTION_IMPORT_SCHEDULE,
        Some(project.id),
        None,
        Some(summary.clone()),
    )
    .await?;
    output(json!({ "project": project, "import": summary }))
}
