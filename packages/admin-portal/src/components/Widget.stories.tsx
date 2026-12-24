// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {Meta, StoryObj} from "@storybook/react"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {fireEvent, within} from "@testing-library/react"
import {AdminStoryProvider} from "@/__stories__/AdminStoryProvider"
import {FAILED_LOGS, PROGRESS, task} from "@/__stories__/taskFixtures"
import {ETasksExecution} from "@/types/tasksExecution"
import {Widget} from "./Widget"

const meta: Meta = {title: "Widget"}
export default meta

const widget = (fields: object = {}, play?: StoryObj["play"]): StoryObj => ({
    render: () => {
        const shown = task(fields)

        return (
            <AdminStoryProvider
                operations={{GetTaskById: () => ({sequent_backend_tasks_execution: [shown]})}}
            >
                <Widget
                    identifier="widget"
                    type={shown.type}
                    status={ETaskExecutionStatus.IN_PROGRESS}
                    taskId={shown.id}
                    onClose={() => undefined}
                />
            </AdminStoryProvider>
        )
    },
    play,
})

export const Closed = widget()

export const Open = widget({}, async ({canvasElement}) => {
    fireEvent.click(await within(canvasElement).findByRole("button", {expanded: false}))
})

export const TotalNotKnown = widget({
    type: ETasksExecution.IMPORT_USERS,
    progress: PROGRESS.totalUnknown(),
})

export const NoRecentUpdate = widget({progress: PROGRESS.noRecentUpdate()})

export const NoProgressReported = widget({progress: null})

export const Failed = widget({
    type: ETasksExecution.IMPORT_USERS,
    execution_status: ETaskExecutionStatus.FAILED,
    progress: PROGRESS.stopped(),
    logs: FAILED_LOGS,
})
