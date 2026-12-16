// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {hasGraphQLActionErrorCode} from "@/services/graphqlActionError"
import {EServerCustodyFailure, ServerCustodyError} from "@/services/serverCustody"

/** The codes the platform answers a trustee keys request with. */
export enum ETrusteeKeysErrorCode {
    StepUpRequired = "trustee-keys-step-up-required",
    WrongFile = "trustee-keys-wrong-file",
    CustodyMismatch = "trustee-keys-custody-mismatch",
    SealedKeysPending = "sealed-keys-pending",
}

const FAILURES: ReadonlyArray<[ETrusteeKeysErrorCode, EServerCustodyFailure]> = [
    [ETrusteeKeysErrorCode.StepUpRequired, EServerCustodyFailure.StepUpRequired],
    [ETrusteeKeysErrorCode.WrongFile, EServerCustodyFailure.WrongFile],
    [ETrusteeKeysErrorCode.CustodyMismatch, EServerCustodyFailure.CustodyMismatch],
    [ETrusteeKeysErrorCode.SealedKeysPending, EServerCustodyFailure.SealedKeysPending],
]

/** What a failed server custody request means for the member. A transport
 * failure stays as it is, so that the caller can tell it from a refusal. */
export function serverCustodyRequestError(error: unknown): unknown {
    if (error instanceof ServerCustodyError) return error
    const failure = FAILURES.find(([code]) => hasGraphQLActionErrorCode(error, code))
    if (failure) return new ServerCustodyError(failure[1])
    const graphQLErrors = (error as {graphQLErrors?: ReadonlyArray<{message?: string}>} | null)
        ?.graphQLErrors
    if (graphQLErrors?.length) {
        return new ServerCustodyError(
            EServerCustodyFailure.Failed,
            graphQLErrors.map(({message}) => message).join("; ")
        )
    }
    return error
}
