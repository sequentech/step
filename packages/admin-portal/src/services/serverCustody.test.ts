// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from "node:fs"
import {resolve} from "node:path"
import {runInNewContext} from "node:vm"
import ts from "typescript"
import {
    custodyFileKind,
    ECustodyFileKind,
    EServerCustodyFailure,
    ETrusteeActionFailure,
    ETrusteeKeysUploadOrigin,
    failedReplyError,
    isSilentFailure,
    offersStepUp,
    parseSealedTrusteeKeys,
    resolveCustodyFile,
    SEALED_TRUSTEE_KEYS_FORMAT,
    ServerCustodyError,
    serverCustodyFailureMessage,
} from "./serverCustody"
import {sealedTrusteeKeysFilename} from "./trusteeFilename"

const file = JSON.stringify({
    tenant_id: "tenant",
    election_event_id: "event",
    keys_ceremony_id: "keys",
    tally_session_id: null,
    trustee_name: "alice",
    signing_public_key: "signing",
    share_encryption_public_key: "encryption",
})
const scope = {election_event_id: "event", tally_session_id: "current-tally"}
const sealedKeys = {
    format: SEALED_TRUSTEE_KEYS_FORMAT,
    tenant_id: "tenant",
    election_event_id: "event",
    trustee: "alice",
    keys_ceremony_id: "keys",
    key_id: "trustee-alice",
    key_version: 1,
    sealed_at: "2026-11-29T00:00:00Z",
    sealed: "c2VhbGVk",
}
const sealedFile = JSON.stringify(sealedKeys)
const keysScope = {election_event_id: "event", keys_ceremony_id: "keys"}
const noPause = async () => undefined

const stepUp = (origin: ETrusteeKeysUploadOrigin, fresh: boolean) => ({
    origin,
    isFresh: jest.fn(() => fresh),
    spend: jest.fn(() => true),
    start: jest.fn(async (_text: string) => undefined),
})

test("uploading the saved ceremony file waits for a fresh server proof for this tally", async () => {
    const request = jest
        .fn()
        .mockResolvedValueOnce({status: "PENDING"})
        .mockResolvedValueOnce({status: "READY", custody_proof_json: "signed proof"})
    expect(await resolveCustodyFile(file, scope, request, async () => undefined)).toBe(
        "signed proof"
    )
    expect(request.mock.calls[0][0]).toEqual({
        ...scope,
        custody_request_json: file,
        retry_policy: "RETRY_FAILED",
    })
    expect(request.mock.calls[1][0]).toEqual({
        ...scope,
        custody_request_json: file,
        retry_policy: "KEEP",
    })
})

test("existing offline custody proofs go directly to the signing flow", async () => {
    const proof = JSON.stringify({request: JSON.parse(file), signature: "signature"})
    const request = jest.fn()
    expect(await resolveCustodyFile(proof, scope, request)).toBe(proof)
    expect(request).not.toHaveBeenCalled()
})

test("server failures and incomplete ready replies cannot confirm custody", async () => {
    for (const reply of [{status: "FAILED", detail: "Keys do not match"}, {status: "READY"}]) {
        const request = jest.fn().mockResolvedValue(reply)
        await expect(resolveCustodyFile(file, scope, request)).rejects.toThrow()
    }
})

test("an offline server leaves a pending request and asks the user to retry", async () => {
    const request = jest.fn().mockResolvedValue({status: "PENDING"})
    await expect(
        resolveCustodyFile(file, scope, request, async () => undefined, 2)
    ).rejects.toThrow("server")
    expect(request).toHaveBeenCalledTimes(2)
})

test("cancelling an upload prevents a stale proof from being submitted", async () => {
    const controller = new AbortController()
    const request = jest.fn().mockImplementation(async () => {
        controller.abort()
        return {status: "READY", custody_proof_json: "stale proof"}
    })
    await expect(
        resolveCustodyFile(file, scope, request, async () => undefined, 2, controller.signal)
    ).rejects.toMatchObject({reason: "cancelled"})
    request.mockClear()
    await expect(
        resolveCustodyFile(file, scope, request, async () => undefined, 2, controller.signal)
    ).rejects.toMatchObject({reason: "cancelled"})
    expect(request).not.toHaveBeenCalled()
})

