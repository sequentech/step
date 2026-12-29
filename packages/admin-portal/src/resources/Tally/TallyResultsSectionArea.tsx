// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useMemo} from "react"
import {Box, Fade} from "@mui/material"
import {useRecordContext, useTranslate} from "react-admin"
import {Sequent_Backend_Candidate, Sequent_Backend_Election_Event} from "../../gql/graphql"
import {useTranslation} from "react-i18next"
import {Sequent_Backend_Candidate_Extended, RunoffStatus} from "./types"
import {useAtomValue} from "jotai"
import {tallyQueryData} from "@/atoms/tally-candidates"
import {
    EElectionEventWeightedVotingPolicy,
    IContestPresentation,
    ICountingAlgorithm,
    parseEntityPresentation,
    sortByPresentationOrder,
    TallySheetVotingChannel,
    VotingStatusChannel,
} from "@sequentech/ui-core"
import {parseProcessResults, parseResultAnnotations} from "./utils"
import {useAreaCandidates, useAreaContest} from "./areaResults"
import {LoadingResults} from "./TallyElectionsResults"
import {useAliasRenderer} from "@/hooks/useAliasRenderer"
import {useDefaultElectionLang} from "@/hooks/useDefaultElectionLang"
import {
    CandidateResultRow,
    PreferentialProcessResults,
    ResultsAndParticipation,
    ResultsAndParticipationLabelOverrides,
    ResultsParticipationSummary,
} from "@sequentech/ui-essentials"

interface TallyResultsCandidatesProps {
    areaId: string | null | undefined
    contestId: string
    electionId: string
    electionEventId: string
    tenantId: string
    resultsEventId: string | null
    counting_algorithm: ICountingAlgorithm
}

/** Waits before it shows, because the figures often arrive so soon that it would only flash. */
const LateLoader: React.FC = () => (
    <Fade in style={{transitionDelay: "300ms"}}>
        <Box sx={{position: "absolute", width: "100%"}}>
            <LoadingResults />
        </Box>
    </Fade>
)

