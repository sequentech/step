// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {useCallback, useRef, useState} from "react"
import {useMutation} from "@apollo/client"
import {
    CheckUploadedDocumentMutation,
    CheckUploadedDocumentMutationVariables,
    GetUploadUrlMutation,
    GetUploadUrlMutationVariables,
} from "@/gql/graphql"
import {CHECK_UPLOADED_DOCUMENT} from "@/queries/CheckUploadedDocument"
import {GET_UPLOAD_URL} from "@/queries/GetUploadUrl"
import {
    DocumentUploadError,
    DocumentUploadOptions,
    EUploadFailure,
    EUploadStage,
    uploadDocument,
} from "@/services/documentUpload"
import {IPermissions} from "@/types/keycloak"

const ROLE_CONTEXT = {headers: {"x-hasura-role": IPermissions.DOCUMENT_UPLOAD}}

export interface DocumentUploadState {
    stage?: EUploadStage
    failure?: EUploadFailure
}

/**
 * The only way the portal uploads files. `upload` gives the document id once
 * the server accepts the file, or `undefined`, and then `state` tells the user
 * why. A new upload replaces the one under way, which gives `undefined` too.
 */
export const useDocumentUpload = () => {
    const [getUploadUrl] = useMutation<GetUploadUrlMutation, GetUploadUrlMutationVariables>(
        GET_UPLOAD_URL,
        {context: ROLE_CONTEXT}
    )
    const [checkDocument] = useMutation<
        CheckUploadedDocumentMutation,
        CheckUploadedDocumentMutationVariables
    >(CHECK_UPLOADED_DOCUMENT, {context: ROLE_CONTEXT})
    const [state, setState] = useState<DocumentUploadState>({})
    const latestUpload = useRef(0)

    const reset = useCallback(() => {
        latestUpload.current++
        setState({})
    }, [])

    const upload = useCallback(
        async (file: File, options: DocumentUploadOptions): Promise<string | undefined> => {
            const current = ++latestUpload.current
            const update = (next: DocumentUploadState) => {
                if (current === latestUpload.current) {
                    setState(next)
                }
            }
            try {
                const documentId = await uploadDocument(
                    {
                        getUploadUrl: async (variables) =>
                            (await getUploadUrl({variables})).data?.get_upload_url,
                        checkDocument: async (document_id) =>
                            (await checkDocument({variables: {document_id}})).data
                                ?.check_uploaded_document,
                        putFile: async (url, body, mediaType) =>
                            (
                                await fetch(url, {
                                    method: "PUT",
                                    headers: {"Content-Type": mediaType},
                                    body,
                                })
                            ).ok,
                        wait: (milliseconds) =>
                            new Promise((resolve) => setTimeout(resolve, milliseconds)),
                    },
                    file,
                    options,
                    (stage) => update({stage})
                )
                update({})
                return current === latestUpload.current ? documentId : undefined
            } catch (error) {
                update({
                    failure:
                        error instanceof DocumentUploadError
                            ? error.failure
                            : EUploadFailure.FAILED,
                })
                return undefined
            }
        },
        [checkDocument, getUploadUrl]
    )

    return {upload, reset, state, isUploading: state.stage !== undefined}
}
