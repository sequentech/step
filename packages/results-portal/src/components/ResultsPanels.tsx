// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {Box, Chip, Stack, Typography, type SxProps} from "@mui/material"
import {ICandidatePresentation, parseEntityPresentation, useNumberFormat} from "@sequentech/ui-core"
import {useTranslation} from "react-i18next"
import {ResultsRow, ResultsSqliteDataset, ResultsSqlNumber} from "@/types/results"
import {entityClassName} from "@/services/cssClassNames"
import {translatedLabel} from "@/services/resultLabels"
import {orderResultCandidates} from "@/services/resultsOrdering"

const NO_VALUE = "-"

type Count = ResultsSqlNumber | undefined

const toNumber = (value: Count): number => Number(value ?? 0)

/** The percentage that a count is of a total, worked out as in the tally. */
const percentage = (value: Count, total: Count): number =>
    Math.min((toNumber(value) * 100) / Math.max(toNumber(total), 1), 100)

const useFigureFormat = () => {
    const {formatNumber, formatPercentage} = useNumberFormat()
    const unlessMissing = (value: Count, format: () => string) =>
        value === null || value === undefined ? NO_VALUE : format()

    return {
        count: (value: Count) => unlessMissing(value, () => formatNumber(toNumber(value))),
        share: (value: Count, total: Count) =>
            unlessMissing(value, () => formatPercentage(percentage(value, total))),
    }
}

interface ResultsPanelProps {
    className: string
    children: React.ReactNode
    sx?: SxProps
}

export const ResultsPanel: React.FC<ResultsPanelProps> = ({className, children, sx}) => (
    <Stack
        className={`seq-results-panel ${className}`}
        component="section"
        spacing={2}
        sx={{
            p: {xs: 2, sm: 3},
            border: "1px solid",
            borderColor: "divider",
            borderRadius: 1,
            bgcolor: "background.paper",
            ...sx,
        }}
    >
        {children}
    </Stack>
)

interface FiguresProps {
    votes: Count
    eligibleVoters: Count
}

/** The totals of an election or a contest, without the ones whose text is empty. */
const Figures: React.FC<FiguresProps> = ({votes, eligibleVoters}) => {
    const {t} = useTranslation()
    const {count, share} = useFigureFormat()
    const figures = [
        ["votes", t("resultsPortal.summary.totalVotesCounted"), count(votes)],
        ["turnout", t("resultsPortal.summary.participation"), share(votes, eligibleVoters)],
        ["eligible-voters", t("resultsPortal.summary.eligibleVoters"), count(eligibleVoters)],
    ].filter(([, label]) => label)

    return (
        <Box
            className="seq-results-figures"
            component="dl"
            sx={{
                display: "grid",
                gridAutoFlow: {sm: "column"},
                gridAutoColumns: "minmax(0, 1fr)",
                gap: {xs: 0.5, sm: 1.5},
                m: 0,
            }}
        >
            {figures.map(([name, label, value]) => (
                <Box
                    key={name}
                    className={`seq-results-figure seq-results-figure--${name}`}
                    sx={{
                        display: {xs: "flex", sm: "block"},
                        alignItems: "baseline",
                        justifyContent: "space-between",
                        columnGap: 1,
                        px: 1.5,
                        py: {xs: 0.75, sm: 1.5},
                        borderRadius: 1,
                        bgcolor: "grey.100",
                    }}
                >
                    <Typography component="dt" variant="body2" color="text.secondary">
                        {label}
                    </Typography>
                    <Typography component="dd" variant="h5" sx={{m: 0}}>
                        {value}
                    </Typography>
                </Box>
            ))}
        </Box>
    )
}

const findRow = (rows: ResultsRow[], id: unknown) => rows.find((row) => String(row.id) === id)

interface ElectionPanelProps {
    dataset: ResultsSqliteDataset
    electionId: string
    locale: string
}

