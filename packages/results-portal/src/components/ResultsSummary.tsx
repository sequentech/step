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
    useTheme,
} from "@mui/material"
import {
    formatNumber,
    formatPercentOne,
    isNumber,
    useNumberFormat,
    type ENumberFormatPolicy,
} from "@sequentech/ui-core"
import {PieChart, TALLY_RESULTS_PIE_PANEL_WIDTH} from "@sequentech/ui-essentials"
import {useTranslation} from "react-i18next"
import {ResultsRow} from "@/types/results"
import {translatedLabel} from "@/services/resultLabels"
import {entityClassName} from "@/services/cssClassNames"

interface ResultsSummaryProps {
    elections: ResultsRow[]
    resultsElections: ResultsRow[]
    locale: string
}

const percent = (value: unknown, policy: ENumberFormatPolicy): string =>
    isNumber(value) ? formatPercentOne(value, policy) : "-"
const valueOrDash = (value: unknown, policy: ENumberFormatPolicy): string =>
    finiteNumber(value) === null ? "-" : formatNumber(value as string | number, policy)
const stringOrUndefined = (value: unknown): string | undefined =>
    typeof value === "string" && value.length > 0 ? value : undefined
const sameId = (left: unknown, right: unknown): boolean =>
    left !== null &&
    left !== undefined &&
    right !== null &&
    right !== undefined &&
    String(left) === String(right)

const finiteNumber = (value: unknown): number | null => {
    if (typeof value === "number") {
        return Number.isFinite(value) ? value : null
    }

    if (typeof value === "string" && value.trim().length > 0) {
        const parsed = Number(value)
        return Number.isFinite(parsed) ? parsed : null
    }

    return null
}

interface GeneralInformationChartProps {
    electionName: string
    result: ResultsRow
}

const GeneralInformationChart: React.FC<GeneralInformationChartProps> = ({
    electionName,
    result,
}) => {
    const {t} = useTranslation()
    const {palette} = useTheme()
    const chartData = useMemo(() => {
        const eligibleCensus = finiteNumber(result.elegible_census)
        const totalVoters = finiteNumber(result.total_voters)

        if (eligibleCensus === null || totalVoters === null) {
            return []
        }

        const nonVoters = {
            label: t("resultsPortal.resultsAndParticipation.nonVoters"),
            value: Math.max(eligibleCensus - totalVoters, 0),
            color: palette.grey[400],
        }
        const representedData = [
            {
                label: t("resultsPortal.summary.totalVotesCounted"),
                value: totalVoters,
                color: palette.primary.main,
            },
            nonVoters,
        ].filter((item) => item.value > 0)

        return representedData.length > 0 ? representedData : [{...nonVoters, value: 100}]
    }, [palette, result.elegible_census, result.total_voters, t])

    if (chartData.length === 0) {
        return null
    }

    return (
        <Paper
            className={[
                "seq-results-summary__chart",
                entityClassName("summary-election", String(result.election_id)),
                result.area_id
                    ? entityClassName("summary-area", String(result.area_id))
                    : "seq-results-summary-area--global",
            ].join(" ")}
            data-election-id={String(result.election_id)}
            variant="outlined"
            sx={{p: 2}}
        >
            <Typography className="seq-results-summary__chart-title" sx={{fontWeight: 600, mb: 1}}>
                {electionName}
            </Typography>
            <Box className="seq-results-summary__chart-body">
                <PieChart className="seq-results-summary__pie" slices={chartData} />
            </Box>
        </Paper>
    )
}

