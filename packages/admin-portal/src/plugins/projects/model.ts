// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import moment from "moment-timezone"

export enum TaskKind {
    Task = "task",
    Milestone = "milestone",
}
export enum TaskStatus {
    NotStarted = "not_started",
    InProgress = "in_progress",
    Done = "done",
}
export enum ProjectState {
    Active = "active",
    Archived = "archived",
}
/** Operation names of the Projects plugin API, version 1. */
export enum Operation {
    ListProjects = "list-projects",
    GetProject = "get-project",
    CreateProject = "create-project",
    SetProjectState = "set-project-state",
    SaveTask = "save-task",
    DeleteTask = "delete-task",
    PreviewImport = "preview-import",
    CommitImport = "commit-import",
    Export = "export",
    History = "history",
}
export enum Permission {
    Read = "projects-read",
    Write = "projects-write",
    Manage = "projects-manage",
}
/** Why a local date and time cannot be used in the project's timezone. */
export enum LocalTimeError {
    Invalid = "invalid",
    Skipped = "skipped",
    Repeated = "repeated",
}

export interface Task {
    title: string
    type: TaskKind
    start: string
    end: string | null
    status: TaskStatus
    notes: string
    order: number
    /**
     * Set by the server on tasks that a package schedule import created. A later
     * import resets their title, type and dates. Never edited in the portal.
     */
    readonly source?: string
}
export interface Project {
    name: string
    timezone: string
    state: ProjectState
}
export interface Saved<T> {
    id: string
    parent_id?: string | null
    data: T
    version: number
    created_at?: string
    updated_at: string
    /** The stable user ID; `updated_by_name` is what people see. */
    updated_by: string
    updated_by_name: string
}
export interface ProjectSummary extends Saved<Project> {
    task_count: number
    start: string | null
    end: string | null
}
export interface ProjectDetail {
    project: Saved<Project>
    tasks: Saved<Task>[]
}
export interface HistoryEvent {
    id: number
    record_id: string | null
    parent_id: string | null
    action: string
    actor: string
    actor_name: string
    at: string
    before: {data?: Partial<Task & Project>} | null
    after: {data?: Partial<Task & Project>; task_count?: number} | null
}
export interface ImportPreview {
    valid: boolean
    rows: Array<{line: number; task: Task | null; errors: string[]}>
}

/** What importing a package schedule does to one task. */
export enum ScheduleChange {
    Create = "create",
    Update = "update",
    Unchanged = "unchanged",
    Delete = "delete",
}
/** The signed package a plan comes from, as the server verified it. */
export interface ScheduleSource {
    key: string
    revision: number
    sha256: string
}
export interface ScheduleCounts {
    create: number
    update: number
    unchanged: number
    delete: number
    /** Tasks people added, which an import never touches. */
    kept: number
}
export interface SchedulePreview {
    project_id: string
    project_exists: boolean
    name: string
    timezone: string | null
    source: ScheduleSource
    previous_source: ScheduleSource | null
    valid: boolean
    errors: Array<{line: number; message: string}>
    skipped: Array<{line: number; message: string}>
    tasks: Array<{id: string; key: string; change: ScheduleChange; task: Task}>
    counts: ScheduleCounts
}
export interface ScheduleImportResult {
    project: Saved<Project>
    import: {
        source: ScheduleSource
        previous_source: ScheduleSource | null
        counts: ScheduleCounts
    }
}

export const DAY = 86400000
export const MAX_TITLE = 200
export const MAX_NOTES = 16000
const LOCAL_FORMAT = "YYYY-MM-DDTHH:mm"
/** RFC 3339 with an explicit offset, `+00:00` rather than `Z`. */
const INSTANT_FORMAT = "YYYY-MM-DDTHH:mm:ssZ"

/** Every date is shown in the project's timezone, with its offset. */
export const formatDate = (date: string, timezone: string): string =>
    moment(date).tz(timezone).format("YYYY-MM-DD HH:mm")

export const formatOffset = (date: string, timezone: string): string =>
    moment(date).tz(timezone).format("Z")

/** The `datetime-local` value of an instant in the project's timezone. */
export const toLocalInput = (date: string, timezone: string): string =>
    moment(date).tz(timezone).format(LOCAL_FORMAT)

