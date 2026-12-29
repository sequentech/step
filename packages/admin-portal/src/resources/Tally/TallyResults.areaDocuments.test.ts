/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render} from "@testing-library/react"
import {createStore, Provider} from "jotai"
import {createResultsDatabase, ResultsRows} from "@/__mocks__/resultsDatabase"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import type {ExportElectionMenu} from "@/components/tally/ExportElectionMenu"
import type {Sequent_Backend_Tally_Session} from "@/gql/graphql"
import type {ResultsSelectorTabs} from "@sequentech/ui-essentials"
import {TallyResults} from "./TallyResults"

const mockMenu = jest.fn()

jest.mock("idb", () => ({}))
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useQuery: jest.fn(),
}))
jest.mock("react-admin", () => ({useRecordContext: () => ({presentation: {}})}))
jest.mock("@mui/material", () => ({}))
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
                areaId: "north",
                election: {id: "election", label: "", data: {election_event_id: "event"}},
                contest: {id: "contest", label: "", data: {id: "contest"}},
                area: {id: "north", label: ""},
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

const renderAreaMenu = async (rows: ResultsRows) => {
    const store = createStore()
    store.set(tallyQueryData, {database: await createResultsDatabase(rows)} as TallyDataSnapshot)
    const {container} = render(
        React.createElement(
            Provider,
            {store},
            React.createElement(TallyResults, {
                tally: {id: "tally"} as Sequent_Backend_Tally_Session,
                resultsEventId: "results",
                completeElectionIds: ["election"],
                onCreateTransmissionPackage: jest.fn(),
            })
        )
    )
    return container.textContent
}

beforeEach(() => mockMenu.mockClear())

test("the selected area offers its own documents", async () => {
    await renderAreaMenu({
        results_area_contest: [
            {...north, area_id: "south", documents: '{"pdf":"south"}'},
            {...north, results_event_id: "earlier", documents: '{"pdf":"earlier"}'},
            {...north, documents: '{"pdf":"north"}'},
        ],
    })

    const {documentsList}: React.ComponentProps<typeof ExportElectionMenu> =
        mockMenu.mock.lastCall![0]
    expect(documentsList).toEqual([
        {documents: {pdf: "north"}, name: "Name of contest", class_type: "contest-area"},
    ])
})

test.each<[string, ResultsRows]>([
    ["an area without documents", {results_area_contest: [{...north, documents: null}]}],
    ["an event without area results", {}],
])("%s offers nothing to export", async (_, rows) => {
    expect(await renderAreaMenu(rows)).toBe("")
    expect(mockMenu).not.toHaveBeenCalled()
})
