/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react"
import {createResultsDatabase, withResults} from "@/__mocks__/resultsDatabase"
import {MiruExport} from "./MiruExport"

jest.mock("@apollo/client", () => ({gql: jest.fn(), useApolloClient: jest.fn()}))
jest.mock("react-admin", () => ({useTranslate: () => (key: string) => key}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {name: string}) => options?.name ?? key,
    }),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({theme: {palette: {primary: {dark: "black"}, white: "white"}}}),
    {virtual: true}
)

type AreaResult = {contest_id: string; area_id: string}

const handleClose = jest.fn()
const onAreasShown = jest.fn()
const onCreateTransmissionPackage = jest.fn()

const contests = [
    {id: "first", election_id: "election"},
    {id: "second", election_id: "election"},
    {id: "other", election_id: "other-election"},
]

const renderAreas = async (areas: string[], results: AreaResult[]) => {
    const database = await createResultsDatabase({
        contest: contests,
        results_area_contest: results,
    })
    const {container} = render(
        withResults(
            database,
            {sequent_backend_area: areas.map((id) => ({id, name: `Area ${id}`}))},
            React.createElement(MiruExport, {
                electionId: "election",
                handleClose,
                onAreasShown,
                onCreateTransmissionPackage,
            })
        )
    )
    const loadingEntry = () => screen.queryByRole("menuitem", {name: "loading"})
    expect(loadingEntry()).not.toBeNull()
    await waitFor(() => expect(loadingEntry()).toBeNull())
    return container
}

const inElection = (areaId: string) => ({contest_id: "first", area_id: areaId})
const listed = () => screen.queryAllByRole("menuitem").map((entry) => entry.textContent)

beforeEach(() => jest.clearAllMocks())
afterEach(cleanup)

test("lists the areas with results in the election once, in the order of the areas", async () => {
    await renderAreas(
        ["c", "a", "b", "without-results"],
        [
            inElection("a"),
            inElection("b"),
            {contest_id: "second", area_id: "a"},
            {contest_id: "other", area_id: "without-results"},
            inElection("c"),
        ]
    )

    expect(listed()).toEqual(["Area c", "Area a", "Area b"])
    expect(onAreasShown).toHaveBeenCalledTimes(1)
})

test("choosing an area closes the menu and creates its transmission package", async () => {
    await renderAreas(["a", "b"], [inElection("a"), inElection("b")])
    fireEvent.click(screen.getByText("Area b"))

    expect(handleClose).toHaveBeenCalledTimes(1)
    expect(onCreateTransmissionPackage.mock.calls).toEqual([
        [{area_id: "b", election_id: "election"}],
    ])
})

test("lists no areas in an event without area results", async () => {
    await renderAreas(["a", "b"], [])

    expect(listed()).toEqual([])
})

test("a failed query shows an error", async () => {
    jest.spyOn(console, "error").mockImplementation(() => undefined)
    const database = await createResultsDatabase({}, ["results_area_contest"])
    render(
        withResults(
            database,
            {},
            React.createElement(MiruExport, {
                electionId: "election",
                handleClose,
                onCreateTransmissionPackage,
            })
        )
    )

    expect(await screen.findByText("ra.message.error")).toBeTruthy()
})

test("draws all the areas of a list of 1,000", async () => {
    const areas = Array.from({length: 1000}, (_, index) => `${index}`)
    await renderAreas(areas, areas.map(inElection))

    expect(listed()).toEqual(areas.map((area) => `Area ${area}`))
})

test("a longer list only draws the areas in view", async () => {
    const areas = Array.from({length: 5000}, (_, index) => `${index}`)
    const container = await renderAreas(areas, areas.map(inElection))

    expect(listed().length).toBeLessThan(200)
    expect(listed()[0]).toBe("Area 0")

    const list = container.firstElementChild!
    const entryHeight = parseFloat(
        getComputedStyle(screen.getByText("Area 0").closest("li")!).height
    )
    fireEvent.scroll(list, {target: {scrollTop: 4000 * entryHeight}})

    expect(listed().length).toBeLessThan(200)
    expect(listed()).toContain("Area 4000")
    fireEvent.click(screen.getByText("Area 4000"))
    expect(onCreateTransmissionPackage).toHaveBeenCalledWith({
        area_id: "4000",
        election_id: "election",
    })
})
