/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, cleanup, render, waitFor} from "@testing-library/react"
import {createResultsDatabase, ResultsRows, withResults} from "@/__mocks__/resultsDatabase"
import type {ExportElectionMenu} from "@/components/tally/ExportElectionMenu"
import type {Sequent_Backend_Tally_Session} from "@/gql/graphql"
import type {ResultsSelectorTabs} from "@sequentech/ui-essentials"
import {TallyResults} from "./TallyResults"

const mockMenu = jest.fn()
let mockAreaId = "north"

jest.mock("@apollo/client", () => ({gql: jest.fn(), useApolloClient: jest.fn()}))
jest.mock("react-admin", () => ({useRecordContext: () => ({presentation: {}})}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({
    useAliasRenderer: () => (contest: {id: string}) => `Name of ${contest.id}`,
}))
jest.mock("@/hooks/useDefaultElectionLang", () => ({getDefaultElectionLang: () => "en"}))
jest.mock("../ElectionEvent/useKeysPermissions", () => ({
    useKeysPermissions: () => ({canExportCeremony: true}),
}))
jest.mock("./TallyElectionsResults", () => ({}))
jest.mock("./TallyResultsSectionGlobal", () => ({}))
jest.mock("./TallyResultsSectionArea", () => ({}))
jest.mock("./utils", () => ({}))
jest.mock("@/components/tally/ExportElectionMenu", () => ({
    ExportElectionMenu: (props: unknown) => {
        mockMenu(props)
        return "Actions"
    },
}))
jest.mock("@sequentech/ui-core", () => ({
    parseEntityPresentation: (value: unknown) => value,
    sortByPresentationOrder: (rows: unknown) => rows,
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        ResultsSelectorTabs: ({
            renderAreaActions,
        }: React.ComponentProps<typeof ResultsSelectorTabs>) =>
            renderAreaActions?.({
                electionId: "election",
                contestId: "contest",
                areaId: mockAreaId,
                election: {id: "election", label: "", data: {election_event_id: "event"}},
                contest: {id: "contest", label: "", data: {id: "contest"}},
                area: {id: mockAreaId, label: ""},
            }),
    }),
    {virtual: true}
)

const north = {
    election_id: "election",
    contest_id: "contest",
    area_id: "north",
    results_event_id: "results",
}

const documentsOf = (areaId: string) => ({documents: {pdf: areaId}})

const renderAreaMenu = async (rows: ResultsRows) => {
    const database = await createResultsDatabase(rows)
    const page = () =>
        withResults(
            database,
            {},
            React.createElement(TallyResults, {
                tally: {id: "tally"} as Sequent_Backend_Tally_Session,
                resultsEventId: "results",
                completeElectionIds: ["election"],
                onCreateTransmissionPackage: jest.fn(),
            })
        )
    const {container, rerender} = render(page())
    await waitFor(() => expect(database.query).toHaveBeenCalled())
    await act(async () => undefined)

    return {
        container,
        selectArea: (areaId: string) => {
            mockAreaId = areaId
            rerender(page())
        },
    }
}

const lastDocuments = () => {
    const {documentsList}: React.ComponentProps<typeof ExportElectionMenu> =
        mockMenu.mock.lastCall![0]
    return documentsList
}

beforeEach(() => {
    mockAreaId = "north"
    mockMenu.mockClear()
})
afterEach(cleanup)

test("the selected area offers its own documents", async () => {
    await renderAreaMenu({
        results_area_contest: [
            {...north, area_id: "south", documents: '{"pdf":"south"}'},
            {...north, results_event_id: "earlier", documents: '{"pdf":"earlier"}'},
            {...north, documents: '{"pdf":"north"}'},
        ],
    })

    expect(lastDocuments()).toEqual([
        {...documentsOf("north"), name: "Name of contest", class_type: "contest-area"},
    ])
})

test("the menu can't be used while the documents of another area arrive", async () => {
    const {container, selectArea} = await renderAreaMenu({
        results_area_contest: [
            {...north, documents: '{"pdf":"north"}'},
            {...north, area_id: "south", documents: '{"pdf":"south"}'},
        ],
    })
    const isVisible = () => getComputedStyle(container.firstElementChild!).visibility
    expect(isVisible()).toBe("visible")

    selectArea("south")
    expect(isVisible()).toBe("hidden")
    await waitFor(() => expect(isVisible()).toBe("visible"))
    expect(lastDocuments()).toEqual([expect.objectContaining(documentsOf("south"))])
})

test.each<[string, ResultsRows]>([
    ["an area without documents", {results_area_contest: [{...north, documents: null}]}],
    ["an event without area results", {}],
])("%s offers nothing to export", async (_, rows) => {
    const {container} = await renderAreaMenu(rows)

    expect(container.textContent).toBe("")
    expect(mockMenu).not.toHaveBeenCalled()
})
