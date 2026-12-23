// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! A configuration package's schedule as planning tasks.
//!
//! The input is the package's `export_scheduled_events` member exactly as
//! Election Architect writes it: a CSV whose every field is a JSON literal.
//! The mapping is pure and one way. It reads scheduled events and produces
//! project tasks; it never creates, edits or runs a scheduled event, and the
//! tasks it produces carry no event processor, payload or task id that a
//! scheduler could act on.
use crate::domain::{instant, Task, TaskKind, TaskStatus, MAX_TASKS};
use sequent_plugin_api::{PluginError, MAX_REQUEST_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

/// Namespace of the deterministic ids an import gives its project and tasks,
/// so a reimport finds them again and two concurrent first imports of the
/// same source conflict on the tenant's primary key instead of duplicating.
pub const NAMESPACE: Uuid = Uuid::from_u128(0x5c1e_d0a7_9e1b_4c6e_8f3a_1513_0000_0001);

/// The columns the importer reads; others (such as `tenant_id`) are ignored
/// because the planning copy is not bound to the package's tenant or event.
const ID: &str = "id";
const PROCESSOR: &str = "event_processor";
const CRON: &str = "cron_config";
const PAYLOAD: &str = "event_payload";
const ANNOTATIONS: &str = "annotations";
const ARCHIVED: &str = "archived_at";
const STOPPED: &str = "stopped_at";
const EVENT_NAME: &str = "janitor.event_name";
const MAX_NAME: usize = 150;

/// How one scheduled-event processor appears in a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// Opens the window of a phase.
    Start(Phase),
    /// Closes the window of a phase.
    End(Phase),
    /// A point in time, at most one per election.
    Once(&'static str, &'static str),
    /// A point in time that may repeat, told apart by its scheduled event id.
    Each(&'static str, &'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Phase {
    Lockdown,
    Enrollment,
    ReadinessTest,
    FinalTesting,
    TestVoting,
    Voting,
}

impl Phase {
    fn key(self) -> &'static str {
        match self {
            Phase::Lockdown => "lockdown-period",
            Phase::Enrollment => "enrollment-period",
            Phase::ReadinessTest => "readiness-test",
            Phase::FinalTesting => "final-testing",
            Phase::TestVoting => "test-voting",
            Phase::Voting => "voting-period",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Phase::Lockdown => "System lockdown",
            Phase::Enrollment => "Enrollment",
            Phase::ReadinessTest => "Election Readiness Test",
            Phase::FinalTesting => "Final Testing and Lockdown",
            Phase::TestVoting => "Test voting",
            Phase::Voting => "Voting",
        }
    }
}

/// Every processor the platform defines (`EventProcessors`). An unknown name
/// is an error rather than a silent omission, so the mapping stays exact.
fn role(processor: &str) -> Option<Role> {
    use Phase::*;
    Some(match processor {
        "START_LOCKDOWN_PERIOD" => Role::Start(Lockdown),
        "END_LOCKDOWN_PERIOD" => Role::End(Lockdown),
        "START_ENROLLMENT_PERIOD" => Role::Start(Enrollment),
        "END_ENROLLMENT_PERIOD" => Role::End(Enrollment),
        "START_READINESS_TEST" => Role::Start(ReadinessTest),
        "END_READINESS_TEST" => Role::End(ReadinessTest),
        "START_FINAL_TESTING" => Role::Start(FinalTesting),
        "END_FINAL_TESTING" => Role::End(FinalTesting),
        "START_TEST_VOTING" => Role::Start(TestVoting),
        "END_TEST_VOTING" => Role::End(TestVoting),
        "START_VOTING_PERIOD" => Role::Start(Voting),
        "END_VOTING_PERIOD" => Role::End(Voting),
        "ALLOW_INIT_REPORT" => Role::Once("allow-init-report", "Initialization report allowed"),
        "ALLOW_VOTING_PERIOD_END" => {
            Role::Once("allow-voting-period-end", "Closing voting allowed")
        }
        "ALLOW_TALLY" => Role::Once("allow-tally", "Tally allowed"),
        "CREATE_REPORT" => Role::Each("create-report", "Scheduled report"),
        "SEND_TEMPLATE" => Role::Each("send-template", "Scheduled message"),
        _ => return None,
    })
}

/// Where an import comes from. The key names the configuration, so every
/// revision of it updates the same project; the revision and digest identify
/// the signed package that was imported last.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSource {
    pub key: String,
    pub revision: u64,
    pub sha256: String,
}

