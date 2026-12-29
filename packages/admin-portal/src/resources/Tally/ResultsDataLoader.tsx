// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useTranslate} from "react-admin"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import {
    Sequent_Backend_Area_Contest,
    Sequent_Backend_Candidate,
    Sequent_Backend_Contest,
    Sequent_Backend_Election,
    Sequent_Backend_Results_Contest,
    Sequent_Backend_Results_Contest_Candidate,
    Sequent_Backend_Results_Election,
    Sequent_Backend_Results_Election_Area,
    Sequent_Backend_Results_Event,
} from "@/gql/graphql"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {useTenantStore} from "@/providers/TenantContextProvider"
import {useSetAtom} from "jotai"
import React, {useEffect, useMemo} from "react"
import {useManagedDatabase, useSQLQuery} from "@/hooks/useSQLiteDatabase"
import {isString} from "@sequentech/ui-core"
import {IResultDocuments} from "@/types/results"

export interface ResultsDataLoaderProps {
    resultsEventId: string
    electionEventId: string
    isTallyCompleted: boolean
    contests: Array<Sequent_Backend_Contest>
    electionIds: Array<string>
    databaseName: string
}

export const ResultsDataLoader: React.FC<ResultsDataLoaderProps> = ({
    resultsEventId,
    electionEventId,
    isTallyCompleted,
    contests,
    electionIds,
    databaseName,
}) => {
    const translate = useTranslate()
    const [tenantId] = useTenantStore()
    const setTallyQueryData = useSetAtom(tallyQueryData)

    const contestIds = useMemo(() => contests.map((c) => c.id), [contests])

    const {
        database,
        isReady: isDbReady,
        error: dbError,
    } = useManagedDatabase(databaseName, electionEventId ? electionEventId : undefined)

    const {
        data: area,
        isReady: isAreaReady,
        error: isAreaReadyError,
    } = useSQLQuery(
        `SELECT id, name, annotations FROM area WHERE election_event_id = ? and tenant_id = ?`,
        [electionEventId, tenantId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: area_contest,
        isReady: isAreaContestReady,
        error: isAreaContestReadyError,
    } = useSQLQuery(
        `SELECT * FROM area_contest WHERE election_event_id = ? and tenant_id = ? and contest_id in (${contestIds
            .map(() => "?")
            .join(",")})`,
        [electionEventId, tenantId, ...contestIds],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!electionEventId && !!tenantId && contestIds.length > 0,
        }
    )

    const {
        data: election,
        isReady: isElectionReady,
        error: isElectionReadyError,
    } = useSQLQuery(
        `SELECT * FROM election WHERE election_event_id = ? and tenant_id = ? and id in (${electionIds
            .map(() => "?")
            .join(",")})`,
        [electionEventId, tenantId, ...electionIds],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!electionEventId && !!tenantId && electionIds.length > 0,
        }
    )

    const {
        data: candidate,
        isReady: isCandidateReady,
        error: isCandidateReadyError,
    } = useSQLQuery(
        `SELECT * FROM candidate WHERE election_event_id = ? and tenant_id = ? and contest_id in (${contestIds
            .map(() => "?")
            .join(",")})`,
        [electionEventId, tenantId, ...contestIds],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!electionEventId && !!tenantId && contestIds.length > 0,
        }
    )

    const {
        data: contest,
        isReady: isContestReady,
        error: isContestReadyError,
    } = useSQLQuery(
        `SELECT * FROM contest WHERE election_event_id = ? and tenant_id = ? and id in (${contestIds
            .map(() => "?")
            .join(",")})`,
        [electionEventId, tenantId, ...contestIds],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!electionEventId && !!tenantId && contestIds.length > 0,
        }
    )

    const {
        data: results_event,
        isReady: isResultsEventReady,
        error: isResultsEventReadyError,
    } = useSQLQuery(
        `SELECT * FROM results_event WHERE election_event_id = ? and tenant_id = ? and id = ?`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: results_election,
        isReady: isResultsElectionReady,
        error: isResultsElectionReadyError,
    } = useSQLQuery(
        `SELECT * FROM results_election WHERE election_event_id = ? and tenant_id = ? and results_event_id = ?`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: results_contest_candidate,
        isReady: isResultsContestCandidateReady,
        error: isResultsContestCandidateReadyError,
    } = useSQLQuery(
        `SELECT * FROM results_contest_candidate WHERE election_event_id = ? and tenant_id = ? and results_event_id = ?`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: results_contest,
        isReady: isResultsContestReady,
        error: isResultsContestReadyError,
    } = useSQLQuery(
        `SELECT * FROM results_contest WHERE election_event_id = ? and tenant_id = ? and results_event_id = ?`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: results_area_contest,
        isReady: isResultsAreaContestReady,
        error: isResultsAreaContestReadyError,
    } = useSQLQuery(
        `SELECT election_id, contest_id, area_id, results_event_id FROM results_area_contest WHERE election_event_id = ? and tenant_id = ? and results_event_id = ?`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const {
        data: results_election_area,
        isReady: isResultsElectionAreaReady,
        error: isResultsElectionAreaReadyError,
    } = useSQLQuery(
        `SELECT * FROM results_election_area WHERE election_event_id = ? and tenant_id = ? and results_event_id = ? and documents IS NOT NULL`,
        [electionEventId, tenantId, resultsEventId],
        {
            databaseName: databaseName,
            enabled: isDbReady && !!resultsEventId && !!electionEventId && !!tenantId,
        }
    )

    const tallyData = useMemo<Omit<TallyDataSnapshot, "sqliteDocumentId" | "database">>(
        () => ({
            sequent_backend_area: area as TallyDataSnapshot["sequent_backend_area"],
            sequent_backend_area_contest: area_contest as Sequent_Backend_Area_Contest[],
            sequent_backend_election: election as Sequent_Backend_Election[],
            sequent_backend_candidate: candidate as Sequent_Backend_Candidate[],
            sequent_backend_contest: contest as Sequent_Backend_Contest[],
            sequent_backend_results_event: results_event as Sequent_Backend_Results_Event[],
            sequent_backend_results_election:
                results_election as Sequent_Backend_Results_Election[],
            sequent_backend_results_contest_candidate:
                results_contest_candidate as Sequent_Backend_Results_Contest_Candidate[],
            sequent_backend_results_contest: results_contest.map((contest) => {
                if (isString(contest.documents)) {
                    try {
                        contest.documents = JSON.parse(contest.documents) as IResultDocuments
                    } catch (e) {
                        console.error("error parsing contest documents" + e)
                    }
                }
                return contest
            }) as Sequent_Backend_Results_Contest[],
            sequent_backend_results_area_contest:
                results_area_contest as TallyDataSnapshot["sequent_backend_results_area_contest"],
            sequent_backend_results_election_area:
                results_election_area as Sequent_Backend_Results_Election_Area[],
        }),
        [
            area,
            area_contest,
            election,
            candidate,
            contest,
            results_event,
            results_election,
            results_contest_candidate,
            results_contest,
            results_area_contest,
            results_election_area,
        ]
    )

    const queryError =
        dbError ||
        [
            isAreaReadyError,
            isAreaContestReadyError,
            isElectionReadyError,
            isCandidateReadyError,
            isContestReadyError,
            isResultsEventReadyError,
            isResultsElectionReadyError,
            isResultsContestCandidateReadyError,
            isResultsContestReadyError,
            isResultsAreaContestReadyError,
            isResultsElectionAreaReadyError,
        ].find(Boolean)

    const allQueriesReady =
        isDbReady &&
        isAreaReady &&
        isAreaContestReady &&
        isElectionReady &&
        isCandidateReady &&
        isContestReady &&
        isResultsEventReady &&
        isResultsElectionReady &&
        isResultsContestCandidateReady &&
        isResultsContestReady &&
        isResultsAreaContestReady &&
        isResultsElectionAreaReady

    useEffect(() => {
        setTallyQueryData(null)
    }, [databaseName, electionEventId, resultsEventId, setTallyQueryData])

    useEffect(() => {
        setTallyQueryData(
            database && allQueriesReady && !queryError
                ? {...tallyData, sqliteDocumentId: databaseName, database}
                : null
        )
    }, [allQueriesReady, database, databaseName, queryError, setTallyQueryData, tallyData])

    return queryError ? <div role="alert">{translate("ra.message.error")}</div> : null
}
