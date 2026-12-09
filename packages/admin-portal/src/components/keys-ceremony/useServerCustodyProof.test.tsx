/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {StrictMode, useEffect, useState} from "react"
import {act, renderHook, waitFor} from "@testing-library/react"
import {IPermissions} from "@/types/keycloak"
import {
    EServerCustodyFailure,
    EServerCustodyPhase,
    ETrusteeKeysUploadOrigin,
    SEALED_TRUSTEE_KEYS_FORMAT,
    SERVER_CUSTODY_TIMEOUT_MS,
} from "@/services/serverCustody"
import {saveTrusteeKeysUpload, TRUSTEE_KEYS_UPLOAD_KEY_PREFIX} from "@/services/trusteeKeysStepUp"
import {useServerCustodyProof} from "./useServerCustodyProof"

const mockRequest = jest.fn()
const mockFresh = jest.fn()
const mockSpend = jest.fn()
const mockReauth = jest.fn()

jest.mock("@apollo/client", () => ({
    gql: jest.fn(),
    useMutation: () => [mockRequest],
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {error?: string}) =>
            options?.error ? `${key}: ${options.error}` : key,
    }),
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        hasFreshTrusteeKeysStepUp: () => mockFresh(),
        spendTrusteeKeysStepUp: () => mockSpend(),
        reauthForTrusteeKeys: (redirectUri: string) => mockReauth(redirectUri),
    }),
}))

const keysScope = {election_event_id: "event", keys_ceremony_id: "ceremony"}
const savedKey = `${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}check:ceremony`
const custodyFile = JSON.stringify({keys_ceremony_id: "ceremony", trustee_name: "trustee1"})
const sealedFile = JSON.stringify({
    format: SEALED_TRUSTEE_KEYS_FORMAT,
    election_event_id: "event",
    keys_ceremony_id: "ceremony",
    trustee: "trustee1",
    sealed: "c2VhbGVk",
})
const reply = (request_server_custody: unknown) => ({data: {request_server_custody}})
const ready = reply({status: "READY", custody_proof_json: "signed proof"})

const render = (scope: typeof keysScope | {election_event_id: string} = keysScope) =>
    renderHook(({current}) => useServerCustodyProof(current), {initialProps: {current: scope}})

const settle = async (upload: () => Promise<string>): Promise<unknown> => {
    let outcome: unknown
    await act(async () => {
        outcome = await upload().catch((error: unknown) => error)
    })
    return outcome
}

beforeEach(() => {
    window.sessionStorage.clear()
    mockRequest.mockReset()
    mockFresh.mockReset().mockReturnValue(false)
    mockSpend.mockReset().mockReturnValue(true)
    mockReauth.mockReset().mockResolvedValue(undefined)
})

