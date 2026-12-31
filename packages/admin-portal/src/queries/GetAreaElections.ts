// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

// The Elections of some Areas: each Area's Contests name their Election, and
// the Election Event's Elections give the keys to show them by.
export const GET_AREA_ELECTIONS = gql`
    query GetAreaElections($electionEventId: uuid!, $areaIds: [uuid!]!) {
        sequent_backend_area_contest(
            where: {election_event_id: {_eq: $electionEventId}, area_id: {_in: $areaIds}}
        ) {
            id
            area_id
            contest {
                id
                election_id
            }
        }
        sequent_backend_election(where: {election_event_id: {_eq: $electionEventId}}) {
            id
            external_id
        }
    }
`
