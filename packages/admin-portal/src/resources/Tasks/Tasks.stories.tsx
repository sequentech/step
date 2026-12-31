// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import {FAILED_LOGS, PROGRESS, task} from "@/__stories__/taskFixtures"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {ETasksExecution} from "@/types/tasksExecution"
import {ListTasks} from "./ListTasks"
import {ViewTask} from "./ViewTask"

const {FAILED, IN_PROGRESS, SUCCESS} = ETaskExecutionStatus
const event = {id: EVENT_ID, tenant_id: TENANT_ID} as Sequent_Backend_Election_Event

const listed = () => [
    task(),
    task({
        id: "1f0c7be2-64ad-4b11-9b0c-52f1d8a3e907",
        name: "Import Users",
        progress: PROGRESS.totalUnknown(),
    }),
    task({
        id: "c2d95a18-7e43-4f60-a8b7-0f6e1c93b4d5",
        progress: PROGRESS.noRecentUpdate(),
    }),
    task({
        id: "9a4e6d31-b820-47cf-8c15-e7b30d5f2a68",
        name: "Export Election Event",
        progress: null,
    }),
    task({
        id: "e6b1f0a7-35c9-4d82-b64e-98d2a7c01f3b",
        name: "Import Users",
        execution_status: FAILED,
        progress: PROGRESS.stopped(),
        logs: FAILED_LOGS,
    }),
    task({
        id: "57d3c8f9-1a06-4be5-9d72-c40b6e8a15f2",
        execution_status: SUCCESS,
        progress: {...PROGRESS.totalKnown(), percentage: 100, done: 154000},
    }),
]

const meta: Meta = {title: "Tasks"}
export default meta

export const TasksTab: StoryObj = {
    render: () => (
        <AdminStoryProvider
            dataProvider={{
                getList: async () => ({data: listed() as any, total: listed().length}),
            }}
        >
            <ListTasks electionEventRecord={event} onViewTask={() => undefined} />
        </AdminStoryProvider>
    ),
}

const taskDetail = (fields: object): StoryObj => ({
    render: () => {
        const shown = task(fields)

        return (
            <AdminStoryProvider
                operations={{GetTaskById: () => ({sequent_backend_tasks_execution: [shown]})}}
            >
                <ViewTask currTaskId={shown.id} goBack={() => undefined} />
            </AdminStoryProvider>
        )
    },
})

export const DetailRunning = taskDetail({execution_status: IN_PROGRESS})

export const DetailFailed = taskDetail({
    type: ETasksExecution.IMPORT_USERS,
    execution_status: FAILED,
    progress: PROGRESS.stopped(),
    logs: FAILED_LOGS,
    end_at: "2026-12-23T10:09:40Z",
})
