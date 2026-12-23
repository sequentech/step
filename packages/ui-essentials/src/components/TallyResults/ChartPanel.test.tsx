// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {renderToStaticMarkup} from "react-dom/server"
import {render} from "@testing-library/react"
import {Chart, PieChart, pieChartOptions} from "./ChartPanel"
import {TALLY_RESULTS_PIE_COLORS} from "./constants"

jest.mock("react-apexcharts", () => {
    const react = jest.requireActual<typeof import("react")>("react")
    return {
        __esModule: true,
        default: ({options}: import("react-apexcharts").Props) => {
            const legend = globalThis.document.createElement("div")
            const el = globalThis.document.createElement("div")
            legend.className = "apexcharts-legend"
            el.append(legend)
            options?.chart?.events?.mounted?.({el})
            const mountedIndex = legend.tabIndex
            legend.tabIndex = -1
            options?.chart?.events?.updated?.({el})
            options?.chart?.events?.mounted?.({el: globalThis.document.createElement("div")})
            return react.createElement("div", {
                "data-mounted-index": mountedIndex,
                "data-updated-index": legend.tabIndex,
            })
        },
    }
})

it("makes the rendered legend keyboard reachable on initial and updated charts", () => {
    const mounted = jest.fn()
    const updated = jest.fn()
    const markup = renderToStaticMarkup(<Chart options={{chart: {events: {mounted, updated}}}} />)
    expect(markup).toContain('data-mounted-index="0"')
    expect(markup).toContain('data-updated-index="0"')
    expect(mounted).toHaveBeenCalledTimes(2)
    expect(updated).toHaveBeenCalledTimes(1)
})

it("keeps legends keyboard reachable when the caller supplies no options or callbacks", () => {
    expect(renderToStaticMarkup(<Chart />)).toContain('data-updated-index="0"')
    expect(renderToStaticMarkup(<Chart options={{chart: {}}} />)).toContain(
        'data-mounted-index="0"'
    )
})

it("leaves the legend to PieChart and the percentage off slices too thin to hold it", () => {
    const options = pieChartOptions(["Votes", "Non voters"], ["#111111", "#222222"])
    expect(options.legend?.show).toBe(false)
    expect(options.colors).toEqual(["#111111", "#222222"])
    expect(options.plotOptions?.pie?.dataLabels?.minAngleToShowLabel).toBe(18)
    expect(options.dataLabels?.style?.fontSize).toBe("13px")
})

it("draws one wrapping legend entry per slice, coloured like the slice", () => {
    const {container} = render(<PieChart labels={["<b>Votes</b>", "Non voters"]} series={[3, 1]} />)
    const entries = [...container.querySelectorAll(".seq-tally-results-pie__legend-item")]
    expect(entries.map((entry) => entry.textContent)).toEqual(["<b>Votes</b>", "Non voters"])
    expect(container.querySelector(".seq-tally-results-pie__legend b")).toBeNull()
    const colour = (value: string) => {
        const element = globalThis.document.createElement("div")
        element.style.backgroundColor = value
        return element.style.backgroundColor
    }
    expect(
        entries.map(
            (entry) =>
                getComputedStyle(
                    entry.querySelector(".seq-tally-results-pie__legend-marker") as Element
                ).backgroundColor
        )
    ).toEqual(TALLY_RESULTS_PIE_COLORS.slice(0, 2).map(colour))
})
