// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {PublicLocateBallotQueryVariables} from "../gql/graphql"
import {PUBLIC_LOCATE_BALLOT} from "../queries/PublicLocateBallot"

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

/** Why there is no answer. Trying again helps only when it is `UNAVAILABLE`. */
export enum EPublicBallotLookupError {
    INVALID_REQUEST = "invalid-request",
    NOT_OFFERED = "not-offered",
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

/** The refusals the server names in the `extensions.code` of its error. */
const REFUSALS = new Set<string>([
    EPublicBallotLookupError.INVALID_REQUEST,
    EPublicBallotLookupError.NOT_OFFERED,
])

const isKnownStatus = (value: unknown): value is EPublicBallotLookupStatus =>
    typeof value === "string" && KNOWN_STATUSES.has(value)

const isRefusal = (value: unknown): value is EPublicBallotLookupError =>
    typeof value === "string" && REFUSALS.has(value)

const isResponse = (body: unknown): body is PublicBallotLookupResponse =>
    typeof body === "object" && body !== null

export const lookUpPublicBallot = async (
    {hasuraUrl, tenantId, electionEventId, electionId, ballotId}: PublicBallotLookupRequest,
    signal?: AbortSignal
): Promise<PublicBallotLookupResult> => {
    const variables: PublicLocateBallotQueryVariables = {
        tenant_id: tenantId,
        election_event_id: electionEventId,
        election_id: electionId,
        ballot_id: ballotId,
    }
    try {
        // Without a content type the browser sends the body as plain text, which
        // Hasura accepts and which needs no preflight request.
        const response = await fetch(hasuraUrl, {
            method: "POST",
            credentials: "omit",
            body: JSON.stringify({query: PUBLIC_LOCATE_BALLOT, variables}),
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
            const refusal = body.errors.map((error) => error?.extensions?.code).find(isRefusal)
            return {error: refusal ?? EPublicBallotLookupError.UNAVAILABLE}
        }
        const status = body.data?.public_locate_ballot?.status
        return isKnownStatus(status) ? {status} : {error: EPublicBallotLookupError.UNAVAILABLE}
    } catch {
        return {error: EPublicBallotLookupError.UNAVAILABLE}
    }
}
