// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export interface GetTallyBallotInclusionQuery {
    get_tally_ballot_inclusion: {status: string; reason?: string | null}
}

export const GET_TALLY_BALLOT_INCLUSION = gql`
    query GetTallyBallotInclusion(
        $electionEventId: String!
        $tallySessionId: String!
        $ballotId: String!
    ) {
        get_tally_ballot_inclusion(
            election_event_id: $electionEventId
            tally_session_id: $tallySessionId
            ballot_id: $ballotId
        ) {
            status
            reason
        }
    }
`
