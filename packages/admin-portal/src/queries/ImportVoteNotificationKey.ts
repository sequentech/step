// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const IMPORT_VOTE_NOTIFICATION_KEY = gql`
    mutation ImportVoteNotificationKey(
        $kid: String!
        $alg: String!
        $activeFrom: String!
        $privateKey: String!
    ) {
        import_vote_notification_key(
            kid: $kid
            alg: $alg
            active_from: $activeFrom
            private_key: $privateKey
        ) {
            kid
            alg
            active_from
            public_key
            public_key_sha256
        }
    }
`
