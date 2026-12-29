/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, waitFor} from "@testing-library/react"
import {createStore, Provider} from "jotai"
import {createResultsDatabase, ResultsRows} from "@/__mocks__/resultsDatabase"
import {tallyQueryData} from "@/atoms/tally-candidates"
import {DatabaseContext} from "@/hooks/useSQLiteDatabase"
import {ResultsDataLoader} from "./ResultsDataLoader"

jest.mock("idb", () => ({}))
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useQuery: () => ({loading: false}),
}))
jest.mock("react-admin", () => ({useTranslate: () => (key: string) => key}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/SettingsContextProvider", () => ({SettingsContext: {}}))
jest.mock("@sequentech/ui-core", () => ({
    isString: (value: unknown) => typeof value === "string",
}))

const areaContest = {
    id: "area-contest",
    election_id: "election",
    contest_id: "contest",
    area_id: "area",
    results_event_id: "results",
}

const loadSnapshot = async (rows: ResultsRows) => {
    const database = await createResultsDatabase({results_event: [{id: "results"}], ...rows})
    const prepare = jest.spyOn(database, "prepare")
    const store = createStore()
    render(
        React.createElement(
            DatabaseContext.Provider,
            {
                value: {
                    databases: new Map([["document", database]]),
                    addDatabase: jest.fn(),
                    removeDatabase: jest.fn(),
                },
            },
            React.createElement(
                Provider,
                {store},
                React.createElement(ResultsDataLoader, {
                    resultsEventId: "results",
                    electionEventId: "event",
                    isTallyCompleted: true,
                    contests: [],
                    electionIds: ["election"],
                    databaseName: "document",
                })
            )
        )
    )
    await waitFor(() => expect(store.get(tallyQueryData)).not.toBeNull())

    return {
        snapshot: store.get(tallyQueryData)!,
        queries: prepare.mock.calls.map(([sql]) => sql),
    }
}

test("opening the results leaves the figures of each area in the file", async () => {
    const {snapshot, queries} = await loadSnapshot({
        results_area_contest: [
            {...areaContest, total_votes: 12, documents: '{"pdf":"report"}'},
            {...areaContest, id: "earlier", results_event_id: "earlier-results"},
        ],
        results_area_contest_candidate: [{...areaContest, candidate_id: "candidate"}],
    })

    expect(snapshot.sequent_backend_results_area_contest).toEqual([
        {
            election_id: "election",
            contest_id: "contest",
            area_id: "area",
            results_event_id: "results",
        },
    ])
    expect(queries.filter((sql) => sql.includes("results_area_contest_candidate"))).toEqual([])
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

test("every area keeps its name and annotations", async () => {
    const {snapshot} = await loadSnapshot({
        area: [
            {id: "one", name: "Area one", annotations: '{"key":"value"}', description: "Unused"},
            {id: "two", name: "Area two"},
        ],
    })

    expect(snapshot.sequent_backend_area).toEqual([
        {id: "one", name: "Area one", annotations: '{"key":"value"}'},
        {id: "two", name: "Area two", annotations: null},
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
    expect(snapshot.sequent_backend_results_area_contest).toEqual([])
    expect(snapshot.sequent_backend_results_election_area).toEqual([])
    expect(snapshot.sequent_backend_results_contest).toEqual([
        expect.objectContaining({contest_id: "contest", documents: {pdf: "report"}}),
    ])
})
