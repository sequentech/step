// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {renderToStaticMarkup} from "react-dom/server"
import {createTheme} from "@mui/material"
import type {ApexOptions} from "apexcharts"

const mockChart: {options?: ApexOptions; series?: number[]}[] = []

jest.mock("./ChartPanel", () => ({
    Chart: (props: {options?: ApexOptions; series?: number[]}) => {
        mockChart.push(props)
        return null
    },
}))

// ui-core's built dist is unavailable when this package's tests run alone, so
// load the number format modules from source.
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
    }),
    {virtual: true}
)

import {CHART_COLORS, CHART_REST_COLOR} from "./constants"
import {PieChart} from "./PieChart"

const {palette} = createTheme()
const slices = [...CHART_COLORS, CHART_REST_COLOR].map((color, index) => ({
    label: `Slice ${index}`,
    value: index + 1,
    color,
}))

describe("PieChart", () => {
    it("draws every slice in its colour, with a percentage that can be read on it", () => {
        const markup = renderToStaticMarkup(<PieChart className="pie" slices={slices} />)

        const [{options, series}] = mockChart
        const labelColors = options?.dataLabels?.style?.colors as string[]

        slices.forEach(({label}) => expect(markup).toContain(`</span>${label}</li>`))
        expect(options?.labels).toEqual(slices.map(({label}) => label))
        expect(options?.colors).toEqual(slices.map(({color}) => color))
        expect(series).toEqual(slices.map(({value}) => value))
        expect(labelColors).toEqual(slices.map(({color}) => palette.getContrastText(color)))
        expect(new Set(labelColors).size).toBe(2)
    })
})
