/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, waitFor} from "@testing-library/react"

jest.mock(
    "@sequentech/ui-core",
    () => ({
        ...jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/types/VotingChannel"
        ),
        escapeHtml: jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/services/stringToHtml"
        ).escapeHtml,
        formatPercentOne: (value: number) => `${value}%`,
    }),
    {virtual: true}
)

const mockDataGrid = jest.fn((_props: Record<string, unknown>) => null)
jest.mock("@mui/x-data-grid", () => ({
    DataGrid: (props: Record<string, unknown>) => mockDataGrid(props),
}))

import type {GridColDef, GridSortModel} from "@mui/x-data-grid"
import {CandidateResults, CandidateResultsChart} from "./CandidateResults"
import type {CandidateResultRow} from "./types"

const MARKUP_NAME = '<i class="candidate-name-markup">Ann</i> & Co'

const identityMatrix = () => ({
    a: 1,
    b: 0,
    c: 0,
    d: 1,
    e: 0,
    f: 0,
    inverse: identityMatrix,
    multiply: identityMatrix,
})

beforeAll(() => {
    // apexcharts observes its container and measures SVG elements, which jsdom does not implement.
    window.ResizeObserver = class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
    Object.assign(window.SVGElement.prototype, {
        getBBox: () => ({x: 0, y: 0, width: 10, height: 10}),
        getComputedTextLength: () => 10,
        getScreenCTM: identityMatrix,
        createSVGMatrix: identityMatrix,
    })
})

describe("CandidateResultsChart", () => {
    it("renders candidate names as text in the chart legend and tooltip", async () => {
        const {container} = render(
            <CandidateResultsChart
                chartName="Election - Contest"
                results={[
                    {id: "candidate-1", name: MARKUP_NAME, castVotes: 3},
                    {id: "candidate-2", name: "Plain name", castVotes: 1},
                ]}
            />
        )

        const legendTexts = await waitFor(() => {
            const nodes = container.querySelectorAll(".seq-tally-results-pie__legend-text")
            expect(nodes).toHaveLength(2)
            return nodes
        })
        expect(legendTexts[0].textContent).toBe(MARKUP_NAME)
        expect(legendTexts[1].textContent).toBe("Plain name")
        expect(
            container.querySelector(".seq-tally-results-pie__legend .candidate-name-markup")
        ).toBeNull()

        fireEvent.mouseMove(container.querySelectorAll(".apexcharts-series")[0])

        await waitFor(() =>
            expect(
                container.querySelector(".apexcharts-tooltip-text-y-label")?.textContent
            ).toContain(MARKUP_NAME)
        )
        expect(container.querySelector(".apexcharts-tooltip .candidate-name-markup")).toBeNull()
    })
})

describe("CandidateResults", () => {
    it("sorts candidates by winning position by default, winners first", () => {
        // Configured candidate order, as the portals pass it: the winner is not first.
        const candidates: CandidateResultRow[] = [
            {id: "no-position", name: "Cavill", castVotes: 0, winningPosition: null},
            {id: "third", name: "Eisenberg", castVotes: 0, winningPosition: 3},
            {id: "second", name: "Adams", castVotes: 0, winningPosition: 2},
            {id: "winner", name: "Shelton", castVotes: 1, winningPosition: 1},
        ]

        mockDataGrid.mockClear()
        render(<CandidateResults candidates={candidates} chartName="Election - Contest" />)

        const props = mockDataGrid.mock.calls[mockDataGrid.mock.calls.length - 1][0] as {
            columns: GridColDef<CandidateResultRow>[]
            initialState: {sorting?: {sortModel?: GridSortModel}}
        }
        const sortModel = props.initialState.sorting?.sortModel
        expect(sortModel).toEqual([{field: "winningPosition", sort: "asc"}])

        // Apply the default sort the way the grid does, with the column's own comparator.
        const {field, sort} = sortModel![0]
        const comparator = props.columns.find((column) => column.field === field)!
            .sortComparator! as (left: unknown, right: unknown) => number
        const direction = sort === "desc" ? -1 : 1
        const sortedIds = [...candidates]
            .sort(
                (left, right) =>
                    direction *
                    comparator(
                        left[field as keyof CandidateResultRow],
                        right[field as keyof CandidateResultRow]
                    )
            )
            .map((candidate) => candidate.id)

        expect(sortedIds).toEqual(["winner", "second", "third", "no-position"])
    })
})
