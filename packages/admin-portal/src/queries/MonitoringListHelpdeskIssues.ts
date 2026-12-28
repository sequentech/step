// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const MONITORING_LIST_HELPDESK_ISSUES = gql`
    query MonitoringListHelpdeskIssues(
        $electionEventId: uuid!
        $electionId: uuid
        $status: String
        $limit: Int
        $offset: Int
    ) {
        monitoringListHelpdeskIssues(
            election_event_id: $electionEventId
            election_id: $electionId
            status: $status
            limit: $limit
            offset: $offset
        ) {
            issues {
                id
                post_id
                post
                region
                category
                status
                reported_at
                resolved_at
                external_id
            }
            total
        }
    }
`