test("a cancelled upload cannot submit an offline proof either", async () => {
    const controller = new AbortController()
    controller.abort()
    const request = jest.fn()
    await expect(
        resolveCustodyFile("offline proof", scope, request, undefined, undefined, controller.signal)
    ).rejects.toMatchObject({reason: "cancelled"})
    expect(request).not.toHaveBeenCalled()
})

test("cancelling a stalled server request finishes without waiting for the network", async () => {
    const controller = new AbortController()
    const request = jest.fn(() => new Promise<never>(() => undefined))
    const result = resolveCustodyFile(file, scope, request, undefined, undefined, controller.signal)
    controller.abort()
    await expect(result).rejects.toMatchObject({reason: "cancelled"})
})

test("a deadline abort reports an unavailable server", async () => {
    const controller = new AbortController()
    const request = jest.fn(() => new Promise<never>(() => undefined))
    const result = resolveCustodyFile(file, scope, request, undefined, undefined, controller.signal)
    controller.abort(new ServerCustodyError(EServerCustodyFailure.Unavailable))
    await expect(result).rejects.toMatchObject({reason: "unavailable"})
})

test("sealed keys with a fresh step-up are opened by the platform", async () => {
    const request = jest
        .fn()
        .mockResolvedValue({status: "READY", custody_proof_json: "opened keys proof"})
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    expect(
        await resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).toBe("opened keys proof")
    expect(request).toHaveBeenCalledWith({
        ...keysScope,
        sealed_trustee_keys_json: sealedFile,
        retry_policy: "RETRY_FAILED",
    })
    expect(member.start).not.toHaveBeenCalled()
})

test("sealed keys without a fresh step-up send the member to sign in with the file kept", async () => {
    const request = jest.fn()
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, false)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.StepUpRedirect})
    expect(member.start).toHaveBeenCalledWith(sealedFile)
    expect(member.spend).not.toHaveBeenCalled()
    expect(request).not.toHaveBeenCalled()
})

test("an upload resumed after a sign-in asks the member instead of leaving again", async () => {
    const request = jest.fn()
    const resumed = stepUp(ETrusteeKeysUploadOrigin.Resumed, false)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, resumed)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
    expect(resumed.start).not.toHaveBeenCalled()
    expect(resumed.spend).not.toHaveBeenCalled()
    expect(request).not.toHaveBeenCalled()
})

test("an upload resumed after the new sign-in is opened with it", async () => {
    const request = jest
        .fn()
        .mockResolvedValue({status: "READY", custody_proof_json: "opened keys proof"})
    const resumed = stepUp(ETrusteeKeysUploadOrigin.Resumed, true)
    expect(
        await resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, resumed)
    ).toBe("opened keys proof")
    expect(resumed.spend).toHaveBeenCalledTimes(1)
    expect(resumed.start).not.toHaveBeenCalled()
})

test("a sealed upload spends its step-up once, just before its first request", async () => {
    const request = jest
        .fn()
        .mockResolvedValueOnce({status: "PENDING"})
        .mockResolvedValueOnce({status: "READY", custody_proof_json: "opened keys proof"})
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    expect(
        await resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).toBe("opened keys proof")
    expect(request).toHaveBeenCalledTimes(2)
    expect(member.spend).toHaveBeenCalledTimes(1)
    expect(member.spend.mock.invocationCallOrder[0]).toBeLessThan(
        request.mock.invocationCallOrder[0]
    )
})

test("a sealed upload is not sent when its step-up cannot be marked as used", async () => {
    const request = jest.fn()
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    member.spend.mockReturnValue(false)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
    expect(member.start).not.toHaveBeenCalled()
    expect(request).not.toHaveBeenCalled()
})

test("a custody file leaves the step-up for the next sealed upload", async () => {
    const request = jest.fn().mockResolvedValue({status: "READY", custody_proof_json: "proof"})
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    expect(await resolveCustodyFile(file, scope, request, noPause, 2, undefined, member)).toBe(
        "proof"
    )
    expect(member.spend).not.toHaveBeenCalled()
})

test("a sealed upload cancelled before its request spends nothing", async () => {
    const controller = new AbortController()
    controller.abort()
    const request = jest.fn()
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, controller.signal, member)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.Cancelled})
    expect(member.spend).not.toHaveBeenCalled()
    expect(request).not.toHaveBeenCalled()
})

