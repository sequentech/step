// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const GET_PUBLICATION_TASKS = gql`
    query GetPublicationTasks($election_event_id: uuid!, $task_ids: [uuid!]!) {
        sequent_backend_tasks_execution(
            where: {election_event_id: {_eq: $election_event_id}, id: {_in: $task_ids}}
        ) {
            id
            execution_status
            logs
            progress
        }
    }
`
