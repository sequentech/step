// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const EXPORT_ELECTION_EVENT_LOGS = gql`
    mutation ExportElectionEventLogs(
        $electionEventId: uuid!
        $format: String!
        $createdFrom: String
        $createdTo: String
        $timeZone: String
        $scope: String
        $electionId: String
        $areaId: String
        $username: String
        $areaIds: [String!]
        $accountKind: String
        $tallyAuthorization: Boolean
    ) {
        export_election_event_logs(
            election_event_id: $electionEventId
            format: $format
            created_from: $createdFrom
            created_to: $createdTo
            time_zone: $timeZone
            scope: $scope
            election_id: $electionId
            area_id: $areaId
            username: $username
            area_ids: $areaIds
            account_kind: $accountKind
            tally_authorization: $tallyAuthorization
        ) {
            document_id
            task_execution {
                id
                name
                execution_status
                created_at
                start_at
                end_at
                logs
                annotations
                labels
                executed_by_user
                tenant_id
                election_event_id
                type
            }
        }
    }
`
