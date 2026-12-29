// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {atom} from "jotai"
import type {Database} from "sql.js"
import {GetTallyDataQuery} from "@/gql/graphql"

type Area = GetTallyDataQuery["sequent_backend_area"][number]
type ResultsAreaContest = GetTallyDataQuery["sequent_backend_results_area_contest"][number]

/** The results of a tally, without the figures of each area: an event can have
 * hundreds of thousands, so those on screen are read from the database.
 */
export type TallyDataSnapshot = Omit<
    GetTallyDataQuery,
    | "sequent_backend_area"
    | "sequent_backend_results_area_contest"
    | "sequent_backend_results_area_contest_candidate"
> & {
    sequent_backend_area: Array<Pick<Area, "id" | "name" | "annotations">>
    sequent_backend_results_area_contest: Array<
        Pick<ResultsAreaContest, "election_id" | "contest_id" | "area_id" | "results_event_id">
    >
    sqliteDocumentId: string
    database: Database
}

export const tallyQueryData = atom<TallyDataSnapshot | null>(null)
