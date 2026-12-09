// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {SigningRequestStatus} from "@/lib/signing/types"
import {SignedChangeRetry, signedChangeRetry} from "./signedChange"
import {SigningErrorCode, signingError} from "./signingSettings"

/** An Apollo error as a Harvest refusal reaches the portal through Hasura. */
const refused = (extensions: Record<string, unknown>) => ({graphQLErrors: [{extensions}]})

const retryOf = (extensions: Record<string, unknown>) =>
    signedChangeRetry(signingError(refused(extensions)))

describe("signed settings-change retry", () => {
    it("reads a closed request's status", () => {
        expect(signingError(refused({code: "request-closed", status: "expired"}))).toEqual({
            code: SigningErrorCode.RequestClosed,
            check: null,
            closedStatus: "expired",
        })
    })

    it("keeps a request that is still waiting for its signatures", () => {
        expect(retryOf({code: "request-closed", status: SigningRequestStatus.Waiting})).toBe(
            SignedChangeRetry.AwaitSignatures
        )
    })

    it("drops a request that ended, so the next save starts a new one", () => {
        for (const status of [
            SigningRequestStatus.Expired,
            SigningRequestStatus.Cancelled,
            SigningRequestStatus.Failed,
        ]) {
            expect(retryOf({code: "request-closed", status})).toBe(SignedChangeRetry.StartNew)
        }
        // A closed request without a status is not taken as waiting.
        expect(retryOf({code: "request-closed"})).toBe(SignedChangeRetry.StartNew)
    })

    it("drops a used, stale, foreign or missing request", () => {
        // Replay, stale target or gate rule, a different change.
        expect(retryOf({code: "conflict"})).toBe(SignedChangeRetry.StartNew)
        // Another person's request, or too few signers under the gate's rule now.
        expect(retryOf({code: "forbidden"})).toBe(SignedChangeRetry.StartNew)
        expect(retryOf({code: "not-found"})).toBe(SignedChangeRetry.StartNew)
    })

    it("keeps the request when the refusal says nothing about it", () => {
        expect(retryOf({code: "locked-down"})).toBe(SignedChangeRetry.Keep)
        expect(retryOf({code: "invalid"})).toBe(SignedChangeRetry.Keep)
        expect(signedChangeRetry(signingError(new Error("network")))).toBe(SignedChangeRetry.Keep)
    })
})