impl ScheduleSource {
    pub fn validate(&self) -> Result<(), PluginError> {
        let key = self.key.trim();
        if key.is_empty() || key != self.key || key.chars().count() > 200 {
            return Err(invalid(
                "The schedule source needs a configuration key of at most 200 characters",
            ));
        }
        if self.sha256.len() != 64
            || !self
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(invalid(
                "The schedule source needs the package's SHA-256 in lowercase hex",
            ));
        }
        Ok(())
    }

    /// The project every revision of this configuration's schedule updates.
    pub fn project_id(&self) -> Uuid {
        Uuid::new_v5(&NAMESPACE, format!("schedule:{}", self.key).as_bytes())
    }
}

/// The task of `project` that a schedule key maps to.
pub fn task_id(project: Uuid, key: &str) -> Uuid {
    Uuid::new_v5(&project, key.as_bytes())
}

fn invalid(message: impl ToString) -> PluginError {
    PluginError::InvalidInput(message.to_string())
}

/// One scheduled event, as read from the member.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    line: u64,
    id: String,
    processor: String,
    role: Role,
    at: String,
    timezone: Option<String>,
    election: Option<String>,
    name: Option<String>,
}

/// A row that could not be read, or a scheduled event that does not fit a
/// plan; the import is refused while any exists.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RowError {
    pub line: u64,
    pub message: String,
}

/// A planning task derived from the schedule, with its stable key.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Planned {
    pub key: String,
    pub task: Task,
    /// The scheduled events this task was derived from, for the record only.
    pub processors: Vec<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Mapping {
    pub tasks: Vec<Planned>,
    /// Stopped or archived scheduled events, which a plan leaves out.
    pub skipped: Vec<RowError>,
    pub errors: Vec<RowError>,
    /// The single timezone every scheduled event names, when they agree.
    pub timezone: Option<String>,
    /// How many distinct timezones the scheduled events name: 0 when none
    /// names one, so a caller can tell absent zones from zones that
    /// disagree or are only partly named.
    pub zones_named: usize,
}

fn json_field(record: &csv::StringRecord, index: Option<usize>) -> Result<Value, String> {
    match index.and_then(|index| record.get(index)) {
        None | Some("") => Ok(Value::Null),
        Some(text) => serde_json::from_str(text).map_err(|_| "is not a JSON value".to_owned()),
    }
}

fn text_field(value: &Value, what: &str) -> Result<Option<String>, String> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        _ => Err(format!("{what} must be a string")),
    }
}

/// Reads every row of the member; a row that cannot be read is reported with
/// its line, and the rest are still read so every problem shows at once.
/// The scheduled events read, the ones left out, and the rows that failed.
type Read = (Vec<Entry>, Vec<RowError>, Vec<RowError>);
/// A phase's opening and closing events, per election.
type Windows<'a> = BTreeMap<(Phase, Option<String>), (Option<&'a Entry>, Option<&'a Entry>)>;

