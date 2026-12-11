// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export enum EVoterviewTransportPolicy {
    HTTPS_ONLY = "https-only",
    ALLOW_PLAINTEXT = "allow-plaintext",
}

/** The stored connection. The server never returns its password. */
export interface VoterviewConnection {
    configured: boolean
    url?: string | null
    usr?: string | null
    transport_policy?: EVoterviewTransportPolicy | null
    saved_at?: string | null
}

export interface GetVoterviewConnectionQuery {
    get_voterview_connection: VoterviewConnection
}

export interface UpdateVoterviewConnectionMutation {
    update_voterview_connection: {
        updated: boolean
    }
}

export const GET_VOTERVIEW_CONNECTION = gql`
    query GetVoterviewConnection($election_event_id: String!) {
        get_voterview_connection(election_event_id: $election_event_id) {
            configured
            url
            usr
            transport_policy
            saved_at
        }
    }
`

export const UPDATE_VOTERVIEW_CONNECTION = gql`
    mutation UpdateVoterviewConnection(
        $election_event_id: String!
        $url: String!
        $usr: String!
        $psw: String!
        $transport_policy: String!
    ) {
        update_voterview_connection(
            election_event_id: $election_event_id
            url: $url
            usr: $usr
            psw: $psw
            transport_policy: $transport_policy
        ) {
            updated
        }
    }
`
