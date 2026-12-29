/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, cleanup, render, screen, waitFor} from "@testing-library/react"
import {createResultsDatabase, ResultsRows, withResults} from "@/__mocks__/resultsDatabase"
import type {TallyDataSnapshot} from "@/atoms/tally-candidates"
import type {ResultsDatabase} from "@/services/resultsDatabase/resultsDatabase"
import {ICountingAlgorithm} from "@sequentech/ui-core"
import type {ResultsAndParticipation} from "@sequentech/ui-essentials"
import {TallyResultsSectionArea} from "./TallyResultsSectionArea"

type ShownResults = React.ComponentProps<typeof ResultsAndParticipation>

const mockShown = jest.fn()
const mockMounted = jest.fn()

jest.mock("@apollo/client", () => ({gql: jest.fn(), useApolloClient: jest.fn()}))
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
    () => {
        const {useEffect} = jest.requireActual<typeof React>("react")
        return {
            ResultsAndParticipation: (props: unknown) => {
                mockShown(props)
                useEffect(() => mockMounted(), [])
                return "Figures"
            },
        }
    },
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

const loadedResults = {
    sequent_backend_area: [],
    sequent_backend_contest: [{id: "contest"}],
    sequent_backend_candidate: [
        {id: "ada", contest_id: "contest", presentation: "Ada"},
        {id: "ben", contest_id: "contest", presentation: "Ben"},
        {id: "other", contest_id: "other", presentation: "Other"},
    ],
    sequent_backend_results_event: [{id: "results"}],
} as unknown as TallyDataSnapshot

const section = (database: ResultsDatabase, areaId: string, resultsEventId = "results") =>
    withResults(
        database,
        loadedResults,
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

const lastShown = (): ShownResults => mockShown.mock.lastCall![0]

const areFiguresVisible = () =>
    getComputedStyle(screen.getByText("Figures")).visibility === "visible"

beforeEach(() => jest.clearAllMocks())
afterEach(cleanup)

test("shows the figures of the selected area in the selected contest", async () => {
    render(section(await createResultsDatabase(areaRows), "north"))
    await screen.findByText("Figures")

    expect(areFiguresVisible()).toBe(true)
    expect(lastShown().summary).toMatchObject({id: "north", eligibleCensus: 120, totalVotes: 45})
    expect(lastShown().candidates).toEqual([
        expect.objectContaining({id: "ada", name: "Ada", castVotes: 30, winningPosition: 1}),
        expect.objectContaining({id: "ben", name: "Ben", castVotes: 15, winningPosition: 2}),
    ])
})

test("while the figures of another area arrive, those of the earlier one are hidden", async () => {
    const database = await createResultsDatabase(areaRows)
    const {rerender} = render(section(database, "north"))
    await screen.findByText("Figures")
    rerender(section(database, "south"))

    expect(areFiguresVisible()).toBe(false)
    expect(screen.queryByText("Loading")).not.toBeNull()

    await waitFor(() => expect(areFiguresVisible()).toBe(true))
    expect(screen.queryByText("Loading")).toBeNull()
    expect(lastShown().summary?.id).toBe("south")
    expect(lastShown().candidates.map(({castVotes}) => castVotes)).toEqual([11, 20])
})

test("the charts of an area change into those of the next one instead of being drawn again", async () => {
    const database = await createResultsDatabase(areaRows)
    const {rerender} = render(section(database, "north"))
    await screen.findByText("Figures")
    rerender(section(database, "south"))
    await waitFor(() => expect(areFiguresVisible()).toBe(true))

    expect(mockMounted).toHaveBeenCalledTimes(1)
})

test("an event without area results shows no figures and no error", async () => {
    render(section(await createResultsDatabase({}), "north"))
    await screen.findByText("Figures")

    expect(lastShown().summary).toBeNull()
    expect(lastShown().candidates.map(({castVotes}) => castVotes)).toEqual([undefined, undefined])
    expect(screen.queryByRole("alert")).toBeNull()
})

test("a failed query shows an error and no figures", async () => {
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    render(
        section(await createResultsDatabase(areaRows, ["results_area_contest_candidate"]), "north")
    )

    expect((await screen.findByRole("alert")).textContent).toBe("ra.message.error")
    expect(mockShown).not.toHaveBeenCalled()
})

test("waits while the loaded file belongs to other results", async () => {
    const database = await createResultsDatabase(areaRows)
    const {container} = render(section(database, "north", "newer-results"))
    await act(async () => undefined)

    expect(database.query).toHaveBeenCalled()
    expect(container.textContent).toBe("Loading")
    expect(mockShown).not.toHaveBeenCalled()
})