describe("useServerCustodyProof", () => {
    it("asks the trustee's server for a proof as the trustee ceremony role", async () => {
        let answer: (value: unknown) => void = () => undefined
        mockRequest.mockReturnValue(new Promise((resolve) => (answer = resolve)))
        const {result} = render()
        let upload!: Promise<string>
        act(() => {
            upload = result.current.resolve(custodyFile)
        })
        expect(result.current.phase).toBe(EServerCustodyPhase.Waiting)
        answer(ready)
        expect(await settle(() => upload)).toBe("signed proof")
        expect(result.current.phase).toBe(EServerCustodyPhase.Idle)
        expect(mockRequest).toHaveBeenCalledWith({
            variables: {
                object: {
                    ...keysScope,
                    custody_request_json: custodyFile,
                    retry_policy: "RETRY_FAILED",
                },
            },
            context: {
                headers: {"x-hasura-role": IPermissions.TRUSTEE_CEREMONY},
                fetchOptions: {signal: expect.any(AbortSignal)},
            },
        })
    })

    it.each([
        [
            "a refusal Hasura forwards",
            () =>
                mockRequest.mockRejectedValue({
                    graphQLErrors: [
                        {message: "Refused", extensions: {code: "trustee-keys-wrong-file"}},
                    ],
                }),
            EServerCustodyFailure.WrongFile,
            "keysGeneration.serverCustody.wrongFile",
        ],
        [
            "a refusal in the answer",
            () =>
                mockRequest.mockResolvedValue({
                    errors: [
                        {message: "Refused", extensions: {code: "trustee-keys-custody-mismatch"}},
                    ],
                }),
            EServerCustodyFailure.CustodyMismatch,
            "keysGeneration.serverCustody.custodyMismatch",
        ],
        [
            "any other refusal",
            () => mockRequest.mockResolvedValue({errors: [{message: "Invalid trustee action"}]}),
            EServerCustodyFailure.Failed,
            "keysGeneration.serverCustody.failed: Invalid trustee action",
        ],
        [
            "a runner's failure",
            () => mockRequest.mockResolvedValue(reply({status: "FAILED", code: "FILE_DAMAGED"})),
            EServerCustodyFailure.FileDamaged,
            "keysGeneration.serverCustody.fileDamaged",
        ],
        [
            "an answer without a reply",
            () => mockRequest.mockResolvedValue({data: null}),
            EServerCustodyFailure.InvalidReply,
            "keysGeneration.serverCustody.invalidReply",
        ],
        [
            "a network failure",
            () => mockRequest.mockRejectedValue(new Error("Failed to fetch")),
            EServerCustodyFailure.Unavailable,
            "keysGeneration.serverCustody.unavailable",
        ],
    ])("explains %s to the member", async (_, answer, reason, message) => {
        answer()
        mockFresh.mockReturnValue(true)
        const {result} = render()
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({reason, message})
        expect(result.current.phase).toBe(EServerCustodyPhase.Idle)
    })

    it("keeps a sealed upload and sends the member to sign in again", async () => {
        const {result} = render()
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({reason: EServerCustodyFailure.StepUpRedirect})
        expect(mockReauth).toHaveBeenCalledWith("http://localhost/?tabId=keys")
        expect(mockRequest).not.toHaveBeenCalled()
        expect(JSON.parse(window.sessionStorage.getItem(savedKey) ?? "null")).toMatchObject({
            election_event_id: "event",
            target_id: "ceremony",
            text: sealedFile,
        })
        expect(result.current.phase).toBe(EServerCustodyPhase.SigningIn)
    })

    it("gives the saved upload back once, after the sign-in", async () => {
        saveTrusteeKeysUpload(window.sessionStorage, keysScope, sealedFile, Date.now())
        const {result} = render()
        await waitFor(() => expect(result.current.savedUpload).toBe(sealedFile))
        expect(window.sessionStorage.getItem(savedKey)).toBeNull()
        expect(render().result.current.savedUpload).toBeNull()
    })

    it("opens the resumed upload with the fresh step-up", async () => {
        saveTrusteeKeysUpload(window.sessionStorage, keysScope, sealedFile, Date.now())
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(ready)
        const {result} = render()
        await waitFor(() => expect(result.current.savedUpload).toBe(sealedFile))
        expect(
            await settle(() => result.current.resolve(sealedFile, ETrusteeKeysUploadOrigin.Resumed))
        ).toBe("signed proof")
        expect(result.current.savedUpload).toBeNull()
        expect(mockRequest.mock.calls[0][0].variables.object).toEqual({
            ...keysScope,
            sealed_trustee_keys_json: sealedFile,
            retry_policy: "RETRY_FAILED",
        })
        expect(mockSpend).toHaveBeenCalledTimes(1)
    })

    it("resumes the saved upload once while StrictMode runs the effects twice", async () => {
        saveTrusteeKeysUpload(window.sessionStorage, keysScope, sealedFile, Date.now())
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(ready)
        const {result} = renderHook(
            () => {
                const {savedUpload, resolve} = useServerCustodyProof(keysScope)
                const [outcome, setOutcome] = useState<unknown>(null)
                useEffect(() => {
                    if (!savedUpload) return
                    resolve(savedUpload, ETrusteeKeysUploadOrigin.Resumed).then(
                        setOutcome,
                        setOutcome
                    )
                }, [savedUpload])
                return outcome
            },
            {wrapper: StrictMode}
        )
        await waitFor(() => expect(result.current).toBe("signed proof"))
        expect(mockRequest).toHaveBeenCalledTimes(1)
        expect(mockSpend).toHaveBeenCalledTimes(1)
    })

    it("spends the step-up on a sealed upload and not on a custody file", async () => {
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(ready)
        const {result} = render()
        expect(await settle(() => result.current.resolve(custodyFile))).toBe("signed proof")
        expect(mockSpend).not.toHaveBeenCalled()
        expect(await settle(() => result.current.resolve(sealedFile))).toBe("signed proof")
        expect(mockSpend).toHaveBeenCalledTimes(1)
    })

    it("sends the next sealed upload to sign in again once one used the step-up", async () => {
        let spent = false
        mockFresh.mockImplementation(() => !spent)
        mockSpend.mockImplementation(() => {
            spent = true
            return true
        })
        mockRequest.mockResolvedValue(ready)
        const {result} = render()
        expect(await settle(() => result.current.resolve(sealedFile))).toBe("signed proof")
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({reason: EServerCustodyFailure.StepUpRedirect})
        expect(mockReauth).toHaveBeenCalledWith("http://localhost/?tabId=keys")
        expect(mockRequest).toHaveBeenCalledTimes(1)
    })

    it("asks the member rather than leaving again when a resumed upload lacks the step-up", async () => {
        const {result} = render()
        const error = await settle(() =>
            result.current.resolve(sealedFile, ETrusteeKeysUploadOrigin.Resumed)
        )
        expect(error).toMatchObject({
            reason: EServerCustodyFailure.StepUpRequired,
            message: "keysGeneration.serverCustody.stepUpRequired",
        })
        expect(mockReauth).not.toHaveBeenCalled()
        expect(window.sessionStorage.length).toBe(0)
    })

    it("drops the saved upload when the sign-in cannot start", async () => {
        mockReauth.mockRejectedValue(new Error("No authenticated same-origin return"))
        const {result} = render()
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
        expect(window.sessionStorage.getItem(savedKey)).toBeNull()
        expect(result.current.phase).toBe(EServerCustodyPhase.Idle)
    })

    it("does not leave for a sign-in it could not come back from", async () => {
        const {result} = render({election_event_id: "event"})
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
        expect(mockReauth).not.toHaveBeenCalled()
    })

    it("signs in again for the last upload when the runner asks for it", async () => {
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(reply({status: "FAILED", code: "SIGN_IN_AGAIN"}))
        const {result} = render()
        const error = await settle(() => result.current.resolve(sealedFile))
        expect(error).toMatchObject({
            reason: EServerCustodyFailure.SignInAgain,
            message: "keysGeneration.serverCustody.signInAgain",
        })
        await act(() => result.current.signInAgain())
        expect(mockReauth).toHaveBeenCalledWith("http://localhost/?tabId=keys")
        expect(window.sessionStorage.getItem(savedKey)).not.toBeNull()
        expect(result.current.phase).toBe(EServerCustodyPhase.SigningIn)
    })

    it("cannot sign in again before an upload, or when the sign-in fails", async () => {
        const {result} = render()
        await expect(result.current.signInAgain()).rejects.toMatchObject({
            reason: EServerCustodyFailure.StepUpRequired,
        })
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(reply({status: "FAILED", code: "SIGN_IN_AGAIN"}))
        await settle(() => result.current.resolve(sealedFile))
        mockReauth.mockRejectedValue(new Error("offline"))
        let error: unknown
        await act(async () => {
            error = await result.current.signInAgain().catch((failure: unknown) => failure)
        })
        expect(error).toMatchObject({
            reason: EServerCustodyFailure.StepUpRequired,
            message: "keysGeneration.serverCustody.stepUpRequired",
        })
    })

    it("cancels the upload when the screen closes", async () => {
        mockRequest.mockReturnValue(new Promise(() => undefined))
        const {result, unmount} = render()
        let upload!: Promise<string>
        act(() => {
            upload = result.current.resolve(custodyFile)
        })
        unmount()
        await expect(upload).rejects.toMatchObject({
            reason: EServerCustodyFailure.Cancelled,
            message: "keysGeneration.serverCustody.cancelled",
        })
        expect(mockRequest.mock.calls[0][0].context.fetchOptions.signal.aborted).toBe(true)
    })

    it("refuses an upload started for a ceremony the screen left", async () => {
        const {result, rerender} = render()
        const stale = result.current.resolve
        rerender({current: {...keysScope, keys_ceremony_id: "other"}})
        expect(await settle(() => stale(custodyFile))).toMatchObject({
            reason: EServerCustodyFailure.Cancelled,
        })
        expect(mockRequest).not.toHaveBeenCalled()
    })

    it("keeps a ceremony's saved upload for that ceremony only", async () => {
        saveTrusteeKeysUpload(window.sessionStorage, keysScope, sealedFile, Date.now())
        const {result, rerender} = render()
        await waitFor(() => expect(result.current.savedUpload).toBe(sealedFile))
        rerender({current: {...keysScope, keys_ceremony_id: "other"}})
        expect(result.current.savedUpload).toBeNull()
    })

    it("signs in again only for an upload made for the ceremony on screen", async () => {
        mockFresh.mockReturnValue(true)
        mockRequest.mockResolvedValue(reply({status: "FAILED", code: "SIGN_IN_AGAIN"}))
        const {result, rerender} = render()
        await settle(() => result.current.resolve(sealedFile))
        rerender({current: {...keysScope, keys_ceremony_id: "other"}})
        let error: unknown
        await act(async () => {
            error = await result.current.signInAgain().catch((failure: unknown) => failure)
        })
        expect(error).toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
        expect(mockReauth).not.toHaveBeenCalled()
        expect(window.sessionStorage.length).toBe(0)
    })

    it("keeps the saved upload when it refuses an upload for a ceremony the screen left", async () => {
        const otherScope = {...keysScope, keys_ceremony_id: "other"}
        const {result, rerender} = render()
        const stale = result.current.resolve
        saveTrusteeKeysUpload(window.sessionStorage, otherScope, sealedFile, Date.now())
        rerender({current: otherScope})
        await waitFor(() => expect(result.current.savedUpload).toBe(sealedFile))
        expect(await settle(() => stale(custodyFile))).toMatchObject({
            reason: EServerCustodyFailure.Cancelled,
        })
        expect(result.current.savedUpload).toBe(sealedFile)
    })

    it("lets a new upload replace one still waiting", async () => {
        let answer: (value: unknown) => void = () => undefined
        mockRequest
            .mockReturnValueOnce(new Promise(() => undefined))
            .mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
        const {result} = render()
        let first!: Promise<string>
        let second!: Promise<string>
        act(() => {
            first = result.current.resolve(custodyFile)
        })
        act(() => {
            second = result.current.resolve(custodyFile)
        })
        expect(await settle(() => first)).toMatchObject({reason: EServerCustodyFailure.Cancelled})
        expect(result.current.phase).toBe(EServerCustodyPhase.Waiting)
        answer(ready)
        expect(await settle(() => second)).toBe("signed proof")
        expect(result.current.phase).toBe(EServerCustodyPhase.Idle)
    })

    it("gives up on a server that does not answer in time", async () => {
        jest.useFakeTimers()
        try {
            mockRequest.mockReturnValue(new Promise(() => undefined))
            const {result} = render()
            let upload!: Promise<string>
            act(() => {
                upload = result.current.resolve(custodyFile)
            })
            const outcome = upload.catch((error: unknown) => error)
            await act(() => jest.advanceTimersByTimeAsync(SERVER_CUSTODY_TIMEOUT_MS))
            expect(await outcome).toMatchObject({
                reason: EServerCustodyFailure.Unavailable,
                message: "keysGeneration.serverCustody.unavailable",
            })
        } finally {
            jest.useRealTimers()
        }
    })
})
