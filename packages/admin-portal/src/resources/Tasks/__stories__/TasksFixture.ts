// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Synthetic task executions of the council event.
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import type {Sequent_Backend_Tasks_Execution} from "@/gql/graphql"
import {STORY_IDS, storyId, type StoryRecord} from "@/__stories__/fixtures"
import {ETasksExecution} from "@/types/tasksExecution"

/** A task row without its tenant relationship, which the task queries never select. */
export type TaskRecord = Omit<StoryRecord<Sequent_Backend_Tasks_Execution>, "tenant">

export const TASK_ID = storyId(5, 7)
export const SECOND_TASK_ID = storyId(5, 8)
export const TASK_DOCUMENT_ID = storyId(6, 7)

export function taskRecord(overrides: Partial<TaskRecord> = {}): TaskRecord {
    return {
        id: TASK_ID,
        tenant_id: STORY_IDS.tenant,
        election_event_id: STORY_IDS.event,
        name: "Export voters",
        type: ETasksExecution.EXPORT_VOTERS,
        execution_status: ETaskExecutionStatus.SUCCESS,
        executed_by_user: "admin",
        created_at: "2026-01-15T11:59:00Z",
        start_at: "2026-01-15T12:00:00Z",
        end_at: "2026-01-15T12:02:00Z",
        annotations: {document_id: TASK_DOCUMENT_ID},
        labels: {},
        logs: [
            {created_date: "2026-01-15T12:00:00Z", log_text: "Task started"},
            {created_date: "2026-01-15T12:02:00Z", log_text: "Exported 12 voters"},
        ],
        ...overrides,
    }
}

/** What the ballot generation reports while it uploads. */
export const UPLOADING_PROGRESS = {
    percentage: 47,
    message: {key: "ballotPublication.uploading", text: "Uploading ballot files"},
    unit: "files",
    done: 38400,
    total: 154000,
}

const runningTask = (id: number, overrides: Partial<TaskRecord>): TaskRecord =>
    taskRecord({
        id: storyId(5, id),
        execution_status: ETaskExecutionStatus.IN_PROGRESS,
        end_at: null,
        annotations: {},
        ...overrides,
    })

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()

/** One task per state of the progress. The stalled one last reported five minutes ago. */
export const taskRecordsInEveryProgressState = (now = minutesAgo(0)): TaskRecord[] => [
    runningTask(20, {
        name: "Generate ballot publication",
        type: ETasksExecution.GENERATE_BALLOT_PUBLICATION,
        start_at: "2026-01-15T15:00:00Z",
        progress: {...UPLOADING_PROGRESS, updated_at: now},
    }),
    runningTask(21, {
        name: "Audit electoral log",
        start_at: "2026-01-15T14:50:00Z",
        progress: {
            message: {key: "unknown.key", text: "Checking entries"},
            done: 41200,
            updated_at: now,
        },
    }),
    runningTask(22, {
        name: "Stalled import",
        type: ETasksExecution.IMPORT_USERS,
        start_at: "2026-01-15T14:40:00Z",
        progress: {
            percentage: 30,
            message: {key: "importVoters.creating", text: "Creating voters"},
            unit: "voters",
            done: 300000,
            total: 1000000,
            updated_at: minutesAgo(5),
        },
    }),
    runningTask(23, {name: "Generate report", start_at: "2026-01-15T14:30:00Z"}),
    taskRecord({
        id: storyId(5, 24),
        name: "Failed import",
        type: ETasksExecution.IMPORT_USERS,
        execution_status: ETaskExecutionStatus.FAILED,
        start_at: "2026-01-15T14:20:00Z",
        annotations: {},
        progress: {
            percentage: 62,
            message: {key: "importVoters.creating", text: "Creating voters"},
            unit: "voters",
            done: 775000,
            total: 1250000,
            updated_at: "2026-01-15T14:25:00Z",
        },
    }),
    taskRecord(),
]

export const taskRecords = (): TaskRecord[] => [
    taskRecord(),
    taskRecord({
        id: SECOND_TASK_ID,
        name: "Import users",
        type: ETasksExecution.IMPORT_USERS,
        execution_status: ETaskExecutionStatus.FAILED,
        start_at: "2026-01-15T13:00:00Z",
        end_at: "2026-01-15T13:00:30Z",
        annotations: {},
    }),
]
