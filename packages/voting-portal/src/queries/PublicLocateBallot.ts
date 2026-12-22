// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql, TypedDocumentNode} from "@apollo/client"
import {PublicLocateBallotQuery, PublicLocateBallotQueryVariables} from "../gql/graphql"

/**
 * Hasura's action for the public check. It is sent without a token, so Hasura
 * runs it as its unauthorized role.
 */
export const PUBLIC_LOCATE_BALLOT: TypedDocumentNode<
    PublicLocateBallotQuery,
    PublicLocateBallotQueryVariables
> = gql`
    query PublicLocateBallot(
        $tenant_id: String!
        $election_event_id: String!
        $election_id: String!
        $ballot_id: String!
    ) {
        public_locate_ballot(
            tenant_id: $tenant_id
            election_event_id: $election_event_id
            election_id: $election_id
            ballot_id: $ballot_id
        ) {
            status
        }
    }
`