/** The totals of an election. */
export const ElectionPanel: React.FC<ElectionPanelProps> = ({dataset, electionId, locale}) => {
    const {t} = useTranslation()
    const totals = dataset.results_election.find((row) => String(row.election_id) === electionId)

    return (
        <ResultsPanel className={`seq-results-election ${entityClassName("election", electionId)}`}>
            <Typography className="seq-results-election__title" component="h3" variant="h6">
                {translatedLabel(
                    findRow(dataset.election, electionId),
                    locale,
                    t("resultsPortal.fallbackElectionName")
                )}
            </Typography>
            <Figures votes={totals?.total_voters} eligibleVoters={totals?.elegible_census} />
        </ResultsPanel>
    )
}

/** Whether a candidate is an option to cast a blank or an invalid vote. */
const isBlankOrInvalid = (candidate: ResultsRow): boolean => {
    const presentation = parseEntityPresentation<ICandidatePresentation>(candidate.presentation)
    return Boolean(presentation?.is_explicit_blank || presentation?.is_explicit_invalid)
}

interface ContestPanelProps {
    dataset: ResultsSqliteDataset
    contestId: string
    /** The area to show the results of. Without it, they are those of the whole contest. */
    areaId?: string
    locale: string
}

export const ContestPanel: React.FC<ContestPanelProps> = ({dataset, contestId, areaId, locale}) => {
    const {t} = useTranslation()
    const {count, share} = useFigureFormat()
    const isShown = (row: ResultsRow) =>
        String(row.contest_id) === contestId && (!areaId || String(row.area_id) === areaId)
    const contest = findRow(dataset.contest, contestId)
    const electionId = String(contest?.election_id)
    const result = (areaId ? dataset.results_area_contest : dataset.results_contest).find(isShown)
    const candidateResults = (
        areaId ? dataset.results_area_contest_candidate : dataset.results_contest_candidate
    ).filter(isShown)
    const candidates = orderResultCandidates(dataset, contestId, locale)
        .map((candidate) => ({
            candidate,
            votes: candidateResults.find(
                (row) => String(row.candidate_id) === String(candidate.id)
            ),
        }))
        .sort((left, right) => toNumber(right.votes?.cast_votes) - toNumber(left.votes?.cast_votes))
    // They are those of the whole contest, so they aren't shown with the votes
    // of an area, unless they won without any.
    const winnerIds =
        areaId && !contest?.is_acclaimed
            ? []
            : dataset.results_contest_candidate
                  .filter(
                      (row) =>
                          String(row.contest_id) === contestId && toNumber(row.winning_position) > 0
                  )
                  .map((row) => String(row.candidate_id))
    const votesForCandidates = candidates
        .filter(({candidate}) => !isBlankOrInvalid(candidate))
        .reduce((total, {votes}) => total + toNumber(votes?.cast_votes), 0)
    const votesInTotal = (candidate: ResultsRow) =>
        isBlankOrInvalid(candidate)
            ? toNumber(result?.total_ballots) || result?.total_votes
            : votesForCandidates
    const otherVotes = [
        [t("resultsPortal.resultsAndParticipation.blankVotes"), result?.total_blank_votes],
        [t("resultsPortal.resultsAndParticipation.invalidVotes"), result?.total_invalid_votes],
    ].filter(([label]) => label)
    const titleId = `contest-${contestId}`

    return (
        <ResultsPanel
            className={[
                "seq-results-contest",
                entityClassName("election", electionId),
                entityClassName("contest", contestId),
                entityClassName("area", areaId),
            ].join(" ")}
        >
            <Box className="seq-results-contest__header">
                <Typography
                    className="seq-results-contest__meta"
                    variant="body2"
                    color="text.secondary"
                >
                    {translatedLabel(
                        findRow(dataset.election, electionId),
                        locale,
                        t("resultsPortal.fallbackElectionName")
                    )}
                </Typography>
                <Typography
                    id={titleId}
                    className="seq-results-contest__title"
                    component="h3"
                    variant="h6"
                >
                    {translatedLabel(
                        contest,
                        locale,
                        t("resultsPortal.fallbackContestName", {contestId})
                    )}
                </Typography>
            </Box>
            {contest?.is_acclaimed ? (
                <Typography className="seq-results-contest__acclamation-note">
                    {t("resultsPortal.acclamationNote")}
                </Typography>
            ) : (
                <Figures votes={result?.total_votes} eligibleVoters={result?.elegible_census} />
            )}
            <Box
                className="seq-results-candidates"
                component="table"
                aria-labelledby={titleId}
                sx={{
                    "borderCollapse": "collapse",
                    "width": "100%",
                    "fontVariantNumeric": "tabular-nums",
                    "& th, & td": {
                        borderBottom: "1px solid",
                        borderColor: "divider",
                        width: {xs: 76, sm: 130},
                        pl: 1.5,
                        pr: 0,
                        py: 1.5,
                        textAlign: "right",
                    },
                    "& thead th": {
                        color: "text.secondary",
                        fontSize: 14,
                        fontWeight: 600,
                        lineHeight: 1.3,
                        verticalAlign: "bottom",
                    },
                    "& th:first-of-type": {width: "auto", pl: 0, textAlign: "left"},
                }}
            >
                <thead>
                    <tr>
                        <th scope="col">{t("resultsPortal.resultsAndParticipation.candidate")}</th>
                        <th scope="col">{t("resultsPortal.resultsAndParticipation.castVotes")}</th>
                        <th scope="col">
                            {t("resultsPortal.resultsAndParticipation.castVotesPercent")}
                        </th>
                    </tr>
                </thead>
                <tbody>
                    {candidates.map(({candidate, votes}) => (
                        <tr
                            key={String(candidate.id)}
                            className={`seq-results-candidate ${entityClassName("candidate", candidate.id)}`}
                        >
                            <Box component="th" scope="row" sx={{fontWeight: 400}}>
                                <Typography
                                    className="seq-results-candidate__name"
                                    component="span"
                                    sx={{fontWeight: 600, mr: 1, overflowWrap: "anywhere"}}
                                >
                                    {translatedLabel(candidate, locale)}
                                </Typography>
                                {winnerIds.includes(String(candidate.id)) && (
                                    <Chip
                                        className="seq-results-candidate__winner"
                                        size="small"
                                        color="success"
                                        label={t("resultsPortal.resultsAndParticipation.winner")}
                                    />
                                )}
                                <Typography
                                    className="seq-results-candidate__description"
                                    variant="body2"
                                    color="text.secondary"
                                    sx={{overflowWrap: "anywhere"}}
                                >
                                    {translatedLabel(candidate, locale, "", "description")}
                                </Typography>
                                <Box
                                    className="seq-results-candidate__bar"
                                    sx={{height: 6, mt: 1, borderRadius: 1, bgcolor: "grey.200"}}
                                >
                                    <Box
                                        className="seq-results-candidate__bar-value"
                                        sx={{
                                            height: "100%",
                                            borderRadius: "inherit",
                                            bgcolor: "brandColor",
                                        }}
                                        style={{
                                            width: `${percentage(votes?.cast_votes, votesInTotal(candidate))}%`,
                                        }}
                                    />
                                </Box>
                            </Box>
                            <td className="seq-results-candidate__votes">
                                {count(votes?.cast_votes)}
                            </td>
                            <td className="seq-results-candidate__share">
                                {share(votes?.cast_votes, votesInTotal(candidate))}
                            </td>
                        </tr>
                    ))}
                </tbody>
            </Box>
            {!contest?.is_acclaimed && otherVotes.length > 0 && (
                <Typography className="seq-results-contest__other-votes" variant="body2">
                    {otherVotes.map(([label, votes], position) => (
                        <React.Fragment key={label}>
                            {position > 0 && " · "}
                            {label}: <strong>{count(votes)}</strong>
                        </React.Fragment>
                    ))}
                </Typography>
            )}
        </ResultsPanel>
    )
}
