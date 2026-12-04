// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

// Elections by their authorization key: the external ID, or the ID when the
// Election has none (`authorization_alias` in windmill).
export const GET_ELECTIONS_BY_EXTERNAL_ID = gql`
    query GetElectionsByExternalId(
        $external_ids: [String!]!
        $ids: [uuid!]! = []
        $election_event_id: uuid
    ) {
        sequent_backend_election(
            where: {
                election_event_id: {_eq: $election_event_id}
                _or: [
                    {external_id: {_in: $external_ids}}
                    {
                        id: {_in: $ids}
                        _or: [{external_id: {_is_null: true}}, {external_id: {_eq: ""}}]
                    }
                ]
            }
        ) {
            id
            external_id
            election_event_id
            presentation
        }
    }
`
