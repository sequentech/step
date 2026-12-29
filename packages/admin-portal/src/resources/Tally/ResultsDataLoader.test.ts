/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, waitFor} from "@testing-library/react"
import {createStore} from "jotai"
import {createResultsDatabase, ResultsRows, withResults} from "@/__mocks__/resultsDatabase"
import {tallyQueryData} from "@/atoms/tally-candidates"
import {ResultsDataLoader} from "./ResultsDataLoader"

jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useApolloClient: jest.fn(),
}))
jest.mock("react-admin", () => ({useTranslate: () => (key: string) => key}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/SettingsContextProvider", () => ({SettingsContext: {}}))
jest.mock("@sequentech/ui-core", () => ({
    isString: (value: unknown) => typeof value === "string",
}))

const loadSnapshot = async (rows: ResultsRows) => {
    const database = await createResultsDatabase({results_event: [{id: "results"}], ...rows})
    const store = createStore()
    const loader = React.createElement(ResultsDataLoader, {
        resultsEventId: "results",
        electionEventId: "event",
        isTallyCompleted: true,
        contests: [],
        electionIds: ["election"],
        databaseName: "document",
    })
    render(withResults(database, null, loader, store))
    await waitFor(() => expect(store.get(tallyQueryData)).not.toBeNull())

    return {
        snapshot: store.get(tallyQueryData)!,
        queries: database.query.mock.calls.map(([sql]) => sql),
    }
}

test("opening the results leaves those of each area in the file", async () => {
    const {queries} = await loadSnapshot({})

    expect(queries.filter((sql) => sql.includes("results_area_contest"))).toEqual([])
})

test("only the areas of an election that have documents are read", async () => {
    const electionArea = {
        election_id: "election",
        area_id: "area",
        name: "Area",
        results_event_id: "results",
    }
    const {snapshot} = await loadSnapshot({
        results_election_area: [
            {...electionArea, id: "with-documents", documents: '{"pdf":"report"}'},
            {...electionArea, id: "without-documents", documents: null},
        ],
    })

    expect(snapshot.sequent_backend_results_election_area.map(({id}) => id)).toEqual([
        "with-documents",
    ])
})

test("every area has its name, in the order of the file", async () => {
    const {snapshot} = await loadSnapshot({
        area: [
            {id: "two", name: "Area two", annotations: "Unused"},
            {id: "one", name: "Area one"},
        ],
    })

    expect(snapshot.sequent_backend_area).toEqual([
        {id: "two", name: "Area two"},
        {id: "one", name: "Area one"},
    ])
})

test("an event without area results still publishes its results", async () => {
    const {snapshot} = await loadSnapshot({
        results_contest: [
            {
                id: "result",
                election_id: "election",
                contest_id: "contest",
                results_event_id: "results",
                documents: '{"pdf":"report"}',
            },
        ],
    })

    expect(snapshot.sqliteDocumentId).toBe("document")
    expect(snapshot.sequent_backend_results_election_area).toEqual([])
    expect(snapshot.sequent_backend_results_contest).toEqual([
        expect.objectContaining({contest_id: "contest", documents: {pdf: "report"}}),
    ])
})
