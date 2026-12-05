// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const GET_UPLOAD_URL = gql`
    mutation GetUploadUrl(
        $name: String!
        $media_type: String!
        $size: Int!
        $is_public: Boolean! = true
        $election_event_id: String
        $configuration_package: Boolean
    ) {
        get_upload_url(
            name: $name
            media_type: $media_type
            size: $size
            is_public: $is_public
            election_event_id: $election_event_id
            configuration_package: $configuration_package
        ) {
            url
            document_id
        }
    }
`

// Separate selection: ordinary uploads still work against older metadata
// and don't request an ephemeral recipient.
export const GET_V2_CONFIGURATION_PACKAGE_UPLOAD_URL = gql`
    mutation GetV2ConfigurationPackageUploadUrl($name: String!, $size: Int!) {
        get_upload_url(
            name: $name
            media_type: "application/ezip"
            size: $size
            is_public: false
            configuration_package: true
            configuration_package_v2: true
        ) {
            url
            document_id
            unwrap_recipient {
                kty
                crv
                kid
                x
                y
            }
        }
    }
`
