// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {gql} from "@apollo/client"

export const GET_IDP_AREA_MAPPINGS = gql`
    query GetIdpAreaMappings($electionEventId: String!) {
        get_idp_area_mappings(election_event_id: $electionEventId) {
            mappings {
                idp_alias
                mapper_id
                mapper_name
                sources
                separator
                storage
                key_count
                mapped_area_count
                unmapped_area_count
                unknown_area_count
                error
            }
        }
    }
`

export const MATCH_IDP_AREA_KEY = gql`
    query MatchIdpAreaKey(
        $electionEventId: String!
        $idpAlias: String!
        $mapperId: String!
        $key: String!
    ) {
        match_idp_area_key(
            election_event_id: $electionEventId
            idp_alias: $idpAlias
            mapper_id: $mapperId
            key: $key
        ) {
            area_id
            area_name
        }
    }
`

export const EXPORT_IDP_AREA_MAPPING = gql`
    mutation ExportIdpAreaMapping(
        $electionEventId: String!
        $idpAlias: String!
        $mapperId: String!
    ) {
        export_idp_area_mapping(
            election_event_id: $electionEventId
            idp_alias: $idpAlias
            mapper_id: $mapperId
        ) {
            document_id
        }
    }
`

export const IMPORT_IDP_AREA_MAPPING = gql`
    mutation ImportIdpAreaMapping(
        $electionEventId: String!
        $idpAlias: String!
        $mapperId: String!
        $documentId: String!
        $sha256: String
        $mode: IdpAreaMappingImportMode!
    ) {
        import_idp_area_mapping(
            election_event_id: $electionEventId
            idp_alias: $idpAlias
            mapper_id: $mapperId
            document_id: $documentId
            sha256: $sha256
            mode: $mode
        ) {
            applied
            key_count
            mapped_area_count
            unmapped_area_count
            error_count
            errors {
                line
                kind
                value
            }
        }
    }
`
