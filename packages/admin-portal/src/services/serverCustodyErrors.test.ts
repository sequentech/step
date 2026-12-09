// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {EServerCustodyFailure, ServerCustodyError} from "./serverCustody"
import {ETrusteeKeysErrorCode, serverCustodyRequestError} from "./serverCustodyErrors"

describe("serverCustodyRequestError", () => {
    it("keeps a failure the portal already named", () => {
        const failure = new ServerCustodyError(EServerCustodyFailure.Cancelled)
        expect(serverCustodyRequestError(failure)).toBe(failure)
    })

    it.each([
        [ETrusteeKeysErrorCode.StepUpRequired, EServerCustodyFailure.StepUpRequired],
        [ETrusteeKeysErrorCode.WrongFile, EServerCustodyFailure.WrongFile],
        [ETrusteeKeysErrorCode.CustodyMismatch, EServerCustodyFailure.CustodyMismatch],
        [ETrusteeKeysErrorCode.SealedKeysPending, EServerCustodyFailure.SealedKeysPending],
    ])("names the platform's %s refusal", (code, reason) => {
        const error = serverCustodyRequestError({
            graphQLErrors: [{message: "Refused", extensions: {code}}],
        })
        expect(error).toBeInstanceOf(ServerCustodyError)
        expect(error).toMatchObject({reason})
    })

    it("finds the code in the answer Hasura could not parse", () => {
        expect(
            serverCustodyRequestError({
                graphQLErrors: [
                    {
                        message: "http exception when calling webhook",
                        extensions: {
                            code: "unexpected",
                            internal: {
                                response: {
                                    status: 400,
                                    body: JSON.stringify({
                                        message: "This file is not this trustee's",
                                        extensions: {code: ETrusteeKeysErrorCode.WrongFile},
                                    }),
                                },
                            },
                        },
                    },
                ],
            })
        ).toMatchObject({reason: EServerCustodyFailure.WrongFile})
    })

    it("keeps the platform's messages for any other refusal", () => {
        expect(
            serverCustodyRequestError({
                graphQLErrors: [
                    {message: "Invalid trustee action", extensions: {code: "InvalidTrusteeAction"}},
                    {message: "Ceremony finished"},
                ],
            })
        ).toMatchObject({
            reason: EServerCustodyFailure.Failed,
            detail: "Invalid trustee action; Ceremony finished",
        })
    })

    it.each([
        ["a network failure", new Error("Failed to fetch")],
        ["an answer without errors", {graphQLErrors: []}],
        ["nothing", null],
        ["an undefined error", undefined],
    ])("leaves %s as it is", (_, error) => {
        expect(serverCustodyRequestError(error)).toBe(error)
    })
})
