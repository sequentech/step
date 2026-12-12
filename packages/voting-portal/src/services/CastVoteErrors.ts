// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {CombinedGraphQLErrors} from "@apollo/client/errors"
import {
    EGraphQLErrorCode,
    EGraphQLInternalErrorMessage,
    IExtensionError,
    IGraphQLActionError,
} from "@sequentech/ui-core"
import {TFunction} from "i18next"
import {isApolloTransportError} from "./ApolloErrors"
import {CastBallotsErrorType} from "./VotingPortalError"

/** The GraphQL error code of a refused request, if any. */
const errorCodeOf = (error: unknown): string | undefined => {
    const castError = error as IGraphQLActionError
    const extensions = (
        CombinedGraphQLErrors.is(error)
            ? error.errors[0]?.extensions
            : castError?.graphQLErrors?.[0]?.extensions
    ) as IExtensionError | undefined
    return typeof extensions?.code === "string" ? extensions.code : undefined
}

/** v43: on an event that logs its ballots, the ballot box had no Tracking ID
 * for the ballot just now (no fresh log head, or its VRF key unreadable) and
 * stored nothing. Sending the same ballot again is safe: it is not a refusal
 * of the ballot. */
export const isTrackingUnavailable = (error: unknown): boolean =>
    errorCodeOf(error) === "tracking-unavailable"

// The review screen's text for a ballot the ballot box did not accept, whether
// it was being received or cast.
export const castVoteErrorMessage = (error: unknown, t: TFunction): string => {
    let castError = error as IGraphQLActionError
    let errorExtensions = (
        CombinedGraphQLErrors.is(error)
            ? error.errors[0]?.extensions
            : castError?.graphQLErrors?.[0]?.extensions
    ) as IExtensionError | undefined
    if (castError?.message?.includes("internal error")) {
        return t(`reviewScreen.error.${CastBallotsErrorType.INTERNAL_ERROR}`) // can happen if the backend panics
    } else if (errorExtensions?.code) {
        let errorCode = errorExtensions?.code
        // v43: the voter prepared as many ballots as the election allows. The
        // wire name is `too-many-received`; the Rust variant's name is read too.
        if (errorCode === "too-many-received" || errorCode === "TooManyReceived") {
            return t("reviewScreen.error.tooManyReceived")
        }
        if (errorCode === "tracking-unavailable") {
            return t("reviewScreen.error.trackingUnavailable")
        }
        console.log(castError.name, castError.message)
        let internalErrMessage = errorExtensions?.internal?.error?.message
        console.log(errorCode, internalErrMessage)
        if (
            errorCode === EGraphQLErrorCode.UNEXPECTED &&
            internalErrMessage === EGraphQLInternalErrorMessage.TIMEOUT_ERROR
        ) {
            return t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE_TIMEOUT}`)
        }
        return t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}_${errorCode}`)
    } else if (
        isApolloTransportError(error instanceof Error ? error : undefined) ||
        (error && typeof error === "object" && "networkError" in error && error.networkError)
    ) {
        return t(`reviewScreen.error.${CastBallotsErrorType.NETWORK_ERROR}`)
    }
    return t(`reviewScreen.error.${CastBallotsErrorType.CAST_VOTE}`) // Generic error
}
