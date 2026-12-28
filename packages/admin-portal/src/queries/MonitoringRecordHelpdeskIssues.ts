// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const MONITORING_RECORD_HELPDESK_ISSUES = gql`
    mutation MonitoringRecordHelpdeskIssues($electionEventId: uuid!, $issues: jsonb!) {
        monitoringRecordHelpdeskIssues(election_event_id: $electionEventId, issues: $issues) {
            issue_ids
        }
    }
`
