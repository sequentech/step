// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"
import type {InsertCastVoteMutation} from "../gql/graphql"
import type {TTrackingAnswer} from "../services/vitrine/trackingV3"
import type {IVitrineCast} from "../services/vitrine/types"

export const INSERT_CAST_VOTE = gql`
    mutation InsertCastVote($electionId: uuid!, $ballotId: String!, $content: String!) {
        insert_cast_vote(election_id: $electionId, ballot_id: $ballotId, content: $content) {
            id
            ballot_id
            election_id
            election_event_id
            tenant_id
            election_id
            area_id
            created_at
            last_updated_at
            labels
            annotations
            content
            cast_ballot_signature
            voter_id_string
            election_event_id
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

/** The cast with Vitrine's answer (`InsertCastVoteOutput.vitrine`) and, on an
 * event that logs its ballots, the Tracking ID v3 the ballot box gave a vote
 * cast with no receipt (`tracking`), until the generated types have them. */
export type InsertCastVoteWithVitrineMutation = {
    insert_cast_vote?:
        | (NonNullable<InsertCastVoteMutation["insert_cast_vote"]> & {
              vitrine?: IVitrineCast | null
              tracking?: TTrackingAnswer | null
          })
        | null
}
