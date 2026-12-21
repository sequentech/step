// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useMemo} from "react"
import {Box, Paper, Typography} from "@mui/material"
import ReactApexChart, {Props as ApexChartProps} from "react-apexcharts"
import type {ApexOptions} from "apexcharts"
import {
    TALLY_RESULTS_PIE_COLORS,
    TALLY_RESULTS_PIE_HEIGHT,
    TALLY_RESULTS_PIE_MIN_LABEL_ANGLE,
    TALLY_RESULTS_PIE_PANEL_WIDTH,
} from "./constants"
import {withEscapedChartText} from "../../services/chartOptions"

const ApexChart = ((ReactApexChart as unknown as {default?: React.ComponentType<ApexChartProps>})
    .default ?? ReactApexChart) as React.ComponentType<ApexChartProps>

const focusLegend = ({el}: {el: HTMLElement}): void => {
    const legend = el.querySelector<HTMLElement>(".apexcharts-legend")
    if (legend) legend.tabIndex = 0
}

export const Chart: React.FC<ApexChartProps> = ({options, ...props}) => {
    const accessibleOptions = useMemo(
        () => ({
            ...options,
            chart: {
                ...options?.chart,
                events: {
                    ...options?.chart?.events,
                    mounted: (chart: {el: HTMLElement}, config?: unknown) => {
                        options?.chart?.events?.mounted?.(chart, config)
                        focusLegend(chart)
                    },
                    updated: (chart: {el: HTMLElement}, config?: unknown) => {
                        options?.chart?.events?.updated?.(chart, config)
                        focusLegend(chart)
                    },
                },
            },
        }),
        [options]
    )
    return <ApexChart {...props} options={accessibleOptions} />
}

/**
 * Options shared by the tally results pies. Slices too thin to hold their
 * percentage leave it out; the legend, the tooltip and the table give it.
 * apexcharts' own legend is off: beside the pie it ran out of the narrow
 * cards, and below it apexcharts caps it at half the chart's height and
 * clips the rest, so PieChart draws the legend itself.
 */
export const pieChartOptions = (labels: string[], colors: string[]): ApexOptions =>
    withEscapedChartText({
        labels,
        colors,
        legend: {show: false},
        dataLabels: {style: {fontSize: "13px", fontWeight: 600}},
        plotOptions: {
            pie: {dataLabels: {offset: -8, minAngleToShowLabel: TALLY_RESULTS_PIE_MIN_LABEL_ANGLE}},
        },
    })

/**
 * A tally results pie with its legend below it. The legend is plain HTML,
 * so long entries wrap inside the card in any language.
 */
export const PieChart: React.FC<{
    labels: string[]
    series: number[]
    colors?: string[]
    className?: string
}> = ({labels, series, colors = TALLY_RESULTS_PIE_COLORS, className}) => {
    const options = useMemo(() => pieChartOptions(labels, colors), [labels, colors])
    return (
        <Box className="seq-tally-results-pie" sx={{minWidth: 0}}>
            <Chart
                className={className}
                options={options}
                series={series}
                type="pie"
                width="100%"
                height={TALLY_RESULTS_PIE_HEIGHT}
            />
            <Box
                component="ul"
                className="seq-tally-results-pie__legend"
                sx={{
                    display: "flex",
                    flexWrap: "wrap",
                    columnGap: 2,
                    rowGap: 0.5,
                    listStyle: "none",
                    m: 0,
                    mt: 1,
                    p: 0,
                }}
            >
                {labels.map((label, index) => (
                    <Box
                        component="li"
                        key={`${index}-${label}`}
                        className="seq-tally-results-pie__legend-item"
                        sx={{display: "flex", alignItems: "flex-start", gap: 0.75, minWidth: 0}}
                    >
                        <Box
                            aria-hidden
                            className="seq-tally-results-pie__legend-marker"
                            sx={{
                                flexShrink: 0,
                                width: 12,
                                height: 12,
                                mt: "3px",
                                borderRadius: "50%",
                                backgroundColor: colors[index % colors.length],
                            }}
                        />
                        <Typography
                            component="span"
                            className="seq-tally-results-pie__legend-text"
                            sx={{
                                m: 0,
                                fontSize: "13px",
                                lineHeight: "18px",
                                overflowWrap: "anywhere",
                            }}
                        >
                            {label}
                        </Typography>
                    </Box>
                ))}
            </Box>
        </Box>
    )
}

export const ChartPanel: React.FC<{
    title: string
    children: React.ReactNode
    className?: string
}> = ({title, children, className}) => (
    <Paper
        className={["seq-tally-results-chart-panel", className].filter(Boolean).join(" ")}
        variant="outlined"
        sx={{
            p: 2,
            boxSizing: "border-box",
            width: "100%",
            maxWidth: {xs: "100%", md: TALLY_RESULTS_PIE_PANEL_WIDTH},
        }}
    >
        <Typography
            className="seq-tally-results-chart-panel__title"
            variant="body1"
            sx={{color: "grey.600", fontSize: "16px", fontWeight: 400}}
        >
            {title}
        </Typography>
        <Box
            className="seq-tally-results-chart-panel__body"
            sx={{borderTop: "1px solid", borderColor: "divider", mt: 2, pt: 2}}
        >
            {children}
        </Box>
    </Paper>
)
