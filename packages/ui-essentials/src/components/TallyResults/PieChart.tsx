// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useMemo, useState} from "react"
import {Box, useTheme} from "@mui/material"
import type {Props as ApexChartProps} from "react-apexcharts"
import {useNumberFormat} from "@sequentech/ui-core"
import {withEscapedChartText} from "../../services/chartOptions"
import {Chart} from "./ChartPanel"
import {TALLY_RESULTS_PIE_HEIGHT, TALLY_RESULTS_PIE_PANEL_WIDTH} from "./constants"
import {pieChartNumberFormatOptions} from "./utils"

export interface PieSlice {
    label: string
    value: number
    color: string
}

interface PieChartProps {
    className: string
    slices: PieSlice[]
}

/** The colours the slices are shown in: an event's CSS can give them others than their own. */
const shownColors = (chart: Element, slices: PieSlice[]): string[] =>
    slices.map(({color}, index) => {
        const slice = chart.querySelector(`.apexcharts-pie-slice-${index}`)
        const fill = slice ? getComputedStyle(slice).getPropertyValue("fill") : ""
        return fill.startsWith("rgb") ? fill : color
    })

/**
 * A pie beside its legend, with the percentage of the slices that have room for it. The chart
 * library's own legend has the height of the pie, which cuts lists of long names.
 */
export const PieChart: React.FC<PieChartProps> = ({className, slices}) => {
    const {policy} = useNumberFormat()
    const {palette} = useTheme()
    const drawing = JSON.stringify(slices.map(({label, color}) => [label, color]))
    const [shown, setShown] = useState({drawing: "", colors: [] as string[]})
    const colors = useMemo(
        () => (shown.drawing === drawing ? shown.colors : slices.map(({color}) => color)),
        [drawing, shown, slices]
    )
    const {options, series} = useMemo<ApexChartProps>(() => {
        const {dataLabels, tooltip} = pieChartNumberFormatOptions(policy)
        const readColors = ({el}: {el: Element}) =>
            setShown({drawing, colors: shownColors(el, slices)})

        return {
            options: withEscapedChartText({
                chart: {events: {mounted: readColors, updated: readColors}},
                labels: slices.map(({label}) => label),
                colors: slices.map(({color}) => color),
                legend: {show: false},
                grid: {padding: {left: 0, right: 0}},
                plotOptions: {pie: {dataLabels: {offset: -10, minAngleToShowLabel: 45}}},
                dataLabels: {
                    ...dataLabels,
                    dropShadow: {enabled: false},
                    style: {colors: colors.map((color) => palette.getContrastText(color))},
                },
                tooltip: {...tooltip, fillSeriesColor: false},
            }),
            series: slices.map(({value}) => value),
        }
    }, [colors, drawing, palette, policy, slices])

    return (
        <Box
            sx={{
                display: "flex",
                flexWrap: "wrap",
                alignItems: "center",
                justifyContent: "center",
                gap: 2,
                maxWidth: TALLY_RESULTS_PIE_PANEL_WIDTH,
                mx: "auto",
            }}
        >
            <Chart
                className={className}
                options={options}
                series={series}
                type="pie"
                width={TALLY_RESULTS_PIE_HEIGHT}
                height={TALLY_RESULTS_PIE_HEIGHT}
            />
            <Box
                component="ul"
                className="seq-tally-results-chart-legend"
                sx={{
                    flex: "1 1 100px",
                    display: "grid",
                    gap: 0.5,
                    m: 0,
                    p: 0,
                    fontSize: 13,
                    lineHeight: 1.25,
                    listStyle: "none",
                    overflowWrap: "anywhere",
                }}
            >
                {slices.map(({label}, index) => (
                    <Box
                        component="li"
                        key={index}
                        sx={{display: "flex", alignItems: "baseline", gap: 0.75}}
                    >
                        <Box
                            component="span"
                            sx={{
                                flexShrink: 0,
                                width: 12,
                                height: 12,
                                borderRadius: "50%",
                                bgcolor: colors[index],
                            }}
                        />
                        {label}
                    </Box>
                ))}
            </Box>
        </Box>
    )
}
