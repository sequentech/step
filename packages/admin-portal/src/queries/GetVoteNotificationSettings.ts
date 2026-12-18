// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const GET_VOTE_NOTIFICATION_SETTINGS = gql`
    query GetVoteNotificationSettings {
        vote_notification_settings {
            settings
            keys {
                kid
                alg
                active_from
                public_key
                public_key_sha256
            }
        }
    }
`