export type LocalTimeResult =
    | {instant: string}
    | {error: LocalTimeError.Invalid | LocalTimeError.Skipped}
    | {error: LocalTimeError.Repeated; candidates: string[]}

/**
 * Reads a wall-clock time in the project's timezone. Every offset the zone has
 * ever used is tried, and only instants that show this exact wall-clock time
 * count. A time that an offset change skips, or repeats (whatever the size of
 * the change), is reported instead of guessed; a repeated time lists its
 * instants, earliest first, for the user to choose. When `current` already
 * shows this wall-clock time it is kept, so editing other fields never
 * reinterprets a stored instant.
 */
export const fromLocalInput = (
    value: string,
    timezone: string,
    current?: string
): LocalTimeResult => {
    const zone = moment.tz.zone(timezone)
    const parts = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})$/.exec(value)
    if (!zone || !parts || !moment(value, LOCAL_FORMAT, true).isValid()) {
        return {error: LocalTimeError.Invalid}
    }
    const [year, month, day, hour, minute] = parts.slice(1).map(Number)
    if (year < 1900 || year > 2200) return {error: LocalTimeError.Invalid}
    if (current && toLocalInput(current, timezone) === value) return {instant: current}
    const wallClock = Date.UTC(year, month - 1, day, hour, minute)
    // moment-timezone stores offsets as minutes west of UTC.
    const candidates = Array.from(new Set(zone.offsets))
        .map((west) => wallClock + west * 60000)
        .filter((at) => moment.tz(at, timezone).format(LOCAL_FORMAT) === value)
    const instants = Array.from(new Set(candidates))
        .sort((a, b) => a - b)
        .map((at) => moment.tz(at, timezone).format(INSTANT_FORMAT))
    if (instants.length === 0) return {error: LocalTimeError.Skipped}
    if (instants.length > 1) return {error: LocalTimeError.Repeated, candidates: instants}
    return {instant: instants[0]}
}

/** Exact elapsed time, split into whole days, hours and minutes. */
export const duration = (task: Task): {days: number; hours: number; minutes: number} | null => {
    if (task.type === TaskKind.Milestone || !task.end) return null
    const minutes = Math.round((Date.parse(task.end) - Date.parse(task.start)) / 60000)
    return {
        days: Math.floor(minutes / 1440),
        hours: Math.floor((minutes % 1440) / 60),
        minutes: minutes % 60,
    }
}

const validInstant = (date: string): boolean =>
    /T.*(Z|[+-]\d{2}:\d{2})$/.test(date) &&
    moment(date, moment.ISO_8601, true).isValid() &&
    moment.parseZone(date).year() >= 1900 &&
    moment.parseZone(date).year() <= 2200

export const taskErrors = (task: Task): string[] => {
    const errors: string[] = []
    if (!task.title.trim() || Array.from(task.title).length > MAX_TITLE) errors.push("title")
    if (!validInstant(task.start) || (task.end !== null && !validInstant(task.end))) {
        errors.push("offset")
    }
    if (
        task.type === TaskKind.Task &&
        (!task.end || Date.parse(task.end) <= Date.parse(task.start))
    ) {
        errors.push("range")
    }
    if (task.type === TaskKind.Milestone && task.end !== null) errors.push("milestone")
    if (Array.from(task.notes).length > MAX_NOTES) errors.push("notes")
    if (!Number.isInteger(task.order) || task.order < 0 || task.order > 1000000) {
        errors.push("order")
    }
    return errors
}

/** Which part of a task a gesture changes: all of it, or one of its ends. */
export type Edge = "move" | "start" | "end"
/** The shortest task a resize may leave. Whole-day steps never land closer. */
export const MIN_SPAN = 60000
const MAX_ORDER = 1000000
const DATE_ERRORS = ["offset", "range", "milestone"]

/** Whether the dates alone are valid; a draft's blank title must not block a drag. */
const datesValid = (task: Task): boolean =>
    !taskErrors(task).some((error) => DATE_ERRORS.includes(error))

/** The edge a gesture really changes: milestones, having no end, only move. */
export const effectiveEdge = (task: Task, edge: Edge): Edge =>
    task.type === TaskKind.Milestone || !task.end ? "move" : edge

/**
 * The whole days of `days` that a resize may apply, clamped toward zero so the
 * task keeps at least `MIN_SPAN`. Moves are never clamped.
 */
