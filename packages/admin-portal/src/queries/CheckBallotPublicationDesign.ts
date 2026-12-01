// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

/** Read-only: reviews a generated publication against the signed design. */
export const CHECK_BALLOT_PUBLICATION_DESIGN = gql`
    mutation CheckBallotPublicationDesign($ballotPublicationId: uuid!, $electionEventId: uuid!) {
        check_ballot_publication_design(
            ballot_publication_id: $ballotPublicationId
            election_event_id: $electionEventId
        ) {
            ballot_publication_id
            published
            official_keys
            signed {
                external_id
                revision
                manifest_sha256
                approved
                mismatches
                restored {
                    enrollment
                    locked_down
                }
            }
        }
    }
`

export interface ISignedDesignReview {
    external_id: string
    revision: number
    manifest_sha256: string
    approved: boolean
    mismatches: string[]
    restored?: {enrollment?: string | null; locked_down?: string | null} | null
}

export interface IDesignReview {
    ballot_publication_id: string
    published: boolean
    official_keys: boolean
    signed?: ISignedDesignReview | null
}

/**
 * Design Publish: the signed design before keys, not for voting. It waits for
 * Publish's signatures when Publish's rule needs them.
 */
export const DESIGN_PUBLISH_BALLOT = gql`
    mutation DesignPublishBallot($electionEventId: uuid!, $ballotPublicationId: uuid!) {
        design_publish_ballot(
            election_event_id: $electionEventId
            ballot_publication_id: $ballotPublicationId
        ) {
            ballot_publication_id
            design_published
            for_voting
            signing_request {
                id
                code
                required
                expires_at
            }
        }
    }
`

export interface IDesignPublishResult {
    ballot_publication_id: string
    design_published: boolean
    for_voting: boolean
    signing_request?: {
        id: string
        code: string
        required: number
        expires_at?: string | null
    } | null
}
