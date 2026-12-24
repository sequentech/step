// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Background tasks of the admin widgets that export files; the document
// boundary they save through is in src/__stories__/downloads.ts.
import type {FetchResult, Operation} from "@apollo/client"
import {expect, waitFor, within} from "storybook/test"
import {EVENT_ID, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import {FIXED_TIME} from "@/__stories__/fixtures"

type Handler = (operation: Operation) => FetchResult

/** GetTaskById answers of the task widget: every started task reports this status. */
export function taskHandler(
    status: "IN_PROGRESS" | "SUCCESS" | "FAILED",
    type: string,
    annotations: Record<string, unknown> = {}
): Record<"GetTaskById", Handler> {
    return {
        GetTaskById: ({variables}) => ({
            data: {
                sequent_backend_tasks_execution: [
                    {
                        id: variables.task_id,
                        tenant_id: TENANT_ID,
                        election_event_id: EVENT_ID,
                        execution_status: status,
                        type,
                        start_at: FIXED_TIME,
                        end_at: status === "IN_PROGRESS" ? null : FIXED_TIME,
                        logs: [{created_date: FIXED_TIME, log_text: `${type} ${status}`}],
                        progress: null,
                        annotations,
                        executed_by_user: "admin",
                    },
                ],
            },
        }),
    }
}

/** The `task_execution` a mutation returns when it starts a background task. */
export const startedTask = (id: string, type: string) => ({
    id,
    name: type,
    execution_status: "IN_PROGRESS",
    created_at: FIXED_TIME,
    start_at: FIXED_TIME,
    end_at: null,
    logs: [],
    annotations: {},
    labels: {},
    executed_by_user: "admin",
    tenant_id: TENANT_ID,
    election_event_id: EVENT_ID,
    type,
})

/** The one axe defect of the widget a started task opens, once the task succeeds. */
export const taskWidgetDefects = {
    expectedFailure: {
        reason: "The task widget's success chip has white text below 4.5 contrast.",
        a11y: ["color-contrast"],
    },
}

/**
 * The export menus stay mounted when closed and hide only when their exit
 * transition ends; until then axe finds their focusable first item.
 */
export const exportMenuHidden = (id = "menu-export-election") =>
    waitFor(() => {
        const root = document.getElementById(id)
        if (!root) throw new Error(`Missing menu ${id}`)
        const menu = within(root).getByRole("menu", {hidden: true})
        expect(getComputedStyle(menu.parentElement ?? menu).visibility).toBe("hidden")
    })
