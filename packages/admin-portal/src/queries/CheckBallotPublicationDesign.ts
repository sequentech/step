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
