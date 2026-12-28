// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const UPDATE_EVENT_VOTING_STATUS = gql`
    mutation UpdateEventVotingStatus(
        $electionEventId: uuid!
        $votingStatus: VotingStatus!
        $votingChannel: [VotingStatusChannel]
    ) {
        update_event_voting_status(
            election_event_id: $electionEventId
            voting_status: $votingStatus
            voting_channels: $votingChannel
        ) {
            election_event_id
            skipped_elections {
                election_id
                election_name
                reason
            }
            signing_request {
                id
                code
                required
                expires_at
            }
        }
    }
`
