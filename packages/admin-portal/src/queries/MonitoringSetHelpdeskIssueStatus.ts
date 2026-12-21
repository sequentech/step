// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const MONITORING_SET_HELPDESK_ISSUE_STATUS = gql`
    mutation MonitoringSetHelpdeskIssueStatus(
        $electionEventId: uuid!
        $issueId: uuid!
        $status: String!
    ) {
        monitoringSetHelpdeskIssueStatus(
            election_event_id: $electionEventId
            issue_id: $issueId
            status: $status
        ) {
            issue {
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
        }
    }
`
