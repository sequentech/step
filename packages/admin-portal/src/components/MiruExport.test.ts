/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {cleanup, fireEvent, render, screen} from "@testing-library/react"
import {createStore, Provider} from "jotai"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import {MiruExport} from "./MiruExport"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (_: string, {name}: {name: string}) => name}),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({theme: {palette: {primary: {dark: "black"}, white: "white"}}}),
    {virtual: true}
)

const handleClose = jest.fn()
const onCreateTransmissionPackage = jest.fn()

const renderAreas = (areas: string[], results: Array<{election_id: string; area_id: string}>) => {
    const store = createStore()
    store.set(tallyQueryData, {
        sequent_backend_area: areas.map((id) => ({id, name: `Area ${id}`})),
        sequent_backend_results_area_contest: results,
    } as TallyDataSnapshot)

    return render(
        React.createElement(
            Provider,
            {store},
            React.createElement(MiruExport, {
                electionId: "election",
                handleClose,
                onCreateTransmissionPackage,
            })
        )
    )
}

const inElection = (areaId: string) => ({election_id: "election", area_id: areaId})
const listed = () => screen.queryAllByRole("menuitem").map((entry) => entry.textContent)

beforeEach(() => jest.clearAllMocks())
afterEach(cleanup)

test("lists the areas with results in the election once, in the order of the areas", () => {
    renderAreas(
        ["c", "a", "b", "without-results"],
        [
            inElection("a"),
            inElection("b"),
            inElection("a"),
            {election_id: "other", area_id: "without-results"},
            inElection("c"),
        ]
    )

    expect(listed()).toEqual(["Area c", "Area a", "Area b"])
})

test("choosing an area closes the menu and creates its transmission package", () => {
    renderAreas(["a", "b"], [inElection("a"), inElection("b")])
    fireEvent.click(screen.getByText("Area b"))

    expect(handleClose).toHaveBeenCalledTimes(1)
    expect(onCreateTransmissionPackage.mock.calls).toEqual([
        [{area_id: "b", election_id: "election"}],
    ])
})

test("lists no areas in an event without area results", () => {
    renderAreas(["a", "b"], [])

    expect(listed()).toEqual([])
})

test("draws all the areas of a list of 1,000", () => {
    const areas = Array.from({length: 1000}, (_, index) => `${index}`)
    renderAreas(areas, areas.map(inElection))

    expect(listed()).toEqual(areas.map((area) => `Area ${area}`))
})

test("a longer list only draws the areas in view", () => {
    const areas = Array.from({length: 77_000}, (_, index) => `${index}`)
    const {container} = renderAreas(areas, areas.map(inElection))

    expect(listed().length).toBeLessThan(200)
    expect(listed()[0]).toBe("Area 0")

    const list = container.firstElementChild!
    const entryHeight = parseFloat(
        getComputedStyle(screen.getByText("Area 0").closest("li")!).height
    )
    fireEvent.scroll(list, {target: {scrollTop: 40_000 * entryHeight}})

    expect(listed().length).toBeLessThan(200)
    expect(listed()).toContain("Area 40000")
    fireEvent.click(screen.getByText("Area 40000"))
    expect(onCreateTransmissionPackage).toHaveBeenCalledWith({
        area_id: "40000",
        election_id: "election",
    })
})