test("sealed keys cannot be opened where the portal offers no sign-in", async () => {
    const request = jest.fn()
    await expect(resolveCustodyFile(sealedFile, keysScope, request, noPause)).rejects.toMatchObject(
        {reason: EServerCustodyFailure.StepUpRequired}
    )
    expect(request).not.toHaveBeenCalled()
})

test("the platform refusing the step-up sends the member to sign in once", async () => {
    const refused = new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
    const request = jest.fn().mockRejectedValue(refused)
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.StepUpRedirect})
    expect(member.start).toHaveBeenCalledWith(sealedFile)
    expect(member.spend).toHaveBeenCalledTimes(1)

    const resumed = stepUp(ETrusteeKeysUploadOrigin.Resumed, true)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, resumed)
    ).rejects.toMatchObject({reason: EServerCustodyFailure.StepUpRequired})
    expect(resumed.start).not.toHaveBeenCalled()
})

test("other refusals of sealed keys reach the member unchanged", async () => {
    const refused = new ServerCustodyError(EServerCustodyFailure.WrongFile)
    const request = jest.fn().mockRejectedValue(refused)
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).rejects.toBe(refused)
    expect(member.start).not.toHaveBeenCalled()
})

test("a custody file refused for a step-up does not start one", async () => {
    const refused = new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
    const request = jest.fn().mockRejectedValue(refused)
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, false)
    await expect(
        resolveCustodyFile(file, scope, request, noPause, 2, undefined, member)
    ).rejects.toBe(refused)
    expect(member.isFresh).not.toHaveBeenCalled()
    expect(member.start).not.toHaveBeenCalled()
    expect(request.mock.calls[0][0]).toMatchObject({custody_request_json: file})
})

test("a transport failure during a cancellable upload is reported as it is", async () => {
    const offline = new Error("Failed to fetch")
    const request = jest.fn().mockRejectedValue(offline)
    await expect(
        resolveCustodyFile(file, scope, request, noPause, 2, new AbortController().signal)
    ).rejects.toBe(offline)
})

test("a reply in a status this portal does not know cannot confirm custody", async () => {
    const request = jest.fn().mockResolvedValue({status: "QUEUED"})
    await expect(resolveCustodyFile(file, scope, request, noPause)).rejects.toMatchObject({
        reason: EServerCustodyFailure.InvalidReply,
    })
})

test("a pending server is asked again after two seconds", async () => {
    jest.useFakeTimers()
    try {
        const request = jest
            .fn()
            .mockResolvedValueOnce({status: "PENDING"})
            .mockResolvedValueOnce({status: "READY", custody_proof_json: "signed proof"})
        const result = resolveCustodyFile(file, scope, request)
        await jest.advanceTimersByTimeAsync(1999)
        expect(request).toHaveBeenCalledTimes(1)
        await jest.advanceTimersByTimeAsync(1)
        await expect(result).resolves.toBe("signed proof")
        expect(request).toHaveBeenCalledTimes(2)
    } finally {
        jest.useRealTimers()
    }
})

test.each([
    [ETrusteeActionFailure.SignInAgain, EServerCustodyFailure.SignInAgain],
    [ETrusteeActionFailure.FileRefused, EServerCustodyFailure.FileRefused],
    [ETrusteeActionFailure.FileDamaged, EServerCustodyFailure.FileDamaged],
    [ETrusteeActionFailure.KeysNotHeld, EServerCustodyFailure.KeysNotHeld],
    [ETrusteeActionFailure.HsmUnavailable, EServerCustodyFailure.HsmUnavailable],
])("a runner's %s failure tells the member what to do next", async (code, reason) => {
    const request = jest.fn().mockResolvedValue({status: "FAILED", code, detail: "detail"})
    const member = stepUp(ETrusteeKeysUploadOrigin.Member, true)
    await expect(
        resolveCustodyFile(sealedFile, keysScope, request, noPause, 2, undefined, member)
    ).rejects.toMatchObject({reason, detail: "detail"})
})

test("a failure code from a newer runner keeps the server's detail", () => {
    expect(
        failedReplyError({status: "FAILED", code: "KEYS_ROTATED", detail: "Keys were rotated"})
    ).toMatchObject({reason: EServerCustodyFailure.Failed, detail: "Keys were rotated"})
    expect(failedReplyError({status: "FAILED"})).toMatchObject({
        reason: EServerCustodyFailure.Failed,
        detail: undefined,
    })
})

