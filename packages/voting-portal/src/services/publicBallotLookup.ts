// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Hasura's action for the public check. It is sent without a token, so Hasura
 * runs it as its unauthorized role.
 */
export const PUBLIC_BALLOT_LOOKUP_QUERY = `query PublicLocateBallot(
    $tenant_id: String!
    $election_event_id: String!
    $election_id: String!
    $ballot_id: String!
) {
    public_locate_ballot(
        tenant_id: $tenant_id
        election_event_id: $election_event_id
        election_id: $election_id
        ballot_id: $ballot_id
    ) {
        status
    }
}`

/** The `extensions.code` of the error for a request the server cannot read. */
const INVALID_REQUEST_CODE = "invalid-request"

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
    hasuraUrl: string
    tenantId: string
    electionEventId: string
    electionId: string
    ballotId: string
}

interface GraphQLError {
    extensions?: {code?: unknown}
}

interface PublicBallotLookupResponse {
    data?: {public_locate_ballot?: {status?: unknown} | null} | null
    errors?: Array<GraphQLError>
}

const KNOWN_STATUSES = new Set<string>(Object.values(EPublicBallotLookupStatus))

const isKnownStatus = (value: unknown): value is EPublicBallotLookupStatus =>
    typeof value === "string" && KNOWN_STATUSES.has(value)

const isResponse = (body: unknown): body is PublicBallotLookupResponse =>
    typeof body === "object" && body !== null

export const lookUpPublicBallot = async (
    {hasuraUrl, tenantId, electionEventId, electionId, ballotId}: PublicBallotLookupRequest,
    signal?: AbortSignal
): Promise<PublicBallotLookupResult> => {
    try {
        const response = await fetch(hasuraUrl, {
            method: "POST",
            headers: {"Content-Type": "application/json"},
            credentials: "omit",
            body: JSON.stringify({
                query: PUBLIC_BALLOT_LOOKUP_QUERY,
                variables: {
                    tenant_id: tenantId,
                    election_event_id: electionEventId,
                    election_id: electionId,
                    ballot_id: ballotId,
                },
            }),
            signal,
        })
        if (!response.ok) {
            return {error: EPublicBallotLookupError.UNAVAILABLE}
        }
        const body: unknown = await response.json()
        if (!isResponse(body)) {
            return {error: EPublicBallotLookupError.UNAVAILABLE}
        }
        if (Array.isArray(body.errors) && body.errors.length > 0) {
            const invalid = body.errors.some(
                (error) => error?.extensions?.code === INVALID_REQUEST_CODE
            )
            return {
                error: invalid
                    ? EPublicBallotLookupError.INVALID_REQUEST
                    : EPublicBallotLookupError.UNAVAILABLE,
            }
        }
        const status = body.data?.public_locate_ballot?.status
        return isKnownStatus(status) ? {status} : {error: EPublicBallotLookupError.UNAVAILABLE}
    } catch {
        return {error: EPublicBallotLookupError.UNAVAILABLE}
    }
}
