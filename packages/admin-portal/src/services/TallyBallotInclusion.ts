// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Whether the ballot behind a voter's receipt is among the inputs a tally run
 * actually counted.
 *
 * The receipt is referred to by its printed Ballot ID, the ballot box's signed
 * short receipt (eight characters of Crockford's base32, `FTBE-MHRX`, see
 * `ballot_receipt.rs` in sequent-core), or by the full 64-hex-digit ballot
 * hash it signs; never by a prefix of that hash. Locating a ballot in the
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

/** Hex digits of the full ballot hash a receipt signs. */
const BALLOT_HASH_HEX_DIGITS = 64

/**
 * A typed full ballot hash in lowercase, read as `full_ballot_hash` in
 * windmill reads one: exactly 64 hex digits once surrounding whitespace is
 * trimmed. A prefix or any other length is not one. `null` when it is not.
 */
export function normalizeFullBallotHash(typed: string): string | null {
    const trimmed = typed.trim()
    if (trimmed.length !== BALLOT_HASH_HEX_DIGITS || !/^[0-9a-fA-F]+$/.test(trimmed)) {
        return null
    }
    return trimmed.toLowerCase()
}

/**
 * What the officer typed as the one reference the platform is asked about:
 * a full ballot hash, or else a short Ballot ID. The two never overlap.
 */
export function normalizeBallotReference(typed: string): string | null {
    return normalizeFullBallotHash(typed) ?? normalizeShortBallotId(typed)
}

/**
 * Why inclusion cannot be said:
 * - `unresolved`: the reference names no single authentic signed receipt of
 *   an election and area of the tally;
 * - `not_cast`: its ballot was received but never cast;
 * - `not_electoral`: the tally is an initialization report, which counts no
 *   cast ballots;
 * - `sealed`: the ballot is sealed to the event's HSM key and the tally kept
 *   no ballot box seal to check it against;
 * - `no_evidence`: the run kept no record of its actual inputs complete
 *   enough to check against;
 * - `incomplete`: the run has not finished, or its record of its inputs is
 *   not complete, so absence cannot be concluded;
 * - `partial`: only some of the ballot's contests are among the inputs;
 * - `inconsistent`: the run's records of its inputs disagree;
 * - `error`: the check could not run.
 */
export const UNAVAILABLE_REASONS = [
    "unresolved",
    "not_cast",
    "not_electoral",
    "sealed",
    "no_evidence",
    "incomplete",
    "partial",
    "inconsistent",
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

/** Checks a typed Ballot ID or full ballot hash; a failed lookup is unavailable. */
export async function checkBallotInclusion(
    lookup: InclusionLookup,
    scope: InclusionScope,
    typed: string
): Promise<InclusionCheck> {
    const ballotId = normalizeBallotReference(typed)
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