export const TallyResultsSectionArea: React.FC<TallyResultsCandidatesProps> = (props) => {
    const {
        areaId,
        contestId,
        electionId,
        electionEventId,
        tenantId,
        resultsEventId,
        counting_algorithm,
    } = props
    const {t} = useTranslation()
    const translate = useTranslate()
    const tallyData = useAtomValue(tallyQueryData)
    const aliasRenderer = useAliasRenderer()
    const defaultElectionLang = useDefaultElectionLang(electionId, electionEventId)
    const contest = useMemo(
        () =>
            tallyData?.sequent_backend_contest?.find(
                (candidateContest) => candidateContest.id === contestId
            ),
        [contestId, tallyData?.sequent_backend_contest]
    )

    const candidates: Array<Sequent_Backend_Candidate> | undefined = useMemo(
        () =>
            tallyData?.sequent_backend_candidate
                ?.filter((candidate) => contestId === candidate.contest_id)
                ?.map((candidate): Sequent_Backend_Candidate => candidate),
        [tallyData?.sequent_backend_candidate, contestId]
    )

    const areaContest = {areaId, contestId, electionId, resultsEventId}
    const {
        data: general,
        isReady: isGeneralReady,
        error: generalError,
    } = useAreaContest(areaContest)
    const {
        data: results,
        isReady: areResultsReady,
        error: resultsError,
    } = useAreaCandidates(areaContest)
    const isReady = isGeneralReady && areResultsReady

    const resultsData = useMemo<Array<Sequent_Backend_Candidate_Extended>>(() => {
        if (!candidates) return []

        return candidates.map((candidate, index): Sequent_Backend_Candidate_Extended => {
            const candidateResult = results.find((r) => r.candidate_id === candidate.id)

            return {
                ...candidate,
                rowId: index,
                id: candidate.id || "",
                name: aliasRenderer(candidate.presentation, defaultElectionLang),
                status: "",
                cast_votes: candidateResult?.cast_votes,
                cast_votes_percent: candidateResult?.cast_votes_percent,
                winning_position: candidateResult?.winning_position,
            }
        })
    }, [results, candidates, aliasRenderer, defaultElectionLang])

    const orderedResultsData = useMemo(() => {
        const candidatesOrder = parseEntityPresentation<IContestPresentation>(
            contest?.presentation
        )?.candidates_order

        return sortByPresentationOrder(resultsData, candidatesOrder, {
            getLabel: (candidate) => candidate.name,
            getPresentation: (candidate) => candidate.presentation,
        })
    }, [contest?.presentation, resultsData])

    const weight = useMemo((): number | null => {
        return parseResultAnnotations(general?.[0]?.annotations)?.extended_metrics?.weight ?? null
    }, [general?.[0]])

    const processResults = useMemo(
        () =>
            parseProcessResults(
                general?.[0]?.annotations,
                counting_algorithm
            ) as RunoffStatus | null,
        [general?.[0]?.annotations, counting_algorithm]
    )

    const summary = useMemo<ResultsParticipationSummary | null>(() => {
        const result = general?.[0]
        if (!result) return null

        return {
            id: result.id,
            eligibleCensus: result.elegible_census,
            totalAuditableVotes: result.total_auditable_votes,
            totalAuditableVotesPercent: result.total_auditable_votes_percent,
            totalVotes: result.total_votes,
            totalVotesPercent: result.total_votes_percent,
            totalValidVotes: result.total_valid_votes,
            totalValidVotesPercent: result.total_valid_votes_percent,
            totalInvalidVotes: result.total_invalid_votes,
            totalInvalidVotesPercent: result.total_invalid_votes_percent,
            explicitInvalidVotes: result.explicit_invalid_votes,
            explicitInvalidVotesPercent: result.explicit_invalid_votes_percent,
            implicitInvalidVotes: result.implicit_invalid_votes,
            implicitInvalidVotesPercent: result.implicit_invalid_votes_percent,
            blankVotes: result.total_blank_votes,
            blankVotesPercent: result.total_blank_votes_percent,
            explicitBlankVotes: result.explicit_blank_votes,
            explicitBlankVotesPercent: result.explicit_blank_votes_percent,
            implicitBlankVotes: result.implicit_blank_votes,
            implicitBlankVotesPercent: result.implicit_blank_votes_percent,
            weight,
            votesByChannel: parseResultAnnotations(result.annotations)?.extended_metrics
                ?.votes_by_channel,
        }
    }, [general, weight])

    const resultRows = useMemo<CandidateResultRow[]>(
        () =>
            orderedResultsData.map((candidate) => ({
                id: candidate.id,
                name: candidate.name ?? "-",
                castVotes: candidate.cast_votes,
                castVotesPercent: candidate.cast_votes_percent,
                winningPosition: candidate.winning_position,
            })),
        [orderedResultsData]
    )

    const labels = useMemo<ResultsAndParticipationLabelOverrides>(
        () => ({
            participationSummary: t("tally.table.global"),
            candidateResults: t("tally.table.candidates"),
            total: t("tally.table.total"),
            turnout: t("tally.table.turnout"),
            eligibleCensus: t("tally.table.elegible_census"),
            totalAuditableVotes: t("tally.table.total_auditable_votes"),
            totalVotesCounted: t("tally.table.total_votes_counted"),
            totalValidVotes: t("tally.table.total_valid_votes"),
            totalInvalidVotes: t("tally.table.total_invalid_votes"),
            explicitInvalidVotes: t("tally.table.explicit_invalid_votes"),
            implicitInvalidVotes: t("tally.table.implicit_invalid_votes"),
            blankVotes: t("tally.table.blank_votes"),
            explicitBlankVotes: t("tally.table.explicit_blank_votes"),
            implicitBlankVotes: t("tally.table.implicit_blank_votes"),
            blankVotesChart: t("tally.chart.blankVotes"),
            weight: t("tally.table.weight"),
            options: t("tally.table.options"),
            castVotes: t("tally.table.cast_votes"),
            castVotesPercent: t("tally.table.cast_votes_percent"),
            winningPosition: t("tally.table.winning_position"),
            votesForCandidates: t("tally.chart.votesForCandidates"),
            invalidVotes: t("tally.chart.invalidVotes"),
            nonVoters: t("tally.chart.nonVoters"),
            candidate: t("tally.table.preferential.candidate"),
            round: t("tally.table.preferential.round"),
            winner: t("tally.table.preferential.winner"),
            eliminated: t("tally.table.preferential.eliminated"),
            empty: t("common.label.noResult"),
            participationByChannel: t("tally.table.participation_by_channel"),
            channel: t("tally.table.channel"),
            acclamationNote: t("tally.table.acclamation_note"),
            channelNames: {
                [VotingStatusChannel.Online]: t("tally.table.channel_online"),
                [VotingStatusChannel.Kiosk]: t("tally.table.channel_kiosk"),
                [VotingStatusChannel.EarlyVoting]: t("tally.table.channel_early_voting"),
                [VotingStatusChannel.Telephone]: t("tally.table.channel_telephone"),
                [TallySheetVotingChannel.Paper]: t("tally.table.channel_paper"),
                [TallySheetVotingChannel.Postal]: t("tally.table.channel_postal"),
                [TallySheetVotingChannel.InPerson]: t("tally.table.channel_in_person"),
            },
        }),
        [t]
    )

    const eventRecord = useRecordContext<Sequent_Backend_Election_Event>()
    const weightedVotingForAreas = useMemo((): boolean => {
        return (
            eventRecord?.presentation?.weighted_voting_policy ===
            EElectionEventWeightedVotingPolicy.AREAS_WEIGHTED_VOTING
        )
    }, [eventRecord])

    const electionName: string | undefined = useMemo(() => {
        const election = tallyData?.sequent_backend_election?.find(
            (election) => election.id === electionId
        )
        return election?.presentation
            ? aliasRenderer(election.presentation, defaultElectionLang)
            : undefined
    }, [tallyData?.sequent_backend_election, electionId, aliasRenderer, defaultElectionLang])

    const contestName: string | undefined = useMemo(() => {
        return contest?.presentation
            ? aliasRenderer(contest.presentation, defaultElectionLang)
            : undefined
    }, [contest, aliasRenderer, defaultElectionLang])

    const areaName: string | undefined | null = useMemo(
        () => tallyData?.sequent_backend_area?.find((area) => area.id === areaId)?.name,
        [tallyData?.sequent_backend_area, areaId]
    )

    const getChartName = () => {
        if (electionName && contestName && areaName) {
            return `${electionName} - ${contestName} - ${areaName}`
        } else {
            return "-"
        }
    }

    const isTallyDataMatchCurrentResults = useMemo(() => {
        return (
            resultsEventId &&
            !!tallyData?.sequent_backend_results_event.find((event) => event.id === resultsEventId)
        )
    }, [tallyData?.sequent_backend_results_event, resultsEventId])

    return (
        <>
            {!isTallyDataMatchCurrentResults ? (
                <LoadingResults />
            ) : generalError || resultsError ? (
                <div role="alert">{translate("ra.message.error")}</div>
            ) : (
                <Box sx={{position: "relative", minHeight: isReady ? 0 : "100vh"}}>
                    {isReady ? null : <LateLoader />}
                    {/* The figures of the earlier area keep their place, hidden, until these
                        arrive. So the page doesn't scroll and the charts aren't drawn again. */}
                    {isReady || summary ? (
                        <Box sx={{visibility: isReady ? "visible" : "hidden"}}>
                            <ResultsAndParticipation
                                summary={summary}
                                candidates={resultRows}
                                chartName={getChartName()}
                                labels={labels}
                                showWeight={weightedVotingForAreas}
                                processResults={
                                    counting_algorithm === ICountingAlgorithm.INSTANT_RUNOFF
                                        ? (processResults as PreferentialProcessResults | null)
                                        : null
                                }
                                preferential={
                                    counting_algorithm === ICountingAlgorithm.INSTANT_RUNOFF
                                }
                                acclaimed={Boolean(contest?.is_acclaimed)}
                            />
                        </Box>
                    ) : null}
                </Box>
            )}
        </>
    )
}
