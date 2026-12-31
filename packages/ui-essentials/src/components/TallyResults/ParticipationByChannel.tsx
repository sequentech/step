// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useMemo} from "react"
import {
    Box,
    Paper,
    Table,
    TableBody,
    TableCell,
    TableContainer,
    TableHead,
    TableRow,
    Typography,
} from "@mui/material"
import {
    CHART_AND_TABLE_STYLE,
    CHART_COLORS,
    CHART_COLUMN_STYLE,
    CHART_REST_COLOR,
    TABLE_COLUMN_STYLE,
} from "./constants"
import {ChartPanel} from "./ChartPanel"
import {PieChart} from "./PieChart"
import {
    PARTICIPATION_CHANNEL_ORDER,
    formatNumber,
    formatPercentage,
    isKnownParticipationChannel,
    parseParticipationChannel,
    useNumberFormat,
    type ENumberFormatPolicy,
    type KnownParticipationChannel,
    type ParticipationChannel,
} from "@sequentech/ui-core"
import type {
    ResultsAndParticipationLabelOverrides,
    ResultsAndParticipationLabels,
    ResultsParticipationSummary,
} from "./types"
import {mergeLabels, toFiniteNumber} from "./utils"

interface ParticipationByChannelProps {
    result: ResultsParticipationSummary
    chartName?: string
    labels?: ResultsAndParticipationLabelOverrides
}

const channelOrder = new Map<KnownParticipationChannel, number>(
    PARTICIPATION_CHANNEL_ORDER.map((channel, index) => [channel, index] as const)
)

const getChannelOrder = (channel: ParticipationChannel): number =>
    isKnownParticipationChannel(channel)
        ? (channelOrder.get(channel) ?? Number.MAX_SAFE_INTEGER)
        : Number.MAX_SAFE_INTEGER

const fallbackChannelLabel = (channel: ParticipationChannel): string =>
    channel
        .toLowerCase()
        .split("_")
        .filter(Boolean)
        .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
        .join(" ") || channel

const channelLabel = (
    channel: ParticipationChannel,
    labels: ResultsAndParticipationLabels
): string =>
    isKnownParticipationChannel(channel)
        ? labels.channelNames[channel]
        : fallbackChannelLabel(channel)

const compareChannelKeys = (left: ParticipationChannel, right: ParticipationChannel): number => {
    if (left === right) return 0
    return left < right ? -1 : 1
}

const formatChannelPercentage = (
    total: number,
    totalChannelVotes: number,
    policy: ENumberFormatPolicy
): string => {
    if (totalChannelVotes <= 0) return "-"

    const percentage = Math.min(100, Math.max(0, (total / totalChannelVotes) * 100))
    return formatPercentage(percentage, policy, 1)
}

export const ParticipationByChannel: React.FC<ParticipationByChannelProps> = ({
    result,
    chartName,
    labels,
}) => {
    const mergedLabels = useMemo(() => mergeLabels(labels), [labels])
    const {policy} = useNumberFormat()
    const rows = useMemo(
        () =>
            Object.entries(result.votesByChannel ?? {})
                .map(([channel, value]) => ({
                    channel: parseParticipationChannel(channel),
                    total: toFiniteNumber(value),
                }))
                .filter(
                    (
                        row
                    ): row is {
                        channel: ParticipationChannel
                        total: number
                    } => row.total !== null && row.total > 0
                )
                .sort(
                    (left, right) =>
                        getChannelOrder(left.channel) - getChannelOrder(right.channel) ||
                        compareChannelKeys(left.channel, right.channel)
                ),
        [result.votesByChannel]
    )
    const totalChannelVotes = useMemo(
        () => rows.reduce((total, row) => total + row.total, 0),
        [rows]
    )
    const chartData = useMemo(
        () =>
            rows.map(({channel, total}, index) => ({
                label: channelLabel(channel, mergedLabels),
                value: total,
                color: CHART_COLORS[index] ?? CHART_REST_COLOR,
            })),
        [rows, mergedLabels]
    )

    if (rows.length === 0) return null

    return (
        <Box className="seq-tally-results-participation-by-channel" sx={{mt: 4}}>
            <Typography component="h3" variant="h6" sx={{mb: 2}}>
                {mergedLabels.participationByChannel}
            </Typography>
            <Box
                className="seq-tally-results-participation-by-channel__content"
                sx={CHART_AND_TABLE_STYLE}
            >
                <Box
                    className="seq-tally-results-participation-by-channel__chart-column"
                    sx={CHART_COLUMN_STYLE}
                >
                    <ChartPanel
                        title={chartName ?? mergedLabels.participationByChannel}
                        className="seq-tally-results-participation-by-channel-chart"
                    >
                        <PieChart
                            className="seq-tally-results-participation-by-channel-chart__chart"
                            slices={chartData}
                        />
                    </ChartPanel>
                </Box>
                <Box
                    className="seq-tally-results-participation-by-channel__table-column"
                    sx={TABLE_COLUMN_STYLE}
                >
                    <TableContainer component={Paper} variant="outlined">
                        <Table sx={{tableLayout: "fixed"}}>
                            <TableHead>
                                <TableRow>
                                    <TableCell>{mergedLabels.channel}</TableCell>
                                    <TableCell align="right">{mergedLabels.total}</TableCell>
                                    <TableCell align="right">{mergedLabels.turnout}</TableCell>
                                </TableRow>
                            </TableHead>
                            <TableBody>
                                {rows.map(({channel, total}) => (
                                    <TableRow key={channel}>
                                        <TableCell component="th" scope="row">
                                            {channelLabel(channel, mergedLabels)}
                                        </TableCell>
                                        <TableCell align="right">
                                            {formatNumber(total, policy)}
                                        </TableCell>
                                        <TableCell align="right">
                                            {formatChannelPercentage(
                                                total,
                                                totalChannelVotes,
                                                policy
                                            )}
                                        </TableCell>
                                    </TableRow>
                                ))}
                            </TableBody>
                        </Table>
                    </TableContainer>
                </Box>
            </Box>
        </Box>
    )
}
