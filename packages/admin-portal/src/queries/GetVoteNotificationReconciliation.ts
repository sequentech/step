// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const GET_VOTE_NOTIFICATION_RECONCILIATION = gql`
    query GetVoteNotificationReconciliation($electionEventId: uuid!) {
        vote_notification_reconciliation(election_event_id: $electionEventId) {
            document
        }
    }
`
