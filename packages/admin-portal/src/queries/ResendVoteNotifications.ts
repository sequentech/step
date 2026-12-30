// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const RESEND_VOTE_NOTIFICATIONS = gql`
    mutation ResendVoteNotifications($electionEventId: uuid!, $unsent: [UnsentVoteNotification!]!) {
        resend_vote_notifications(election_event_id: $electionEventId, unsent: $unsent) {
            task_execution {
                id
            }
        }
    }
`
