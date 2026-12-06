// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const GET_ELECTION_EVENT_VOTER_LIST_SCOPE = gql`
    query GetElectionEventVoterListScope($electionEventId: uuid!) {
        voterListScope: getElectionEventVoterListScope(election_event_id: $electionEventId) {
            scope
        }
    }
`