export const ResultsSummary: React.FC<ResultsSummaryProps> = ({
    elections,
    resultsElections,
    locale,
}) => {
    const {t} = useTranslation()
    const {policy} = useNumberFormat()
    const showBlankBallotsColumn = useMemo(
        () => resultsElections.some((row) => isNumber(row.blank_ballots)),
        [resultsElections]
    )

    return (
        <Box className="seq-results-summary" component="section">
            <Typography
                className="seq-results-summary__title"
                component="h2"
                variant="h5"
                sx={{mb: 2}}
            >
                {t("resultsPortal.summary.title")}
            </Typography>
            <Box
                className="seq-results-summary__content"
                sx={{
                    display: "grid",
                    gridTemplateColumns: {
                        xs: "minmax(0, 1fr)",
                        lg:
                            resultsElections.length === 1
                                ? `minmax(0, 1fr) ${TALLY_RESULTS_PIE_PANEL_WIDTH}px`
                                : "minmax(0, 1fr)",
                    },
                    alignItems: "start",
                    gap: 2,
                }}
            >
                <Box className="seq-results-summary__table-column">
                    <TableContainer
                        className="seq-results-summary__table-container"
                        sx={{
                            border: "1px solid",
                            borderColor: "divider",
                            borderRadius: 1,
                            overflowX: "auto",
                            bgcolor: "background.paper",
                        }}
                    >
                        <Table
                            className="seq-results-summary__table"
                            aria-label={t("resultsPortal.summary.ariaLabel")}
                        >
                            <TableHead className="seq-results-summary__table-head">
                                <TableRow className="seq-results-summary__heading-row">
                                    <TableCell className="seq-results-summary__election-heading">
                                        {t("resultsPortal.summary.election")}
                                    </TableCell>
                                    <TableCell
                                        className="seq-results-summary__eligible-heading"
                                        align="right"
                                    >
                                        {t("resultsPortal.summary.eligibleVoters")}
                                    </TableCell>
                                    <TableCell
                                        className="seq-results-summary__counted-heading"
                                        align="right"
                                    >
                                        {t("resultsPortal.summary.totalVotesCounted")}
                                    </TableCell>
                                    {showBlankBallotsColumn && (
                                        <TableCell
                                            className="seq-results-summary__blank-ballots-heading"
                                            align="right"
                                        >
                                            {t("resultsPortal.summary.totalBlankBallots")}
                                        </TableCell>
                                    )}
                                    <TableCell
                                        className="seq-results-summary__participation-heading"
                                        align="right"
                                    >
                                        {t("resultsPortal.summary.participation")}
                                    </TableCell>
                                </TableRow>
                            </TableHead>
                            <TableBody className="seq-results-summary__table-body">
                                {resultsElections.map((result) => {
                                    const election = elections.find((row) =>
                                        sameId(row.id, result.election_id)
                                    )
                                    return (
                                        <TableRow
                                            className={[
                                                "seq-results-summary__row",
                                                entityClassName(
                                                    "summary-election-row",
                                                    String(result.election_id)
                                                ),
                                                result.area_id
                                                    ? entityClassName(
                                                          "summary-area-row",
                                                          String(result.area_id)
                                                      )
                                                    : "seq-results-summary-area-row--global",
                                            ].join(" ")}
                                            key={`${result.election_id}-${result.id}`}
                                        >
                                            <TableCell className="seq-results-summary__election-cell">
                                                {stringOrUndefined(result.name) ??
                                                    translatedLabel(
                                                        election,
                                                        locale,
                                                        t("resultsPortal.summary.election")
                                                    )}
                                            </TableCell>
                                            <TableCell
                                                className="seq-results-summary__eligible-cell"
                                                align="right"
                                            >
                                                {valueOrDash(result.elegible_census, policy)}
                                            </TableCell>
                                            <TableCell
                                                className="seq-results-summary__counted-cell"
                                                align="right"
                                            >
                                                {valueOrDash(result.total_voters, policy)}
                                            </TableCell>
                                            {showBlankBallotsColumn && (
                                                <TableCell
                                                    className="seq-results-summary__blank-ballots-cell"
                                                    align="right"
                                                >
                                                    {valueOrDash(result.blank_ballots, policy)}
                                                </TableCell>
                                            )}
                                            <TableCell
                                                className="seq-results-summary__participation-cell"
                                                align="right"
                                            >
                                                {percent(result.total_voters_percent, policy)}
                                            </TableCell>
                                        </TableRow>
                                    )
                                })}
                            </TableBody>
                        </Table>
                    </TableContainer>
                </Box>
                <Box
                    className="seq-results-summary__charts"
                    sx={{
                        display: "grid",
                        gridTemplateColumns: "repeat(auto-fill, minmax(min(100%, 300px), 1fr))",
                        gap: 2,
                    }}
                >
                    {resultsElections.map((result) => {
                        const election = elections.find((row) => sameId(row.id, result.election_id))
                        const electionName =
                            stringOrUndefined(result.name) ??
                            translatedLabel(election, locale, t("resultsPortal.summary.election"))

                        return (
                            <GeneralInformationChart
                                key={`${result.election_id}-${result.id}`}
                                electionName={electionName}
                                result={result}
                            />
                        )
                    })}
                </Box>
            </Box>
        </Box>
    )
}
