// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React, {useMemo} from "react"
import {Box, Typography, useMediaQuery, useTheme} from "@mui/material"
import {DataGrid, GridColDef, GridRenderCellParams} from "@mui/x-data-grid"
import {useNumberFormat, type ENumberFormatPolicy} from "@sequentech/ui-core"
import {
    CHART_AND_TABLE_STYLE,
    CHART_COLORS,
    CHART_COLUMN_STYLE,
    CHART_REST_COLOR,
    DATA_GRID_INITIAL_STATE,
    DATA_GRID_PAGE_SIZE_OPTIONS,
    MAX_CANDIDATES_REPRESENTED,
    TABLE_COLUMN_STYLE,
} from "./constants"
import {ChartPanel} from "./ChartPanel"
import {PieChart} from "./PieChart"
import type {
    CandidateResultRow,
    NumericValue,
    ResultsAndParticipationLabelOverrides,
    ResultsAndParticipationLabels,
} from "./types"
import {
    buildCandidateChartData,
    mergeLabels,
    percentOrDash,
    toFiniteNumber,
    valueOrDash,
} from "./utils"

interface CandidateResultsChartProps {
    results: CandidateResultRow[]
    chartName: string
    labels?: ResultsAndParticipationLabelOverrides
}

interface CandidateResultsProps {
    candidates: CandidateResultRow[]
    chartName: string
    labels?: ResultsAndParticipationLabelOverrides
}

const winningPositionComparator = (left: NumericValue, right: NumericValue) => {
    const maxInt = Number.MAX_SAFE_INTEGER
    const leftPosition = toFiniteNumber(left) ?? maxInt
    const rightPosition = toFiniteNumber(right) ?? maxInt

    return leftPosition - rightPosition
}

// Long names and headings take more lines instead of being cut.
const gridStyle = {
    "fontSize": {xs: 13, sm: 14},
    "overflowWrap": "anywhere",
    "& .MuiDataGrid-cell, & .MuiDataGrid-columnHeader": {px: {xs: "5px", sm: 2}},
    "& .MuiDataGrid-cell": {py: 1.75},
    "& .MuiDataGrid-cellEmpty": {p: 0},
    "& .MuiDataGrid-columnHeaderTitle": {
        lineHeight: 1.3,
        whiteSpace: "normal",
        hyphens: "auto",
    },
    "& .MuiDataGrid-columnHeader--sorted": {color: "text.primary"},
    "& .MuiDataGrid-columnSeparator, & .MuiDataGrid-iconButtonContainer": {
        display: {xs: "none", sm: "flex"},
    },
    "& .MuiDataGrid-columnHeader--last .MuiDataGrid-columnSeparator": {display: "none"},
    "& .MuiDataGrid-columnHeader--alignRight .MuiDataGrid-columnHeaderTitle": {textAlign: "right"},
}

const classToken = (value: string | number) => String(value).replace(/[^a-zA-Z0-9_-]/g, "-")

const useCandidateResultColumns = (
    labels: ResultsAndParticipationLabels,
    policy: ENumberFormatPolicy,
    isNarrow: boolean
): GridColDef<CandidateResultRow>[] =>
    useMemo(
        () => [
            {
                field: "name",
                headerName: labels.options,
                flex: 2,
                minWidth: isNarrow ? 80 : 160,
                editable: false,
                align: "left",
                headerClassName: "seq-tally-results-candidate-results__name-heading",
                cellClassName: "seq-tally-results-candidate-results__name-cell",
            },
            {
                field: "castVotes",
                headerName: labels.castVotes,
                ...(isNarrow ? {width: 76} : {flex: 1, minWidth: 110}),
                editable: false,
                renderCell: (props: GridRenderCellParams<CandidateResultRow, NumericValue>) =>
                    valueOrDash(props.value, policy),
                align: "right",
                headerAlign: "right",
                headerClassName: "seq-tally-results-candidate-results__votes-heading",
                cellClassName: "seq-tally-results-candidate-results__votes-cell",
            },
            {
                field: "castVotesPercent",
                headerName: isNarrow ? "%" : labels.castVotesPercent,
                ...(isNarrow ? {width: 62} : {flex: 1, minWidth: 110}),
                editable: false,
                renderCell: (props: GridRenderCellParams<CandidateResultRow, NumericValue>) =>
                    percentOrDash(props.value, policy),
                align: "right",
                headerAlign: "right",
                headerClassName: "seq-tally-results-candidate-results__percent-heading",
                cellClassName: "seq-tally-results-candidate-results__percent-cell",
            },
            {
                field: "winningPosition",
                headerName: labels.winningPosition,
                ...(isNarrow ? {width: 70} : {flex: 1, minWidth: 100}),
                editable: false,
                renderCell: (props: GridRenderCellParams<CandidateResultRow, NumericValue>) =>
                    valueOrDash(props.value, policy),
                sortComparator: winningPositionComparator,
                align: "right",
                headerAlign: "right",
                headerClassName: "seq-tally-results-candidate-results__position-heading",
                cellClassName: "seq-tally-results-candidate-results__position-cell",
            },
        ],
        [
            isNarrow,
            labels.options,
            labels.castVotes,
            labels.castVotesPercent,
            labels.winningPosition,
            policy,
        ]
    )

