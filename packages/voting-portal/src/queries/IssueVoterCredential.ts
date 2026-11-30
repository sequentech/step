// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const ISSUE_VOTER_CREDENTIAL = gql`
    mutation IssueVoterCredential($electionId: uuid!, $voterSigningPk: String!) {
        issue_voter_credential(election_id: $electionId, voter_signing_pk: $voterSigningPk) {
            voter_credential
        }
    }
`
