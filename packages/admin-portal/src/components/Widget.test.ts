/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, cleanup, fireEvent, render, screen} from "@testing-library/react"
import {createTheme, ThemeProvider} from "@mui/material/styles"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {ETasksExecution} from "@/types/tasksExecution"
import {WidgetsContextProvider, useWidgetStore} from "@/providers/WidgetsContextProvider"

jest.mock("@sequentech/ui-core", () => jest.requireActual("../../../ui-core/src/types/CoreTypes"))

const TASK_ID = "task-1"

let mockTask:
    | {type: string; execution_status: string; logs: Array<unknown>; progress?: unknown}
    | undefined
// Like Apollo, return the same result object while the task is unchanged.
let mockData: {sequent_backend_tasks_execution: Array<unknown>} | undefined

jest.mock("@apollo/client", () => ({
    useQuery: (_query: unknown, options: {skip: boolean}) => {
        if (options.skip || !mockTask) {
            return {data: undefined}
        }
        if (mockData?.sequent_backend_tasks_execution[0] !== mockTask) {
            mockData = {sequent_backend_tasks_execution: [mockTask]}
        }
        return {data: mockData}
    },
}))
jest.mock("@/queries/GetTaskById", () => ({GET_TASK_BY_ID: "query"}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({hasRole: () => true}),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 1000, QUERY_POLL_INTERVAL_MS: 5000},
    }),
}))
jest.mock("@/resources/Tasks/ViewTask", () => ({ViewTask: () => null}))
jest.mock("@/resources/User/DownloadDocument", () => ({DownloadDocument: () => null}))
jest.mock("./ReportManifestDownload", () => ({ReportManifestDownload: () => null}))
jest.mock("@/hooks/useZonedFormat", () => ({
    useEventZonedFormat: () => ({format: (value: unknown) => String(value)}),
}))
jest.mock("@sequentech/ui-essentials", () => ({ProblemList: () => null, readProblems: () => []}), {
    virtual: true,
})
jest.mock("react-admin", () => ({Button: "button"}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("./StatusChip", () => ({
    StatusChip: ({status}: {status: string}) =>
        require("react").createElement("span", {"data-testid": "widget-status"}, status),
}))

let store: ReturnType<typeof useWidgetStore>

const StoreProbe: React.FC = () => {
    store = useWidgetStore()
    return null
}

const baseTheme = createTheme()
const theme = {...baseTheme, palette: {...baseTheme.palette, customGrey: {main: "#4b4b4b"}}}

const renderWidgets = () =>
    render(
        React.createElement(
            ThemeProvider,
            {theme},
            React.createElement(WidgetsContextProvider, null, React.createElement(StoreProbe, null))
        )
    )

beforeEach(() => {
    mockTask = undefined
    mockData = undefined
})

afterEach(cleanup)

describe("Widget", () => {
    it("shows a request that fails before any task exists as failed", () => {
        renderWidgets()
        const [addWidget, , updateWidgetFail] = store

        let identifier = ""
        act(() => {
            identifier = addWidget(ETasksExecution.EXPORT_ELECTION_EVENT, undefined).identifier
        })
        expect(screen.getByTestId("widget-status").textContent).toBe(
            ETaskExecutionStatus.IN_PROGRESS
        )

        act(() => updateWidgetFail(identifier))

        expect(screen.getByTestId("widget-status").textContent).toBe(ETaskExecutionStatus.FAILED)
        expect(screen.getByRole("button", {expanded: true})).toBeTruthy()
    })

    it("keeps following the task once the request returns one", () => {
        renderWidgets()
        const [addWidget, setWidgetTaskId] = store
        mockTask = {
            type: ETasksExecution.EXPORT_ELECTION_EVENT,
            execution_status: ETaskExecutionStatus.SUCCESS,
            logs: [],
        }

        act(() => {
            const {identifier} = addWidget(ETasksExecution.EXPORT_ELECTION_EVENT, undefined)
            setWidgetTaskId(identifier, TASK_ID)
        })

        expect(screen.getByTestId("widget-status").textContent).toBe(ETaskExecutionStatus.SUCCESS)
    })

    it("keeps the polled task status when the request is marked failed after the task starts", () => {
        renderWidgets()
        const [addWidget, setWidgetTaskId, updateWidgetFail] = store
        mockTask = {
            type: ETasksExecution.IMPORT_USERS,
            execution_status: ETaskExecutionStatus.SUCCESS,
            logs: [],
        }

        let identifier = ""
        act(() => {
            identifier = addWidget(ETasksExecution.IMPORT_USERS, undefined).identifier
            setWidgetTaskId(identifier, TASK_ID)
        })
        expect(screen.getByTestId("widget-status").textContent).toBe(ETaskExecutionStatus.SUCCESS)

        act(() => updateWidgetFail(identifier))

        expect(screen.getByTestId("widget-status").textContent).toBe(ETaskExecutionStatus.SUCCESS)
    })

    it.each([
        [ETaskExecutionStatus.IN_PROGRESS, "false"],
        [ETaskExecutionStatus.FAILED, "true"],
    ])("shows the progress of a task that is %s without opening it", (status, expanded) => {
        renderWidgets()
        const [addWidget, setWidgetTaskId] = store
        mockTask = {
            type: ETasksExecution.GENERATE_BALLOT_PUBLICATION,
            execution_status: status,
            logs: [],
            progress: {percentage: 47, message: {text: "Uploading ballot files"}},
        }

        act(() => {
            const {identifier} = addWidget(ETasksExecution.GENERATE_BALLOT_PUBLICATION, undefined)
            setWidgetTaskId(identifier, TASK_ID)
        })

        expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("47")
        expect(screen.getByText("Uploading ballot files")).toBeTruthy()
        expect(screen.getByText("47%")).toBeTruthy()
        expect(screen.getAllByRole("button", {expanded: expanded === "true"})).toHaveLength(1)
    })

    it("shows a moving bar while the task reports nothing, and opens its logs", () => {
        renderWidgets()
        act(() => {
            store[0](ETasksExecution.EXPORT_ELECTION_EVENT, undefined)
        })

        expect(screen.getByRole("progressbar").hasAttribute("aria-valuenow")).toBe(false)
        expect(screen.queryByText("widget.logs")).toBeNull()
        fireEvent.click(screen.getByRole("button", {name: "tasksScreen.widget.showLogs"}))
        expect(screen.getByText("widget.logs")).toBeTruthy()
        expect(screen.getByRole("button", {name: "tasksScreen.widget.hideLogs"})).toBeTruthy()
    })

    it("shows the latest log line, also when another one arrives", () => {
        const height = jest
            .spyOn(HTMLElement.prototype, "scrollHeight", "get")
            .mockImplementation(function (this: HTMLElement) {
                return this.querySelectorAll("tr").length * 32
            })
        const log = {created_date: "2026-12-23T10:02:11Z", log_text: "Built 7,000 ballots"}
        const running = {
            type: ETasksExecution.GENERATE_BALLOT_PUBLICATION,
            execution_status: ETaskExecutionStatus.IN_PROGRESS,
        }
        mockTask = {...running, logs: [log, log, log, log]}
        const {container} = renderWidgets()
        act(() => {
            const {identifier} = store[0](ETasksExecution.GENERATE_BALLOT_PUBLICATION, undefined)
            store[1](identifier, TASK_ID)
        })

        fireEvent.click(screen.getByRole("button", {name: "tasksScreen.widget.showLogs"}))
        expect(container.querySelector(".logs-box")?.scrollTop).toBe(4 * 32)

        mockTask = {...running, logs: [log, log, log, log, log]}
        act(() => {
            store[0](ETasksExecution.IMPORT_USERS, undefined)
        })
        expect(container.querySelector(".logs-box")?.scrollTop).toBe(5 * 32)
        height.mockRestore()
    })
})