export const CandidateResultsChart: React.FC<CandidateResultsChartProps> = ({
    results,
    chartName,
    labels,
}) => {
    const mergedLabels = useMemo(() => mergeLabels(labels), [labels])
    const chartData = useMemo(
        () =>
            buildCandidateChartData(results, mergedLabels).map((item, index) => ({
                ...item,
                color: index < MAX_CANDIDATES_REPRESENTED ? CHART_COLORS[index] : CHART_REST_COLOR,
            })),
        [results, mergedLabels]
    )

    if (!results.length || !chartData.length) {
        return null
    }

    return (
        <ChartPanel title={chartName} className="seq-tally-results-candidate-chart">
            <PieChart className="seq-tally-results-candidate-chart__chart" slices={chartData} />
        </ChartPanel>
    )
}

export const CandidateResults: React.FC<CandidateResultsProps> = ({
    candidates,
    chartName,
    labels,
}) => {
    const mergedLabels = useMemo(() => mergeLabels(labels), [labels])
    const {policy} = useNumberFormat()
    const isNarrow = useMediaQuery(useTheme().breakpoints.down("sm"))
    const hasCandidateChartData = useMemo(
        () => candidates.some((candidate) => (toFiniteNumber(candidate.castVotes) ?? 0) > 0),
        [candidates]
    )
    const columns = useCandidateResultColumns(mergedLabels, policy, isNarrow)

    return (
        <Box
            className="seq-tally-results-candidate-results"
            sx={{borderTop: "1px solid", borderColor: "divider", mt: 4, p: 0}}
        >
            <Typography
                className="seq-tally-results-candidate-results__title"
                variant="h6"
                component="div"
                sx={{mt: 3}}
            >
                {mergedLabels.candidateResults}
            </Typography>

            {candidates.length ? (
                <Box
                    className="seq-tally-results-candidate-results__content"
                    sx={{...CHART_AND_TABLE_STYLE, mt: 2}}
                >
                    {hasCandidateChartData && (
                        <Box
                            className="seq-tally-results-candidate-results__chart-column"
                            sx={CHART_COLUMN_STYLE}
                        >
                            <CandidateResultsChart
                                results={candidates}
                                chartName={chartName}
                                labels={mergedLabels}
                            />
                        </Box>
                    )}
                    <Box
                        className="seq-tally-results-candidate-results__grid-column"
                        sx={{...TABLE_COLUMN_STYLE, display: "flex", flexDirection: "column"}}
                    >
                        <DataGrid
                            className="seq-tally-results-candidate-results__grid"
                            sx={gridStyle}
                            rows={candidates}
                            columns={columns}
                            getRowId={(row) => row.id}
                            getRowClassName={({id}) =>
                                `seq-tally-results-candidate-results__row seq-tally-results-candidate-results__row--${classToken(
                                    id
                                )}`
                            }
                            getRowHeight={() => "auto"}
                            initialState={DATA_GRID_INITIAL_STATE}
                            pageSizeOptions={DATA_GRID_PAGE_SIZE_OPTIONS}
                            hideFooter={candidates.length <= DATA_GRID_PAGE_SIZE_OPTIONS[0]}
                            disableColumnMenu={isNarrow}
                            disableRowSelectionOnClick
                        />
                    </Box>
                </Box>
            ) : (
                <Typography
                    className="seq-tally-results-candidate-results__empty"
                    color="text.secondary"
                    sx={{mt: 2}}
                >
                    {mergedLabels.empty}
                </Typography>
            )}
        </Box>
    )
}
