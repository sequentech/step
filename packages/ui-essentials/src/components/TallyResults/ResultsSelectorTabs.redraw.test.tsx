/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen} from "@testing-library/react"

const mockDrawTab = jest.fn()

jest.mock("@mui/material", () => {
    const material = jest.requireActual<typeof import("@mui/material")>("@mui/material")
    const Tab = (props: React.ComponentProps<typeof material.Tab>) => {
        mockDrawTab(props.label)
        return <material.Tab {...props} />
    }
    return {...material, Tab}
})

import {ResultsSelectorTabs, ResultsSelectorTabsProps} from "./ResultsSelectorTabs"

const elections = [{id: "election", label: "Election"}]
const contests = ["Mayor", "Council", "Referendum", "Board"].map((label) => ({id: label, label}))
const areas = [
    {id: null, label: "Global"},
    {id: "north", label: "North"},
    {id: "south", label: "South"},
]

const selectorProps: ResultsSelectorTabsProps = {
    labels: {elections: "Elections", contests: "Contests", areas: "Areas", empty: "Empty"},
    elections,
    getContests: () => contests,
    getAreas: () => areas,
    renderResult: ({contestId, areaId}) => `Results of ${contestId} in ${areaId}`,
}

const drawnTabs = () => new Set(mockDrawTab.mock.calls.map(([label]) => label))

beforeAll(() => {
    window.ResizeObserver = class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
})

beforeEach(() => {
    mockDrawTab.mockClear()
})

test("a new selection only redraws the tabs that change", () => {
    render(<ResultsSelectorTabs {...selectorProps} />)
    expect(drawnTabs().size).toBe(elections.length + contests.length + areas.length)

    mockDrawTab.mockClear()
    fireEvent.click(screen.getByRole("tab", {name: "Council"}))
    expect(screen.getByText("Results of Council in null")).toBeTruthy()
    expect(drawnTabs()).toEqual(new Set(["Mayor", "Council"]))

    mockDrawTab.mockClear()
    fireEvent.click(screen.getByRole("tab", {name: "South"}))
    expect(screen.getByText("Results of Council in south")).toBeTruthy()
    expect(drawnTabs()).toEqual(new Set(["Global", "South"]))
})

test("a tab selects its option after the options change", async () => {
    const {rerender} = render(<ResultsSelectorTabs {...selectorProps} />)

    const otherContests = contests.map(({id, label}) => ({id: `new ${id}`, label}))
    await act(async () =>
        rerender(<ResultsSelectorTabs {...selectorProps} getContests={() => otherContests} />)
    )
    fireEvent.click(screen.getByRole("tab", {name: "Referendum"}))

    expect(screen.getByText("Results of new Referendum in null")).toBeTruthy()
})
