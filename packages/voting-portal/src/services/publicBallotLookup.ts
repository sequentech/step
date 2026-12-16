// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export const PUBLIC_BALLOT_LOOKUP_PATH = "/api/public/locate-ballot"

const BALLOT_ID_PATTERN = /^[0-9a-f]{64}$/

/**
 * Returns the Ballot ID in the form the server compares, or undefined when the
 * text is not a whole Ballot ID (64 hexadecimal characters).
 */
export const normalizeBallotId = (text: string | null | undefined): string | undefined => {
    const ballotId = (text ?? "").trim().toLowerCase()
    return BALLOT_ID_PATTERN.test(ballotId) ? ballotId : undefined
}

/** The `status` values the server answers with. */
export enum EPublicBallotLookupStatus {
    FOUND = "found",
    NOT_FOUND = "not-found",
}

export enum EPublicBallotLookupError {
    INVALID_REQUEST = "invalid-request",
    UNAVAILABLE = "unavailable",
}

export type PublicBallotLookupResult =
    | {status: EPublicBallotLookupStatus}
    | {error: EPublicBallotLookupError}

export interface PublicBallotLookupRequest {
    harvestUrl: string
    tenantId: string
    electionEventId: string
    electionId: string
    ballotId: string
}

const KNOWN_STATUSES = new Set<string>(Object.values(EPublicBallotLookupStatus))

const isKnownStatus = (value: unknown): value is EPublicBallotLookupStatus =>
    typeof value === "string" && KNOWN_STATUSES.has(value)

export const publicBallotLookupUrl = (harvestUrl: string): string =>
    `${harvestUrl.trim().replace(/\/+$/, "")}${PUBLIC_BALLOT_LOOKUP_PATH}`

export const lookUpPublicBallot = async (
    {harvestUrl, tenantId, electionEventId, electionId, ballotId}: PublicBallotLookupRequest,
    signal?: AbortSignal
): Promise<PublicBallotLookupResult> => {
    try {
        const response = await fetch(publicBallotLookupUrl(harvestUrl), {
            method: "POST",
            headers: {"Content-Type": "application/json"},
            credentials: "omit",
            body: JSON.stringify({
                tenant_id: tenantId,
                election_event_id: electionEventId,
                election_id: electionId,
                ballot_id: ballotId,
            }),
            signal,
        })
        if (response.status === 400) {
            return {error: EPublicBallotLookupError.INVALID_REQUEST}
        }
        if (!response.ok) {
            return {error: EPublicBallotLookupError.UNAVAILABLE}
        }
        const body: unknown = await response.json()
        const status =
            typeof body === "object" && body !== null
                ? (body as {status?: unknown}).status
                : undefined
        return isKnownStatus(status) ? {status} : {error: EPublicBallotLookupError.UNAVAILABLE}
    } catch {
        return {error: EPublicBallotLookupError.UNAVAILABLE}
    }
}