fn read(text: &str) -> Result<Read, PluginError> {
    if text.len() > MAX_REQUEST_BYTES {
        return Err(invalid("The schedule must be at most 1 MiB"));
    }
    let text = text.trim_start_matches('\u{feff}');
    let mut reader = csv::ReaderBuilder::new()
        .flexible(false)
        .from_reader(text.as_bytes());
    let headers = reader.headers().map_err(invalid)?.clone();
    let column = |name: &str| headers.iter().position(|header| header == name);
    let (Some(id), Some(processor), Some(cron), Some(payload)) =
        (column(ID), column(PROCESSOR), column(CRON), column(PAYLOAD))
    else {
        return Err(invalid(
            "This is not a scheduled-events file: it needs the columns id, event_processor, cron_config and event_payload",
        ));
    };
    let (annotations, archived, stopped) = (column(ANNOTATIONS), column(ARCHIVED), column(STOPPED));

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut errors = Vec::new();
    for (index, record) in reader.records().enumerate() {
        if index >= MAX_TASKS * 2 {
            return Err(invalid("The schedule has too many scheduled events"));
        }
        let record = record.map_err(invalid)?;
        let line = record.position().map_or(0, |position| position.line());
        let mut fail = |message: String| errors.push(RowError { line, message });
        let read_row = || -> Result<Option<Entry>, String> {
            let cell = |index: Option<usize>, what: &str| {
                json_field(&record, index).map_err(|error| format!("{what} {error}"))
            };
            let id = text_field(&cell(Some(id), ID)?, ID)?
                .filter(|id| !id.is_empty())
                .ok_or("The scheduled event has no id")?;
            if !cell(archived, ARCHIVED)?.is_null() || !cell(stopped, STOPPED)?.is_null() {
                return Ok(None);
            }
            let processor = text_field(&cell(Some(processor), PROCESSOR)?, PROCESSOR)?
                .ok_or("The scheduled event has no event_processor")?;
            let role = role(&processor)
                .ok_or_else(|| format!("{processor} is not a known scheduled event"))?;
            let cron = cell(Some(cron), CRON)?;
            if cron.get("cron").is_some_and(|cron| !cron.is_null()) {
                return Err(format!(
                    "{processor} repeats on a cron expression, which a plan cannot show"
                ));
            }
            let at = text_field(
                cron.get("scheduled_date").unwrap_or(&Value::Null),
                "scheduled_date",
            )?
            .ok_or_else(|| format!("{processor} has no scheduled_date"))?;
            instant(&at).map_err(|error| format!("{processor}: {error}"))?;
            let timezone = text_field(cron.get("timezone").unwrap_or(&Value::Null), "timezone")?;
            let payload = cell(Some(payload), PAYLOAD)?;
            let election = text_field(
                payload.get("election_id").unwrap_or(&Value::Null),
                "election_id",
            )?
            .filter(|election| !election.is_empty());
            let name = text_field(
                cell(annotations, ANNOTATIONS)?
                    .get(EVENT_NAME)
                    .unwrap_or(&Value::Null),
                EVENT_NAME,
            )?
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
            Ok(Some(Entry {
                line,
                id,
                processor,
                role,
                at,
                timezone,
                election,
                name,
            }))
        };
        match read_row() {
            Ok(Some(entry)) => entries.push(entry),
            Ok(None) => skipped.push(RowError {
                line,
                message: "Stopped or archived; left out of the plan".into(),
            }),
            Err(message) => fail(message),
        }
    }
    Ok((entries, skipped, errors))
}

fn election_label(election: &str, names: &HashMap<String, String>) -> String {
    match names.get(election) {
        Some(name) => name.trim().to_owned(),
        None => format!("election {}", election.chars().take(8).collect::<String>()),
    }
}

fn title(base: &str, election: Option<&str>, names: &HashMap<String, String>) -> String {
    match election {
        Some(election) => format!("{base} — {}", election_label(election, names)),
        None => base.to_owned(),
    }
}

fn notes(entries: &[&Entry]) -> String {
    let mut lines = vec![
        "Planning copy of the configuration package schedule. Changing this task does not change the election's scheduled events.".to_owned(),
    ];
    for entry in entries {
        match &entry.name {
            Some(name) => lines.push(format!("{} ({name})", entry.processor)),
            None => lines.push(entry.processor.clone()),
        }
    }
    lines.join("\n")
}

