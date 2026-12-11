// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

// `head0` is the note of the ballots log's checkpoint this device verified
// (Tracking ID v3); `tracking` is the ballot box's VRF answer, which the
// device checks before it shows the code.
export const RECEIVE_BALLOT = gql`
    mutation ReceiveBallot(
        $electionId: uuid!
        $ballotId: String!
        $content: String!
        $head0: String
    ) {
        receive_ballot(
            election_id: $electionId
            ballot_id: $ballotId
            content: $content
            head0: $head0
        ) {
            ballot_id
            received_at
            key_id
            received_signature
            tracking {
                suite
                tracking_id
                commit
                head_size
                head_root
                head_time
                head_sig
                vrf_proof
                short_len
                head_log_sig
            }
            vitrine {
                kind
                text
                reason
            }
        }
    }
`
