// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ParsedAnnotations, RunoffStatus} from "./types"
import {
    Sequent_Backend_Candidate,
    Sequent_Backend_Contest,
    TallyResolutionInput,
} from "@/gql/graphql"
import {
    ENumberFormatPolicy,
    formatNumber,
    ICandidate,
    IContest,
    ICountingAlgorithm,
} from "@sequentech/ui-core"
import {
    ETallyKeyRestoreEligibility,
    ITallyExecutionStatus,
    ITallyTrusteeStatus,
} from "@/types/ceremonies"

/**
 * A trustee may restore their private key only while they are part of the tally
 * ceremony, still waiting to upload it, and the tally is accepting keys.
 */
export const getTallyKeyRestoreEligibility = (
    trusteeStatus: ITallyTrusteeStatus | null,
    tallyExecutionStatus: string | null | undefined
): ETallyKeyRestoreEligibility =>
    trusteeStatus === ITallyTrusteeStatus.WAITING &&
    (tallyExecutionStatus === ITallyExecutionStatus.STARTED ||
        tallyExecutionStatus === ITallyExecutionStatus.CONNECTED)
        ? ETallyKeyRestoreEligibility.ALLOWED
        : ETallyKeyRestoreEligibility.DENIED

/** The part of a tally session's tie-break record a decision on it needs. */
export interface TieBreakRecord {
    id: string
    contest_id?: string | null
}

/**
 * The decisions to submit: one per record in `records` the administrator
 * chose a candidate for (`selections`, by record id). Each names its record,
 * since a tie for several seats has one record per seat in the same contest.
 */
export const tallyResolutionInputs = (
    selections: Readonly<Record<string, string>>,
    records: readonly TieBreakRecord[]
): TallyResolutionInput[] =>
    records.flatMap((record) => {
        const selected = selections[record.id]
        return record.contest_id && selected
            ? [
                  {
                      contest_id: record.contest_id,
                      selected_candidate_id: selected,
                      resolution_id: record.id,
                  },
              ]
            : []
    })

/** The contests with more than one record in `records`: one per seat of a tie. */
export const contestsWithSeveralRecords = (records: readonly TieBreakRecord[]): Set<string> => {
    const seen = new Set<string>()
    const several = new Set<string>()
    for (const {contest_id} of records) {
        if (!contest_id) continue
        if (seen.has(contest_id)) several.add(contest_id)
        seen.add(contest_id)
    }
    return several
}

/**
 * The tied candidates' share of their contest's votes, as a percentage with one
 * decimal and no % sign, or undefined while the contest's total is unknown.
 */
export const formatTiedVoteShare = (
    tiedVotes: number,
    totalVotes: number | undefined,
    numberFormatPolicy: ENumberFormatPolicy
): string | undefined =>
    totalVotes === undefined
        ? undefined
        : formatNumber(totalVotes > 0 ? (tiedVotes / totalVotes) * 100 : 0, numberFormatPolicy, 1)

/**
 * Safely extracts the value from a GraphQL 'Maybe<T>' type.
 * Returns undefined if the value is null or undefined.
 */
const safeExtract = <T>(maybeValue: T | null | undefined): T | undefined => {
    return maybeValue === null || maybeValue === undefined ? undefined : maybeValue
}

export const orderItemsByIds = <T extends {id: string}>(
    items: readonly T[],
    orderedIds: readonly string[]
): T[] => {
    const itemById = new Map(items.map((item) => [item.id, item]))
    const seenIds = new Set<string>()

    return orderedIds.reduce<T[]>((orderedItems, id) => {
        if (seenIds.has(id)) return orderedItems
        seenIds.add(id)

        const item = itemById.get(id)
        if (item) orderedItems.push(item)
        return orderedItems
    }, [])
}

const convertSequentCandidateToICandidate = (
    backendCandidate: Sequent_Backend_Candidate
): ICandidate => {
    // Implement mapping logic here if will be neccecery
    return backendCandidate as ICandidate
}

/**
 * Converts a single Sequent_Backend_Contest object to an IContest object.
 * @param contest The contest object from the backend/GraphQL.
 * @returns The converted IContest object.
 */
export function convertSequentContestToIContest(contest: Sequent_Backend_Contest): IContest {
    const convertedCandidates: Array<ICandidate> = contest.candidates.map(
        convertSequentCandidateToICandidate
    )

    const backendIsEncryptedValue = safeExtract(contest.is_encrypted)

    const isEncrypted: boolean = backendIsEncryptedValue ? true : false

    return {
        id: contest.id,
        tenant_id: contest.tenant_id,
        election_event_id: contest.election_event_id,
        election_id: contest.election_id,
        max_votes: safeExtract(contest.max_votes) ?? 0,
        min_votes: safeExtract(contest.min_votes) ?? 0,
        winning_candidates_num: safeExtract(contest.winning_candidates_num) ?? 0,
        is_encrypted: isEncrypted,
        description: safeExtract(contest.description),
        voting_type: safeExtract(contest.voting_type),
        counting_algorithm: safeExtract(contest.counting_algorithm) as ICountingAlgorithm,
        created_at: safeExtract(contest.created_at),
        candidates: convertedCandidates,
        presentation: contest.presentation ? JSON.parse(contest.presentation) : undefined,
    }
}

/**
 * Maps an array of Sequent_Backend_Contest to an array of IContest
 * @param contests Array of backend contest objects.
 * @returns Array of IContest objects.
 */
export function convertContestsArray(contests: Array<Sequent_Backend_Contest>): Array<IContest> {
    return contests.map(convertSequentContestToIContest)
}

export const parseResultAnnotations = (annotations: unknown): ParsedAnnotations | null => {
    if (!annotations) return null

    try {
        const parsed = typeof annotations === "string" ? JSON.parse(annotations) : annotations
        return typeof parsed === "object" && parsed !== null ? (parsed as ParsedAnnotations) : null
    } catch {
        return null
    }
}

/**
 * Parses and processes contest results based on counting algorithm.
 * Handles IRV/Runoff voting and other algorithms.
 *
 * @param annotations - Raw annotations string from general results
 * @param counting_algorithm - The counting algorithm used for this contest
 * @returns Parsed process results or null if parsing fails or no results available
 */
export const parseProcessResults = (
    annotations: string | null | undefined,
    counting_algorithm: ICountingAlgorithm
): RunoffStatus | unknown | null => {
    try {
        const parsedAnnotations = parseResultAnnotations(annotations)

        const results = parsedAnnotations?.process_results ?? null

        if (results && counting_algorithm) {
            switch (counting_algorithm) {
                case ICountingAlgorithm.INSTANT_RUNOFF: {
                    const runoffResults = results as RunoffStatus
                    return runoffResults
                }
                default:
                    console.log("Unknown counting algorithm process_results:", results)
                    return results
            }
        }

        return null
    } catch (error) {
        console.error("Error parsing process_results:", error)
        return null
    }
}
