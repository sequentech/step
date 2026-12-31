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
        ...jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/types/ElectionEventPresentation"
        ),
        ...jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/services/numberFormat"
        ),
        ...jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/services/NumberFormatContext"
        ),
        ...jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/services/percentFormatter"
        ),
        escapeHtml: jest.requireActual<typeof import("@sequentech/ui-core")>(
            "../../../../ui-core/src/services/stringToHtml"
        ).escapeHtml,
    }),
    {virtual: true}
)

jest.mock("@mui/x-data-grid", () => ({DataGrid: () => null}))

import {CandidateResultsChart} from "./CandidateResults"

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

        const slices = await waitFor(() => {
            const nodes = container.querySelectorAll(".apexcharts-series")
            expect(nodes).toHaveLength(2)
            return nodes
        })
        const legend = Array.from(container.querySelectorAll(".seq-tally-results-chart-legend li"))
        expect(legend.map(({textContent}) => textContent)).toEqual([MARKUP_NAME, "Plain name"])

        fireEvent.mouseMove(slices[0])

        await waitFor(() =>
            expect(
                container.querySelector(".apexcharts-tooltip-text-y-label")?.textContent
            ).toContain(MARKUP_NAME)
        )
        expect(container.querySelector(".candidate-name-markup")).toBeNull()
    })

    it("shows the legend in the colours an event's CSS gives to the slices", async () => {
        const css = document.createElement("style")
        css.textContent = ".apexcharts-pie-slice-0 { fill: rgb(1, 2, 3); }"
        document.head.append(css)

        const {container} = render(
            <CandidateResultsChart
                chartName="Election - Contest"
                results={[
                    {id: "candidate-1", name: "Ann", castVotes: 3},
                    {id: "candidate-2", name: "Ben", castVotes: 1},
                ]}
            />
        )
        const markerColors = () =>
            Array.from(
                container.querySelectorAll(".seq-tally-results-chart-legend span"),
                (marker) => getComputedStyle(marker).backgroundColor
            )
        const [, secondColor] = markerColors()

        await waitFor(() => expect(markerColors()).toEqual(["rgb(1, 2, 3)", secondColor]))
        css.remove()
    })
})
