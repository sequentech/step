/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, render, screen} from "@testing-library/react"
import {createStore, Provider} from "jotai"
import type {Database} from "sql.js"
import {createResultsDatabase, ResultsRows} from "@/__mocks__/resultsDatabase"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import {ICountingAlgorithm} from "@sequentech/ui-core"
import type {ResultsAndParticipation} from "@sequentech/ui-essentials"
import {TallyResultsSectionArea} from "./TallyResultsSectionArea"

type ShownResults = React.ComponentProps<typeof ResultsAndParticipation>

const mockShown = jest.fn()

jest.mock("idb", () => ({}))
jest.mock("@apollo/client", () => ({
    gql: (parts: TemplateStringsArray) => parts.join(""),
    useQuery: jest.fn(),
}))
jest.mock("react-admin", () => ({
    useRecordContext: () => ({presentation: {}}),
    useTranslate: () => (key: string) => key,
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@/hooks/useAliasRenderer", () => ({useAliasRenderer: () => (name: string) => name}))
jest.mock("@/hooks/useDefaultElectionLang", () => ({useDefaultElectionLang: () => "en"}))
jest.mock("./TallyElectionsResults", () => ({LoadingResults: () => "Loading"}))
jest.mock("@sequentech/ui-core", () => ({
    EElectionEventWeightedVotingPolicy: {},
    ICountingAlgorithm: {
        INSTANT_RUNOFF: "instant-runoff",
        PLURALITY_AT_LARGE: "plurality-at-large",
    },
    TallySheetVotingChannel: {},
    VotingStatusChannel: {},
    parseEntityPresentation: () => undefined,
    sortByPresentationOrder: (rows: unknown) => rows,
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        ResultsAndParticipation: (props: unknown) => {
            mockShown(props)
            return "Figures"
        },
    }),
    {virtual: true}
)

const contest = {election_id: "election", contest_id: "contest", results_event_id: "results"}

const areaRows: ResultsRows = {
    results_area_contest: [
        {...contest, id: "other-contest", contest_id: "other", area_id: "north", total_votes: 1},
        {...contest, id: "other-election", election_id: "other", area_id: "north", total_votes: 2},
        {...contest, id: "earlier", results_event_id: "earlier", area_id: "north", total_votes: 3},
        {...contest, id: "north", area_id: "north", elegible_census: 120, total_votes: 45},
        {...contest, id: "south", area_id: "south", elegible_census: 80, total_votes: 31},
    ],
    results_area_contest_candidate: [
        {...contest, contest_id: "other", area_id: "north", candidate_id: "ada", cast_votes: 1},
        {...contest, election_id: "other", area_id: "north", candidate_id: "ada", cast_votes: 2},
        {...contest, results_event_id: "earlier", area_id: "north", candidate_id: "ada"},
        {...contest, area_id: "north", candidate_id: "ada", cast_votes: 30, winning_position: 1},
        {...contest, area_id: "north", candidate_id: "ben", cast_votes: 15, winning_position: 2},
        {...contest, area_id: "south", candidate_id: "ada", cast_votes: 11, winning_position: 2},
        {...contest, area_id: "south", candidate_id: "ben", cast_votes: 20, winning_position: 1},
    ],
}

const rowsInMemory = {
    sequent_backend_area: [],
    sequent_backend_contest: [{id: "contest"}],
    sequent_backend_candidate: [
        {id: "ada", contest_id: "contest", presentation: "Ada"},
        {id: "ben", contest_id: "contest", presentation: "Ben"},
        {id: "other", contest_id: "other", presentation: "Other"},
    ],
    sequent_backend_results_event: [{id: "results"}],
}

const section = (database: Database, areaId: string, resultsEventId = "results") => {
    const store = createStore()
    store.set(tallyQueryData, {...rowsInMemory, database} as unknown as TallyDataSnapshot)

    return React.createElement(
        Provider,
        {store},
        React.createElement(TallyResultsSectionArea, {
            areaId,
            contestId: "contest",
            electionId: "election",
            electionEventId: "event",
            tenantId: "tenant",
            resultsEventId,
            counting_algorithm: ICountingAlgorithm.PLURALITY_AT_LARGE,
        })
    )
}

const lastShown = (): ShownResults => mockShown.mock.lastCall![0]

beforeEach(() => mockShown.mockClear())
afterEach(cleanup)

test("shows the figures of the selected area in the selected contest", async () => {
    render(section(await createResultsDatabase(areaRows), "north"))

    expect(lastShown().summary).toMatchObject({id: "north", eligibleCensus: 120, totalVotes: 45})
    expect(lastShown().candidates).toEqual([
        expect.objectContaining({id: "ada", name: "Ada", castVotes: 30, winningPosition: 1}),
        expect.objectContaining({id: "ben", name: "Ben", castVotes: 15, winningPosition: 2}),
    ])
})

test("selecting another area shows its figures at once, never those of the earlier one", async () => {
    const database = await createResultsDatabase(areaRows)
    const {rerender, container} = render(section(database, "north"))
    mockShown.mockClear()
    rerender(section(database, "south"))

    expect(container.textContent).toBe("Figures")
    expect(mockShown.mock.calls.map(([{summary}]) => summary.id)).toEqual(
        mockShown.mock.calls.map(() => "south")
    )
    expect(lastShown().candidates.map(({castVotes}) => castVotes)).toEqual([11, 20])
})

test("an event without area results shows no figures and no error", async () => {
    render(section(await createResultsDatabase({}), "north"))

    expect(lastShown().summary).toBeNull()
    expect(lastShown().candidates.map(({castVotes}) => castVotes)).toEqual([undefined, undefined])
    expect(screen.queryByRole("alert")).toBeNull()
})

test("a failed query shows an error and no figures", async () => {
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    const database = await createResultsDatabase(areaRows)
    database.run("DROP TABLE results_area_contest_candidate")
    render(section(database, "north"))

    expect(screen.getByRole("alert").textContent).toBe("ra.message.error")
    expect(mockShown).not.toHaveBeenCalled()
})

test("waits while the loaded file belongs to other results", async () => {
    const {container} = render(
        section(await createResultsDatabase(areaRows), "north", "newer-results")
    )

    expect(container.textContent).toBe("Loading")
    expect(mockShown).not.toHaveBeenCalled()
})
