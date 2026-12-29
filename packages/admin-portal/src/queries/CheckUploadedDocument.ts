// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {gql} from "@apollo/client"

export const CHECK_UPLOADED_DOCUMENT = gql`
    mutation CheckUploadedDocument($document_id: String!) {
        check_uploaded_document(document_id: $document_id) {
            status
            refusal
        }
    }
`
