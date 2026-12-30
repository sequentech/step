// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {IAreaContestResults, ICandidateResults, IInvalidVotes} from "@/types/TallySheets"

// A type-only import: utils pulls in UI libraries this module does not need.
import type {ISharedValidationError} from "./utils"

// sequent_core::services::tally_sheet_validation::TALLY_COUNT_OUT_OF_RANGE
const TALLY_COUNT_OUT_OF_RANGE = "tally_count_out_of_range"

const unsignedIntegerRegExp = /^[0-9]+$/

const toOptionalU64 = (value: unknown): number | undefined => {
    const parsed =
        typeof value === "number"
            ? value
            : typeof value === "string" && unsignedIntegerRegExp.test(value)
              ? Number(value)
              : undefined

    return typeof parsed === "number" && Number.isSafeInteger(parsed) && parsed >= 0
        ? parsed
        : undefined
}

const normalizeInvalidVotes = (invalidVotes?: IInvalidVotes): IInvalidVotes | undefined =>
    invalidVotes
        ? {
              total_invalid: toOptionalU64(invalidVotes.total_invalid),
              implicit_invalid: toOptionalU64(invalidVotes.implicit_invalid),
              explicit_invalid: toOptionalU64(invalidVotes.explicit_invalid),
          }
        : undefined

const normalizeCandidateResults = (
    candidateResults: IAreaContestResults["candidate_results"]
): {[id: string]: ICandidateResults} =>
    Object.fromEntries(
        Object.entries(candidateResults ?? {}).map(([candidateId, result]) => [
            candidateId,
            {
                ...result,
                total_votes: toOptionalU64(result.total_votes),
            },
        ])
    )

/**
 * Keeps transient form values safe for the Rust/WASM u64 boundary. Text inputs and
 * old local-storage drafts can contain numeric strings or an empty string even though
 * the public TypeScript model only exposes numbers.
 */
export const normalizeAreaContestResults = (content: IAreaContestResults): IAreaContestResults => ({
    ...content,
    total_votes: toOptionalU64(content.total_votes),
    total_valid_votes: toOptionalU64(content.total_valid_votes),
    invalid_votes: normalizeInvalidVotes(content.invalid_votes),
    total_blank_votes: toOptionalU64(content.total_blank_votes),
    blank_ballots: toOptionalU64(content.blank_ballots),
    census: toOptionalU64(content.census),
    candidate_results: normalizeCandidateResults(content.candidate_results),
})

const exceedsSafeRange = (value: unknown): boolean =>
    typeof value === "number"
        ? value > Number.MAX_SAFE_INTEGER
        : typeof value === "string" &&
          unsignedIntegerRegExp.test(value) &&
          Number(value) > Number.MAX_SAFE_INTEGER

/**
 * Reports the counts the form cannot hold exactly. Normalization drops them as
 * missing, so they must be caught before it, or the sheet could pass without them.
 */
export const outOfRangeCountErrors = (content: IAreaContestResults): ISharedValidationError[] =>
    [
        content.total_votes,
        content.total_valid_votes,
        content.total_blank_votes,
        content.blank_ballots,
        content.census,
        content.invalid_votes?.total_invalid,
        content.invalid_votes?.implicit_invalid,
        content.invalid_votes?.explicit_invalid,
        ...Object.values(content.candidate_results ?? {}).map((result) => result.total_votes),
    ]
        .filter(exceedsSafeRange)
        .map((count) => ({
            code: TALLY_COUNT_OUT_OF_RANGE,
            message: `This count (${count}) is larger than the form can hold (${Number.MAX_SAFE_INTEGER})`,
            params: {count: String(count), limit: String(Number.MAX_SAFE_INTEGER)},
        }))
