// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const GET_VOTE_NOTIFICATION_STATUS = gql`
    query GetVoteNotificationStatus($electionEventId: uuid!) {
        vote_notification_status(election_event_id: $electionEventId) {
            pending
            delivered
            failed
            expired
            not_due
            off
            oldest_pending
        }
    }
`
