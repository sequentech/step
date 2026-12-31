// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {atom} from "jotai"
import {GetTallyDataQuery} from "@/gql/graphql"

type Area = GetTallyDataQuery["sequent_backend_area"][number]

/** The results of a tally, without those of each area: an event can have hundreds of
 * thousands, so the ones on screen are read from the database of `sqliteDocumentId`.
 */
export type TallyDataSnapshot = Omit<
    GetTallyDataQuery,
    | "sequent_backend_area"
    | "sequent_backend_results_area_contest"
    | "sequent_backend_results_area_contest_candidate"
> & {
    sequent_backend_area: Array<Pick<Area, "id" | "name">>
    sqliteDocumentId: string
}

export const tallyQueryData = atom<TallyDataSnapshot | null>(null)
