// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {ISkippedElection} from "./SkippedElectionsAlert"

/** Where a publication's annotations list the elections it leaves out. */
const SKIPPED_ELECTIONS_ANNOTATION = "skipped_elections"

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const isNonEmptyString = (value: unknown): value is string =>
    typeof value === "string" && value.length > 0

const toSkippedElection = (entry: unknown): ISkippedElection | null => {
    if (!isRecord(entry)) return null
    const {election_id, election_name, reason} = entry
    if (!isNonEmptyString(election_id) || !isNonEmptyString(reason)) return null
    return {
        election_id,
        election_name: typeof election_name === "string" ? election_name : null,
        reason,
    }
}

/** The well-formed skipped elections in a list from the server; anything else is ignored. */
export const parseSkippedElections = (value: unknown): ISkippedElection[] =>
    Array.isArray(value)
        ? value
              .map(toSkippedElection)
              .filter((election): election is ISkippedElection => election !== null)
        : []

/** The elections an event publication leaves out, from its stored annotations. */
export const skippedElectionsFromAnnotations = (annotations: unknown): ISkippedElection[] =>
    isRecord(annotations) ? parseSkippedElections(annotations[SKIPPED_ELECTIONS_ANNOTATION]) : []
