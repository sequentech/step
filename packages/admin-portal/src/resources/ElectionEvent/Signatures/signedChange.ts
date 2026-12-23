// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {SigningRequestStatus} from "@/lib/signing/types"
import {SigningErrorCode, type ISigningError} from "./signingSettings"

/**
 * What a refused apply of a settings-change request leaves for the next save
 * (sequentech/meta#15516).
 */
export enum SignedChangeRetry {
    /** Still waiting for its signatures: kept, and applied once signed. */
    AwaitSignatures = "await-signatures",
    /**
     * It can never apply: ended (expired, cancelled, failed), used, stale,
     * someone else's or gone. Dropped, so the next save starts a new one.
     */
    StartNew = "start-new",
    /** Nothing is known about the request (a lockdown, the network): kept. */
    Keep = "keep",
}

/** Classifies the refusal of an apply with a settings-change request. */
export function signedChangeRetry(refusal: ISigningError): SignedChangeRetry {
    switch (refusal.code) {
        case SigningErrorCode.RequestClosed:
            return refusal.closedStatus === SigningRequestStatus.Waiting
                ? SignedChangeRetry.AwaitSignatures
                : SignedChangeRetry.StartNew
        case SigningErrorCode.Conflict:
        case SigningErrorCode.NotFound:
        case SigningErrorCode.Forbidden:
            return SignedChangeRetry.StartNew
        default:
            return SignedChangeRetry.Keep
    }
}
