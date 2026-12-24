// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import type {ITaskProgress} from "@/services/taskProgress"
import {ETasksExecution} from "@/types/tasksExecution"
import {EVENT_ID, TENANT_ID} from "./AdminStoryProvider"

const secondsAgo = (seconds: number) => new Date(Date.now() - seconds * 1000).toISOString()

const uploading: ITaskProgress = {
    percentage: 47,
    message: {key: "ballotPublication.uploading", text: "Uploading ballot files"},
    unit: "files",
    done: 38400,
    total: 154000,
}

/** Everything a task can say about its progress. */
export const PROGRESS = {
    totalKnown: (): ITaskProgress => ({...uploading, updated_at: secondsAgo(1)}),
    totalUnknown: (): ITaskProgress => ({
        message: {key: "importVoters.optimizing", text: "Optimizing the database"},
        updated_at: secondsAgo(1),
    }),
    noRecentUpdate: (): ITaskProgress => ({...uploading, updated_at: secondsAgo(4 * 60 + 5)}),
    stopped: (): ITaskProgress => ({
        percentage: 62,
        message: {key: "importVoters.creating", text: "Creating voters"},
        unit: "voters",
        done: 775000,
        total: 1250000,
        updated_at: secondsAgo(3600),
    }),
}

export const LOGS = [
    {created_date: "2026-12-23T10:02:11Z", log_text: "Task started"},
    {created_date: "2026-12-23T10:02:14Z", log_text: "Building ballots for 77,000 areas"},
    {created_date: "2026-12-23T10:03:49Z", log_text: "Built 77,000 ballots"},
    {created_date: "2026-12-23T10:03:50Z", log_text: "Uploading 154,000 ballot files"},
]

export const FAILED_LOGS = [
    {created_date: "2026-12-23T10:02:11Z", log_text: "Task started"},
    {created_date: "2026-12-23T10:02:14Z", log_text: "Creating 1,250,000 voters"},
    {created_date: "2026-12-23T10:09:40Z", log_text: "Row 775,012: the area doesn't exist"},
]

export const task = (fields: object = {}) => ({
    id: "8b7f21c4-0d93-4e6a-b158-3ac94e70d2f6",
    tenant_id: TENANT_ID,
    election_event_id: EVENT_ID,
    name: "Generate Ballot Publication",
    type: ETasksExecution.GENERATE_BALLOT_PUBLICATION,
    execution_status: ETaskExecutionStatus.IN_PROGRESS,
    created_at: "2026-12-23T10:02:11Z",
    start_at: "2026-12-23T10:02:11Z",
    end_at: null,
    logs: LOGS,
    progress: PROGRESS.totalKnown(),
    annotations: {},
    labels: null,
    executed_by_user: "admin",
    ...fields,
})
