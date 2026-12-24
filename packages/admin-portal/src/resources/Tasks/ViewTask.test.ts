/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render} from "@testing-library/react"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {ViewTask} from "./ViewTask"

const mockPollInterval = jest.fn()
let mockTasks: Array<{id: string; execution_status: string}> = []

jest.mock("@sequentech/ui-core", () =>
    jest.requireActual("../../../../ui-core/src/types/CoreTypes")
)
jest.mock("@apollo/client", () => ({
    gql: () => "",
    useLazyQuery: () => [jest.fn(), {loading: false}],
    useQuery: (_query: string, options: {pollInterval: number; variables: {task_id: string}}) => {
        mockPollInterval(options.pollInterval)
        const tasks = mockTasks.filter(({id}) => id === options.variables.task_id)
        return {data: tasks.length ? {sequent_backend_tasks_execution: tasks} : undefined}
    },
}))
jest.mock("react-admin", () => ({Button: () => null, useNotify: () => jest.fn()}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 3000, QUERY_POLL_INTERVAL_MS: 30000},
    }),
}))
// CI runs tests before the workspace UI package is built.
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Dialog: () => null,
        theme: {
            palette: {
                warning: {},
                info: {},
                background: {},
            },
        },
    }),
    {virtual: true}
)
jest.mock("@/components/styles/WizardStyles", () => ({
    WizardStyles: new Proxy({}, {get: () => "div"}),
}))
jest.mock("@/components/styles/WidgetStyle", () => ({DownloaButton: () => null}))
jest.mock("@/components/AdminDateTime", () => ({AdminDateTime: () => null}))
jest.mock("@/components/Logs", () => ({Logs: () => null}))
jest.mock("@/components/TaskProgress", () => ({TaskProgressPanel: () => null}))
jest.mock("../Tally/styles", () => ({CancelButton: "button"}))
jest.mock("../User/DownloadDocument", () => ({DownloadDocument: () => null}))
jest.mock("./VoterInformationLetterDocumentAccess", () => ({
    VoterInformationLetterDocumentAccess: () => null,
}))
jest.mock("./useTasksPermissions", () => ({useTasksPermissions: () => ({})}))

const {STARTED, IN_PROGRESS, SUCCESS, FAILED, CANCELLED} = ETaskExecutionStatus

const view = (currTaskId: string) =>
    React.createElement(ViewTask, {currTaskId, goBack: () => undefined})

beforeEach(() => {
    mockPollInterval.mockClear()
    mockTasks = []
})

it.each([
    [STARTED, 3000],
    [IN_PROGRESS, 3000],
    [SUCCESS, 0],
    // The workers can retry it
    [FAILED, 30000],
    [CANCELLED, 30000],
])("asks for a task that is %s every %p ms", (execution_status, interval) => {
    mockTasks = [{id: "task", execution_status}]
    render(view("task"))
    expect(mockPollInterval).toHaveBeenLastCalledWith(interval)
})

it("follows a task until it succeeds, and then the next one", () => {
    const {rerender} = render(view("task"))
    expect(mockPollInterval).toHaveBeenLastCalledWith(3000)

    for (const [execution_status, interval] of [
        [IN_PROGRESS, 3000],
        [FAILED, 30000],
        [IN_PROGRESS, 3000],
        [SUCCESS, 0],
    ] as const) {
        mockTasks = [{id: "task", execution_status}]
        rerender(view("task"))
        expect(mockPollInterval).toHaveBeenLastCalledWith(interval)
    }

    rerender(view("another task"))
    expect(mockPollInterval).toHaveBeenLastCalledWith(3000)
})
