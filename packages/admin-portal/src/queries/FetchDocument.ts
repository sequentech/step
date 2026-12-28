// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

// Each request for a link is recorded in the electoral log and a link expires,
// so the link of an earlier download is never reused.
export const FETCH_DOCUMENT_OPTIONS = {
    fetchPolicy: "network-only",
    nextFetchPolicy: "cache-first",
} as const

export const FETCH_DOCUMENT = gql`
    query FetchDocument($electionEventId: String, $documentId: String!) {
        fetchDocument(election_event_id: $electionEventId, document_id: $documentId) {
            url
        }
    }
`