test.each([
    [EServerCustodyFailure.StepUpRequired, true],
    [EServerCustodyFailure.SignInAgain, true],
    [EServerCustodyFailure.WrongFile, false],
    [EServerCustodyFailure.StepUpRedirect, false],
    [null, false],
    [undefined, false],
])("signing in again is offered for %s: %s", (reason, offered) => {
    expect(offersStepUp(reason)).toBe(offered)
})

test.each([
    ["a cancelled upload", new ServerCustodyError(EServerCustodyFailure.Cancelled), true],
    ["the sign-in redirect", new ServerCustodyError(EServerCustodyFailure.StepUpRedirect), true],
    ["a refused step-up", new ServerCustodyError(EServerCustodyFailure.StepUpRequired), false],
    ["another error", new Error("cancelled"), false],
    ["no error", undefined, false],
])("%s stays silent: %s", (_, error, silent) => {
    expect(isSilentFailure(error)).toBe(silent)
})

test("a sealed keys file is read with its trustee and keys ceremony", () => {
    expect(parseSealedTrusteeKeys(sealedFile)).toEqual(sealedKeys)
})

test.each([
    ["a custody request file", file],
    ["another format", JSON.stringify({...sealedKeys, format: "sequent-trustee-keys-v0"})],
    ["JSON null", "null"],
    ["text that is not JSON", "-----BEGIN"],
])("%s is not a sealed keys file", (_, text) => {
    expect(parseSealedTrusteeKeys(text)).toBeNull()
})

test.each([
    [
        "sealed keys, which also name their keys ceremony",
        sealedFile,
        ECustodyFileKind.SealedTrusteeKeys,
    ],
    ["a custody request", file, ECustodyFileKind.CustodyRequest],
    [
        "a signed proof",
        JSON.stringify({request: "request", signature: "s"}),
        ECustodyFileKind.Proof,
    ],
    ["JSON that is not an object", "7", ECustodyFileKind.Proof],
    ["JSON null", "null", ECustodyFileKind.Proof],
    ["text that is not JSON", "offline proof", ECustodyFileKind.Proof],
])("%s is recognized", (_, text, kind) => {
    expect(custodyFileKind(text)).toBe(kind)
})

// The production portal emits ES5; native Error subclasses must retain their
// identity there so UI error handling and deadline reasons work after bundling.
test("production ES5 errors retain their class and unavailable deadline reason", async () => {
    const source = readFileSync(resolve(__dirname, "serverCustody.ts"), "utf8")
    const compiled = ts.transpileModule(source, {
        compilerOptions: {target: ts.ScriptTarget.ES5, module: ts.ModuleKind.CommonJS},
    })
    const exports = {} as {
        ServerCustodyError: typeof ServerCustodyError
        resolveCustodyFile: typeof resolveCustodyFile
    }
    runInNewContext(compiled.outputText, {exports, Error})
    const error = new exports.ServerCustodyError(EServerCustodyFailure.Unavailable)
    expect(error).toBeInstanceOf(exports.ServerCustodyError)
    const controller = new AbortController()
    controller.abort(error)
    await expect(
        exports.resolveCustodyFile(file, scope, jest.fn(), undefined, undefined, controller.signal)
    ).rejects.toMatchObject({reason: "unavailable"})
})

it("names the expected custody file when the server refuses a wrong file", () => {
    const t = (key: string, options?: Record<string, unknown>) =>
        `${key} ${String(options?.filename)}`
    const expected = sealedTrusteeKeysFilename("trustee1", "kc-123")
    expect(
        serverCustodyFailureMessage(
            new ServerCustodyError(EServerCustodyFailure.WrongFile),
            t,
            expected
        )
    ).toBe("keysGeneration.serverCustody.wrongFile trustee1-custody-kc-123.json")
    const other = new ServerCustodyError(EServerCustodyFailure.Unavailable)
    other.message = "unavailable"
    expect(serverCustodyFailureMessage(other, t, expected)).toBe("unavailable")
})

it("asks for the expected custody file in every locale", () => {
    for (const locale of ["cat", "en", "es", "eu", "fr", "gl", "nl", "tl"]) {
        const text = readFileSync(resolve(__dirname, `../translations/${locale}.ts`), "utf8")
        const wrongFile = text.match(/\n {16}wrongFile:\s*"([^"]*)"/)
        expect(wrongFile?.[1]).toContain("{{filename}}")
    }
})
