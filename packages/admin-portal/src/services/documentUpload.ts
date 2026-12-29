// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {
    CheckUploadedDocumentMutation,
    GetUploadUrlMutation,
    GetUploadUrlMutationVariables,
    UploadCheckStatus,
    UploadPurpose,
    UploadRefusal,
} from "@/gql/graphql"
import {hasGraphQLActionErrorCode} from "./graphqlActionError"

/** What the upload is doing, as shown to the user. */
export enum EUploadStage {
    UPLOADING = "uploading",
    CHECKING = "checking",
}

/** Why there is no document to use, by its translation under `documentUpload.error`. */
export enum EUploadFailure {
    FAILED = "failed",
    MALWARE = "malware",
    PROGRAM = "program",
    TOO_LARGE = "tooLarge",
    TOO_LARGE_TO_SCAN = "tooLargeToScan",
    UNAVAILABLE = "unavailable",
    WRONG_TYPE = "wrongType",
}

const REFUSALS: Record<UploadRefusal, EUploadFailure> = {
    [UploadRefusal.Malware]: EUploadFailure.MALWARE,
    [UploadRefusal.Program]: EUploadFailure.PROGRAM,
    [UploadRefusal.TooLarge]: EUploadFailure.TOO_LARGE,
    [UploadRefusal.TooLargeToScan]: EUploadFailure.TOO_LARGE_TO_SCAN,
    [UploadRefusal.WrongType]: EUploadFailure.WRONG_TYPE,
}

const TOO_LARGE_ERROR_CODE = "UploadTooLarge"
const DEFAULT_MEDIA_TYPE = "application/octet-stream"
const CHECK_INTERVAL_MS = 1000
/** The server waits some seconds in each check, so this is long enough for any scan. */
const MAX_CHECKS = 120

export class DocumentUploadError extends Error {
    constructor(readonly failure: EUploadFailure) {
        super(failure)
        // Without this `instanceof` is false once compiled to ES5, as the portal is.
        Object.setPrototypeOf(this, new.target.prototype)
    }
}

export interface DocumentUploadOptions {
    purpose: UploadPurpose
    isPublic: boolean
    electionEventId?: string
    name?: string
    mediaType?: string
}

export interface DocumentUploadBackend {
    getUploadUrl: (
        variables: GetUploadUrlMutationVariables
    ) => Promise<GetUploadUrlMutation["get_upload_url"]>
    checkDocument: (
        documentId: string
    ) => Promise<CheckUploadedDocumentMutation["check_uploaded_document"]>
    putFile: (url: string, file: File, mediaType: string) => Promise<boolean>
    wait: (milliseconds: number) => Promise<void>
}

const waitForCheck = async (backend: DocumentUploadBackend, documentId: string): Promise<void> => {
    for (let check = 0; check < MAX_CHECKS; check++) {
        const result = await backend.checkDocument(documentId)
        switch (result?.status) {
            case UploadCheckStatus.Accepted:
                return
            case UploadCheckStatus.Refused:
                throw new DocumentUploadError(
                    result.refusal ? REFUSALS[result.refusal] : EUploadFailure.WRONG_TYPE
                )
            case UploadCheckStatus.Checking:
                await backend.wait(CHECK_INTERVAL_MS)
                break
            case UploadCheckStatus.Unavailable:
                throw new DocumentUploadError(EUploadFailure.UNAVAILABLE)
            default:
                throw new DocumentUploadError(EUploadFailure.FAILED)
        }
    }
    throw new DocumentUploadError(EUploadFailure.UNAVAILABLE)
}

/**
 * Uploads a file and waits until the server accepts it. Only then there is a
 * document id: any other outcome throws a `DocumentUploadError`.
 */
export const uploadDocument = async (
    backend: DocumentUploadBackend,
    file: File,
    options: DocumentUploadOptions,
    onStage: (stage: EUploadStage) => void
): Promise<string> => {
    const mediaType = options.mediaType || file.type || DEFAULT_MEDIA_TYPE
    try {
        onStage(EUploadStage.UPLOADING)
        const upload = await backend.getUploadUrl({
            name: options.name ?? file.name,
            media_type: mediaType,
            size: file.size,
            is_public: options.isPublic,
            election_event_id: options.electionEventId,
            purpose: options.purpose,
        })
        if (!upload || !(await backend.putFile(upload.url, file, mediaType))) {
            throw new DocumentUploadError(EUploadFailure.FAILED)
        }
        onStage(EUploadStage.CHECKING)
        await waitForCheck(backend, upload.document_id)
        return upload.document_id
    } catch (error) {
        if (error instanceof DocumentUploadError) {
            throw error
        }
        throw new DocumentUploadError(
            hasGraphQLActionErrorCode(error, TOO_LARGE_ERROR_CODE)
                ? EUploadFailure.TOO_LARGE
                : EUploadFailure.FAILED
        )
    }
}
