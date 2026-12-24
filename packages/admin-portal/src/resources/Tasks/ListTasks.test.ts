/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render} from "@testing-library/react"
import {ETaskExecutionStatus} from "@sequentech/ui-core"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {ListTasks} from "./ListTasks"

jest.mock("@sequentech/ui-core", () =>
    jest.requireActual("../../../../ui-core/src/types/CoreTypes")
)

interface IListProps {
    queryOptions: {
        refetchInterval: (query: {state: {data?: {data: Array<unknown>}}}) => number | false
    }
}

let mockListProps: IListProps

jest.mock("@apollo/client", () => ({gql: () => "", useMutation: () => [jest.fn()]}))
jest.mock("react-admin", () => ({
    List: (props: IListProps) => {
        mockListProps = props
        return null
    },
    TextInput: () => null,
    useNotify: () => jest.fn(),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 3000, QUERY_POLL_INTERVAL_MS: 30000},
    }),
}))
// CI runs tests before the workspace UI package is built.
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null}), {virtual: true})
jest.mock("@/components/ActionButons", () => ({ActionsColumn: () => null}))
jest.mock("@/components/ListActions", () => ({ListActions: () => null}))
jest.mock("@/components/ResetFilters", () => ({ResetFilters: () => null}))
jest.mock("@/components/StatusChip", () => ({StatusChip: () => null}))
jest.mock("@/components/ThreeStateDatagridHeader", () => ({ThreeStateDatagridHeader: () => null}))
jest.mock("@/components/styles/FormStyles", () => ({
    FormStyles: {ReservedProgressSpace: "div", ShowProgress: "div"},
}))
jest.mock("../User/DownloadDocument", () => ({DownloadDocument: () => null}))
jest.mock("./useTasksPermissions", () => ({useTasksPermissions: () => ({canReadTasks: true})}))

const {IN_PROGRESS, STARTED, SUCCESS, FAILED} = ETaskExecutionStatus

it.each([
    [[SUCCESS, IN_PROGRESS], 3000],
    [[STARTED], 3000],
    // A task can start at any time, from another screen or by somebody else
    [[SUCCESS, FAILED], 30000],
    [[], 30000],
    [undefined, 30000],
])("with tasks that are %p, it refreshes every %p ms", (statuses, interval) => {
    render(
        React.createElement(ListTasks, {
            onViewTask: jest.fn(),
            electionEventRecord: {id: "event"} as Sequent_Backend_Election_Event,
        })
    )
    const data = statuses && {data: statuses.map((execution_status) => ({execution_status}))}

    expect(mockListProps.queryOptions.refetchInterval({state: {data}})).toBe(interval)
})