export const clampDays = (task: Task, edge: Edge, days: number): number => {
    const real = effectiveEdge(task, edge)
    if (real === "move" || !task.end || !days) return days
    const span = Date.parse(task.end) - Date.parse(task.start)
    const grow = real === "end" ? days : -days
    if (span + grow * DAY >= MIN_SPAN) return days
    const limit = Math.ceil((MIN_SPAN - span) / DAY)
    const clamped = real === "end" ? limit : -limit
    // Already shorter than the minimum: refuse rather than push the other way.
    if (Math.sign(clamped) !== Math.sign(days)) return 0
    return clamped
}

const shiftInstant = (value: string, days: number, timezone: string): string =>
    moment(Date.parse(value) + days * DAY)
        .tz(timezone)
        .format(INSTANT_FORMAT)

/**
 * Keyboard and pointer shifts are elapsed 24-hour increments, written with the
 * project's offset at the new instant. `start` and `end` move one end only,
 * clamped so the task keeps `MIN_SPAN`; a milestone always moves. A change that
 * would make the dates invalid, or no change at all, returns the same object.
 */
export const adjustTask = (task: Task, edge: Edge, days: number, timezone: string): Task => {
    if (!days || !datesValid(task)) return task
    const real = effectiveEdge(task, edge)
    const applied = clampDays(task, real, days)
    if (!applied) return task
    const changed = {
        ...task,
        start: real === "end" ? task.start : shiftInstant(task.start, applied, timezone),
        end: task.end
            ? real === "start"
                ? task.end
                : shiftInstant(task.end, applied, timezone)
            : null,
    }
    return datesValid(changed) ? changed : task
}

/** The original keyboard and pointer API: `resize` changes the end. */
export const moveTask = (task: Task, days: number, resize: boolean, timezone: string): Task =>
    adjustTask(task, resize ? "end" : "move", days, timezone)

/** The order after every existing task; imported projects step by 10. */
export const nextOrder = (tasks: Array<{data: Task}>): number =>
    Math.min(
        MAX_ORDER,
        tasks.reduce((max, task) => Math.max(max, task.data.order + 1), 0)
    )

/**
 * Where a new task starts: 09:00 today, or on the project's first or last day
 * when today is outside it, so adding never stretches the chart by years.
 * `undefined` means today.
 */
export const defaultStart = (
    tasks: Array<{data: Task}>,
    timezone: string,
    now: number = Date.now()
): string | undefined => {
    if (!tasks.length) return undefined
    const first = Math.min(...tasks.map((task) => Date.parse(task.data.start)))
    const last = Math.max(...tasks.map((task) => Date.parse(task.data.end ?? task.data.start)))
    const at = (instant: number) =>
        moment.tz(instant, timezone).startOf("day").hour(9).format(INSTANT_FORMAT)
    const today = moment.tz(now, timezone).startOf("day").hour(9).valueOf()
    if (today < moment.tz(first, timezone).startOf("day").valueOf()) return at(first)
    if (today > last) return at(last)
    return undefined
}

export const newTask = (
    timezone: string,
    order: number,
    kind: TaskKind = TaskKind.Task,
    start?: string
): Task => {
    const begin = start ? moment(start).tz(timezone) : moment().tz(timezone).startOf("day").hour(9)
    return {
        title: "",
        type: kind,
        start: begin.format(INSTANT_FORMAT),
        end:
            kind === TaskKind.Milestone ? null : begin.clone().add(1, "day").format(INSTANT_FORMAT),
        status: TaskStatus.NotStarted,
        notes: "",
        order,
    }
}

const TASK_FIELDS: Array<keyof Task> = ["title", "type", "start", "end", "status", "notes", "order"]

/**
 * Whether a draft differs from its baseline: the saved task, or for a new task
 * the blank task it started from. Instants compare as instants.
 */
export const isDirty = (draft: Task, baseline: Task): boolean =>
    TASK_FIELDS.some((field) => {
        const a = draft[field]
        const b = baseline[field]
        if (
            (field === "start" || field === "end") &&
            typeof a === "string" &&
            typeof b === "string"
        ) {
            return Date.parse(a) !== Date.parse(b)
        }
        return a !== b
    })

export const byOrder = (a: Saved<Task>, b: Saved<Task>): number =>
    a.data.order - b.data.order || Date.parse(a.data.start) - Date.parse(b.data.start)
