// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {Database} from "sql.js"
import {
    Sequent_Backend_Results_Area_Contest,
    Sequent_Backend_Results_Area_Contest_Candidate,
} from "@/gql/graphql"
import {queryRows} from "@/hooks/useSQLiteDatabase"

export interface AreaContest {
    areaId: string
    contestId: string
    electionId: string
    resultsEventId: string
}

// No index covers these columns. The area goes first because it rules out
// nearly every row, which halves the time of a query.
const OF_AREA_CONTEST =
    "WHERE area_id = ? AND contest_id = ? AND election_id = ? AND results_event_id = ?"

const paramsOf = ({areaId, contestId, electionId, resultsEventId}: AreaContest) => [
    areaId,
    contestId,
    electionId,
    resultsEventId,
]

export const readAreaContest = (database: Database, areaContest: AreaContest) =>
    queryRows<Sequent_Backend_Results_Area_Contest>(
        database,
        `SELECT * FROM results_area_contest ${OF_AREA_CONTEST} LIMIT 1`,
        paramsOf(areaContest)
    )

export const readAreaCandidates = (database: Database, areaContest: AreaContest) =>
    queryRows<Sequent_Backend_Results_Area_Contest_Candidate>(
        database,
        `SELECT * FROM results_area_contest_candidate ${OF_AREA_CONTEST}`,
        paramsOf(areaContest)
    )
