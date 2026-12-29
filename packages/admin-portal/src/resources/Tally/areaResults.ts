// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {useAtomValue} from "jotai"
import {tallyQueryData} from "@/atoms/tally-candidates"
import {
    Sequent_Backend_Results_Area_Contest,
    Sequent_Backend_Results_Area_Contest_Candidate,
} from "@/gql/graphql"
import {useSQLQuery} from "@/hooks/useSQLiteDatabase"

export interface AreaContest {
    areaId?: string | null
    contestId: string
    electionId: string
    resultsEventId: string | null
}

const useRowsOfAreaContest = <T>(
    query: string,
    {areaId, contestId, electionId, resultsEventId}: AreaContest
) =>
    useSQLQuery<T>(query, [areaId ?? null, contestId, electionId, resultsEventId], {
        databaseName: useAtomValue(tallyQueryData)?.sqliteDocumentId,
        enabled: !!areaId && !!resultsEventId,
    })

// The files of earlier tallies have no index for these columns. There, the area goes
// first because it rules out nearly every row, which halves the time of a query.
const OF_AREA_CONTEST =
    "WHERE area_id = ? AND contest_id = ? AND election_id = ? AND results_event_id = ?"

export const useAreaContest = (areaContest: AreaContest) =>
    useRowsOfAreaContest<Sequent_Backend_Results_Area_Contest>(
        `SELECT * FROM results_area_contest ${OF_AREA_CONTEST} LIMIT 1`,
        areaContest
    )

export const useAreaCandidates = (areaContest: AreaContest) =>
    useRowsOfAreaContest<Sequent_Backend_Results_Area_Contest_Candidate>(
        `SELECT * FROM results_area_contest_candidate ${OF_AREA_CONTEST}`,
        areaContest
    )