/// Maps the member to planning tasks. `elections` names elections by id, for
/// titles; an election it does not name is shown by the start of its id.
pub fn map(text: &str, elections: &HashMap<String, String>) -> Result<Mapping, PluginError> {
    for name in elections.values() {
        if name.trim().is_empty() || name.chars().count() > MAX_NAME {
            return Err(invalid(format!(
                "Election names must have 1 to {MAX_NAME} characters"
            )));
        }
    }
    let (entries, skipped, mut errors) = read(text)?;

    let mut windows: Windows = BTreeMap::new();
    let mut points: Vec<(String, &Entry, &'static str)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in &entries {
        let election = entry.election.as_deref().unwrap_or("event");
        let identity = match entry.role {
            Role::Each(key, _) => format!("{key}/{}", entry.id),
            _ => format!("{}/{election}", entry.processor),
        };
        if !seen.insert(identity) {
            errors.push(RowError {
                line: entry.line,
                message: format!(
                    "{} is scheduled more than once for the same election",
                    entry.processor
                ),
            });
            continue;
        }
        match entry.role {
            Role::Start(phase) => {
                windows
                    .entry((phase, entry.election.clone()))
                    .or_default()
                    .0 = Some(entry)
            }
            Role::End(phase) => {
                windows
                    .entry((phase, entry.election.clone()))
                    .or_default()
                    .1 = Some(entry)
            }
            Role::Once(key, label) => points.push((format!("{key}/{election}"), entry, label)),
            Role::Each(key, label) => points.push((format!("{key}/{}", entry.id), entry, label)),
        }
    }

    let mut tasks = Vec::new();
    for ((phase, election), pair) in &windows {
        let key = format!("{}/{}", phase.key(), election.as_deref().unwrap_or("event"));
        let (kind, start, end, base, sources) = match pair {
            (Some(start), Some(end)) => {
                // Both instants parsed when read.
                if instant(&end.at)? <= instant(&start.at)? {
                    errors.push(RowError {
                        line: end.line,
                        message: format!("{} must be after {}", end.processor, start.processor),
                    });
                    continue;
                }
                (
                    TaskKind::Task,
                    start.at.clone(),
                    Some(end.at.clone()),
                    phase.label().to_owned(),
                    vec![*start, *end],
                )
            }
            (Some(start), None) => (
                TaskKind::Milestone,
                start.at.clone(),
                None,
                format!("{} starts", phase.label()),
                vec![*start],
            ),
            (None, Some(end)) => (
                TaskKind::Milestone,
                end.at.clone(),
                None,
                format!("{} ends", phase.label()),
                vec![*end],
            ),
            (None, None) => continue,
        };
        tasks.push(Planned {
            key,
            processors: sources
                .iter()
                .map(|entry| entry.processor.clone())
                .collect(),
            task: Task {
                title: title(&base, election.as_deref(), elections),
                kind,
                start,
                end,
                status: TaskStatus::NotStarted,
                notes: notes(&sources),
                order: 0,
                source: None,
            },
        });
    }
    for (key, entry, label) in points {
        tasks.push(Planned {
            key,
            processors: vec![entry.processor.clone()],
            task: Task {
                title: title(
                    entry.name.as_deref().unwrap_or(label),
                    entry.election.as_deref(),
                    elections,
                ),
                kind: TaskKind::Milestone,
                start: entry.at.clone(),
                end: None,
                status: TaskStatus::NotStarted,
                notes: notes(&[entry]),
                order: 0,
                source: None,
            },
        });
    }
    if tasks.len() > MAX_TASKS {
        return Err(invalid("A project can contain at most 1000 tasks"));
    }

    // Chronological, then by key, so the order never depends on the file's.
    let mut keyed = Vec::with_capacity(tasks.len());
    for planned in tasks {
        keyed.push((instant(&planned.task.start)?, planned));
    }
    keyed.sort_by(|(a_at, a), (b_at, b)| a_at.cmp(b_at).then_with(|| a.key.cmp(&b.key)));
    let tasks: Vec<Planned> = keyed
        .into_iter()
        .enumerate()
        .map(|(index, (_, mut planned))| {
            planned.task.order = i32::try_from(index * 10).unwrap_or(i32::MAX);
            planned.task.source = Some(planned.key.clone());
            planned
        })
        .collect();
    for planned in &tasks {
        planned.task.validate()?;
    }

    let zones: HashSet<&str> = entries
        .iter()
        .filter_map(|entry| entry.timezone.as_deref())
        .collect();
    let zones_named = zones.len();
    let timezone = match (
        zones_named,
        entries.iter().all(|entry| entry.timezone.is_some()),
    ) {
        (1, true) => zones.into_iter().next().map(str::to_owned),
        _ => None,
    };
    Ok(Mapping {
        tasks,
        skipped,
        errors,
        timezone,
        zones_named,
    })
}

