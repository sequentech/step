// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Whether the ballot behind a voter's printed Ballot ID is among the inputs a
 * tally run actually counted.
 *
 * The printed Ballot ID is the ballot box's signed short receipt (eight
 * characters of Crockford's base32, `FTBE-MHRX`, see `ballot_receipt.rs` in
 * sequent-core), not a prefix of the long ballot hash. Locating a ballot in the
 * Voting Portal proves only that it was cast, never that a tally counted it, so
 * it is no evidence here.
 *
 * The answer carries no voter, no choice and no other ballot data: only
 * whether the ballot is included, absent from complete evidence of the run's
 * inputs, or why that cannot be said.
 */

/** Crockford's base32, the ballot box's alphabet. */
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
const CHARACTERS = 8
const GROUP = 4
const SEPARATOR = "-"

/**
 * A typed Ballot ID in its canonical form, read as `normalize_ballot_id` in
 * sequent-core reads one: any case, with or without the hyphen or spaces, O as
 * 0 and I or L as 1. `null` when it is not one.
 */
export function normalizeShortBallotId(typed: string): string | null {
    let characters = ""
    for (const character of typed) {
        if (character === SEPARATOR || /\s/.test(character)) continue
        const upper = character.toUpperCase()
        const read = upper === "O" ? "0" : upper === "I" || upper === "L" ? "1" : upper
        if (read.length !== 1 || !ALPHABET.includes(read)) return null
        characters += read
    }
    if (characters.length !== CHARACTERS) return null
    return `${characters.slice(0, GROUP)}${SEPARATOR}${characters.slice(GROUP)}`
}

/**
 * Why inclusion cannot be said:
 * - `unresolved`: the Ballot ID names no single authentic signed receipt in
 *   the tally's election event;
 * - `not_cast`: its ballot was received but never cast;
 * - `sealed`: the event's ballot box is sealed to its HSM key, so its
 *   ciphertexts cannot be read for the check;
 * - `no_evidence`: the run kept no record of its actual inputs to check
 *   against;
 * - `incomplete`: the run has not finished, or its record of its inputs is
 *   not complete, so absence cannot be concluded;
 * - `partial`: only some of the ballot's contests are among the inputs;
 * - `error`: the check could not run.
 */
export const UNAVAILABLE_REASONS = [
    "unresolved",
    "not_cast",
    "sealed",
    "no_evidence",
    "incomplete",
    "partial",
    "error",
] as const

export type UnavailableReason = (typeof UNAVAILABLE_REASONS)[number]

export type BallotInclusion =
    | {status: "included"}
    | {status: "absent"}
    | {status: "unavailable"; reason: UnavailableReason}

/** What the officer typed is no Ballot ID: nothing was asked. */
export type InclusionCheck = BallotInclusion | {status: "malformed"}

export interface InclusionScope {
    electionEventId: string
    tallySessionId: string
}

/** Asks the platform about one normalized Ballot ID in one tally session. */
export type InclusionLookup = (query: InclusionScope & {ballotId: string}) => Promise<unknown>

const ERROR: BallotInclusion = {status: "unavailable", reason: "error"}

/**
 * The platform's answer, reduced to its status and reason. Anything not
 * recognized exactly reads as unavailable, never as included or absent; any
 * other field is dropped.
 */
export function inclusionOf(answer: unknown): BallotInclusion {
    if (!answer || typeof answer !== "object") return ERROR
    const {status, reason} = answer as {status?: unknown; reason?: unknown}
    if (status === "included") return {status: "included"}
    if (status === "absent") return {status: "absent"}
    if (
        status === "unavailable" &&
        typeof reason === "string" &&
        (UNAVAILABLE_REASONS as readonly string[]).includes(reason)
    ) {
        return {status: "unavailable", reason: reason as UnavailableReason}
    }
    return ERROR
}

/** Checks a typed Ballot ID; a failed lookup is unavailable. */
export async function checkBallotInclusion(
    lookup: InclusionLookup,
    scope: InclusionScope,
    typed: string
): Promise<InclusionCheck> {
    const ballotId = normalizeShortBallotId(typed)
    if (!ballotId) return {status: "malformed"}
    try {
        return inclusionOf(await lookup({...scope, ballotId}))
    } catch {
        return ERROR
    }
}

/**
 * A lookup that never affirms nor denies inclusion, for a story or a
 * platform without the check.
 */
export const noInclusionEvidence: InclusionLookup = async () => ({
    status: "unavailable",
    reason: "no_evidence",
})