/// The keys of tasks a package's workbook task list plans start with this.
/// No schedule key does (they start with a phase or processor key), so the
/// schedule's reconciliation and the task list's never touch each other's
/// rows, and people's own tasks (no key) are touched by neither.
pub const PLAN_PREFIX: &str = "plan/";
/// A workbook task id is at most this long.
const MAX_PLAN_ID: usize = 150;
const PLAN_NOTE: &str = "Planning task from the configuration package's task list. Changing it here does not change the package; its status, notes and order are kept on reimport.";

pub fn is_plan_key(key: &str) -> bool {
    key.starts_with(PLAN_PREFIX)
}

pub fn plan_key(id: &str) -> String {
    format!("{PLAN_PREFIX}{id}")
}

/// One task of a package's workbook task list, as the host read it from the
/// verified package. Host-only: no client operation accepts it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlanTask {
    pub id: String,
    pub kind: TaskKind,
    pub title: String,
    pub start: String,
    #[serde(default)]
    pub end: Option<String>,
}

/// Maps a workbook task list to planning tasks keyed `plan/<id>`, in the
/// list's order after the `first` schedule tasks. Any malformed task refuses
/// the whole list: nothing is silently left out.
pub fn map_plan(tasks: &[PlanTask], first: usize) -> Result<Vec<Planned>, PluginError> {
    if tasks.len() > MAX_TASKS {
        return Err(invalid("The package's task list has more than 1000 tasks"));
    }
    let mut seen = HashSet::new();
    let mut planned = Vec::with_capacity(tasks.len());
    for (index, item) in tasks.iter().enumerate() {
        let id = item.id.as_str();
        if id.is_empty()
            || id.trim() != id
            || id.chars().count() > MAX_PLAN_ID
            || id.chars().any(char::is_control)
        {
            return Err(invalid(format!(
                "Task {} of the package's task list needs an id of 1 to {MAX_PLAN_ID} characters without surrounding spaces",
                index + 1
            )));
        }
        if !seen.insert(id) {
            return Err(invalid(format!(
                "The package's task list has the id {id} more than once"
            )));
        }
        let key = plan_key(id);
        let order = i32::try_from((first + index) * 10)
            .map_err(|_| invalid("The package's task list is too long"))?;
        let task = Task {
            title: item.title.clone(),
            kind: item.kind.clone(),
            start: item.start.clone(),
            end: item.end.clone(),
            status: TaskStatus::NotStarted,
            notes: PLAN_NOTE.to_owned(),
            order,
            source: Some(key.clone()),
        };
        task.validate().map_err(|error| match error {
            PluginError::InvalidInput(message) => {
                invalid(format!("Task {id} of the package's task list: {message}"))
            }
            other => other,
        })?;
        planned.push(Planned {
            key,
            task,
            processors: Vec::new(),
        });
    }
    Ok(planned)
}
