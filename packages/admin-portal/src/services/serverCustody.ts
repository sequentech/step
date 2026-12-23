// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

export const SERVER_CUSTODY_TIMEOUT_MS = 120_000
/** The format a sealed trustee keys file declares. */
export const SEALED_TRUSTEE_KEYS_FORMAT = "sequent-trustee-keys-v1"

export interface IServerCustodyScope {
    election_event_id: string
    keys_ceremony_id?: string
    tally_session_id?: string
}
export enum ServerCustodyRetryPolicy {
    Keep = "KEEP",
    RetryFailed = "RETRY_FAILED",
}
/** The uploaded file, sent unchanged in the field its kind takes. */
export type IServerCustodyFile =
    | {custody_request_json: string; sealed_trustee_keys_json?: never}
    | {sealed_trustee_keys_json: string; custody_request_json?: never}
export type IServerCustodyInput = IServerCustodyScope &
    IServerCustodyFile & {
        retry_policy: ServerCustodyRetryPolicy
    }
/** What a trustee action that failed asks the member or an operator to do. */
export enum ETrusteeActionFailure {
    SignInAgain = "SIGN_IN_AGAIN",
    FileRefused = "FILE_REFUSED",
    FileDamaged = "FILE_DAMAGED",
    KeysNotHeld = "KEYS_NOT_HELD",
    HsmUnavailable = "HSM_UNAVAILABLE",
}
export interface IServerCustodyReply {
    status: "PENDING" | "READY" | "FAILED"
    custody_proof_json?: string
    detail?: string
    /** An {@link ETrusteeActionFailure}, or a code from a newer runner. */
    code?: string
}
/** A trustee's keys sealed by the platform's HSM, as the member downloaded them. */
export interface ISealedTrusteeKeys {
    format: typeof SEALED_TRUSTEE_KEYS_FORMAT
    tenant_id: string
    election_event_id: string
    trustee: string
    keys_ceremony_id: string
    key_id: string
    key_version: number
    sealed_at: string
    sealed: string
}
export enum ECustodyFileKind {
    /** A signed custody proof, submitted as it is. */
    Proof = "PROOF",
    /** A custody request file, which the trustee's server answers with a proof. */
    CustodyRequest = "CUSTODY_REQUEST",
    /** Sealed trustee keys, which the platform opens after the member signs in again. */
    SealedTrusteeKeys = "SEALED_TRUSTEE_KEYS",
}
/** Why no custody proof came back. The values are the message keys under
 * `keysGeneration.serverCustody`. */
export enum EServerCustodyFailure {
    Unavailable = "unavailable",
    Failed = "failed",
    InvalidReply = "invalidReply",
    Cancelled = "cancelled",
    /** The browser is leaving for the sign-in; the upload resumes on return. */
    StepUpRedirect = "stepUpRedirect",
    StepUpRequired = "stepUpRequired",
    SignInAgain = "signInAgain",
    FileRefused = "fileRefused",
    FileDamaged = "fileDamaged",
    KeysNotHeld = "keysNotHeld",
    HsmUnavailable = "hsmUnavailable",
    WrongFile = "wrongFile",
    CustodyMismatch = "custodyMismatch",
    SealedKeysPending = "sealedKeysPending",
}
export class ServerCustodyError extends Error {
    constructor(
        public readonly reason: EServerCustodyFailure,
        public readonly detail?: string
    ) {
        super(detail || `The trustee server ${reason}; upload the custody file again to retry.`)
        Object.setPrototypeOf(this, ServerCustodyError.prototype)
    }
}

/** What to tell the member about a failed upload. A wrong file names the
 * custody file the member should upload instead. */
export const serverCustodyFailureMessage = (
    error: ServerCustodyError,
    t: (key: string, options?: Record<string, unknown>) => string,
    expectedFilename: string
): string =>
    error.reason === EServerCustodyFailure.WrongFile
        ? t("keysGeneration.serverCustody.wrongFile", {filename: expectedFilename})
        : error.message

/** Whether signing in again, with a fresh step-up, can get past the failure. */
export const offersStepUp = (reason: EServerCustodyFailure | null | undefined): boolean =>
    reason === EServerCustodyFailure.StepUpRequired || reason === EServerCustodyFailure.SignInAgain

/** Failures that stop an upload without anything for the member to read. */
export const isSilentFailure = (error: unknown): boolean =>
    error instanceof ServerCustodyError &&
    (error.reason === EServerCustodyFailure.Cancelled ||
        error.reason === EServerCustodyFailure.StepUpRedirect)

export enum EServerCustodyPhase {
    Idle = "IDLE",
    /** Waiting for the trustee's server, or the platform, to create the proof. */
    Waiting = "WAITING",
    /** Leaving for the sign-in a sealed upload needs. */
    SigningIn = "SIGNING_IN",
}

export enum ETrusteeKeysUploadOrigin {
    /** The member uploaded the file on this page. */
    Member = "MEMBER",
    /** The upload saved before a sign-in, submitted again on return. */
    Resumed = "RESUMED",
}
/** How a sealed upload gets the member's fresh sign-in. */
export interface ITrusteeKeysStepUp {
    origin: ETrusteeKeysUploadOrigin
    /** Whether the member's token carries a step-up the platform still accepts,
     * that no earlier upload used. */
    isFresh: () => boolean
    /** Marks the token's step-up as used, by the upload about to be sent.
     * Returns whether it was marked: an upload that cannot mark it is not sent. */
    spend: () => boolean
    /** Saves the upload and leaves for the sign-in. */
    start: (text: string) => Promise<void>
}

const FAILURES: Record<ETrusteeActionFailure, EServerCustodyFailure> = {
    [ETrusteeActionFailure.SignInAgain]: EServerCustodyFailure.SignInAgain,
    [ETrusteeActionFailure.FileRefused]: EServerCustodyFailure.FileRefused,
    [ETrusteeActionFailure.FileDamaged]: EServerCustodyFailure.FileDamaged,
    [ETrusteeActionFailure.KeysNotHeld]: EServerCustodyFailure.KeysNotHeld,
    [ETrusteeActionFailure.HsmUnavailable]: EServerCustodyFailure.HsmUnavailable,
}

const isTrusteeActionFailure = (code: string | undefined): code is ETrusteeActionFailure =>
    (Object.values(ETrusteeActionFailure) as Array<string | undefined>).includes(code)

/** A failed reply, as what the member does next. A code this portal doesn't
 * know keeps the server's detail. */
export function failedReplyError(reply: IServerCustodyReply): ServerCustodyError {
    return isTrusteeActionFailure(reply.code)
        ? new ServerCustodyError(FAILURES[reply.code], reply.detail)
        : new ServerCustodyError(EServerCustodyFailure.Failed, reply.detail)
}

export function isSealedTrusteeKeysFile(value: unknown): value is ISealedTrusteeKeys {
    return (
        !!value &&
        typeof value === "object" &&
        (value as {format?: unknown}).format === SEALED_TRUSTEE_KEYS_FORMAT
    )
}

/** The sealed trustee keys in `text`, if it is such a file. */
export function parseSealedTrusteeKeys(text: string): ISealedTrusteeKeys | null {
    try {
        const file: unknown = JSON.parse(text)
        return isSealedTrusteeKeysFile(file) ? file : null
    } catch {
        return null
    }
}

/** A sealed file also names its keys ceremony, so it is recognized first. */
export function custodyFileKind(text: string): ECustodyFileKind {
    let file: unknown
    try {
        file = JSON.parse(text)
    } catch {
        return ECustodyFileKind.Proof
    }
    if (isSealedTrusteeKeysFile(file)) return ECustodyFileKind.SealedTrusteeKeys
    if (!file || typeof file !== "object" || !("keys_ceremony_id" in file)) {
        return ECustodyFileKind.Proof
    }
    return ECustodyFileKind.CustodyRequest
}

function cancellation(signal: AbortSignal): ServerCustodyError {
    return signal.reason instanceof ServerCustodyError
        ? signal.reason
        : new ServerCustodyError(EServerCustodyFailure.Cancelled)
}

/** Release the upload even if the transport never settles its promise. */
function abortable<T>(operation: Promise<T>, signal?: AbortSignal): Promise<T> {
    if (!signal) return operation
    return new Promise((resolve, reject) => {
        const stop = () => {
            signal.removeEventListener("abort", stop)
            reject(cancellation(signal))
        }
        signal.addEventListener("abort", stop, {once: true})
        operation.then(
            (value) => {
                signal.removeEventListener("abort", stop)
                resolve(value)
            },
            (error: unknown) => {
                signal.removeEventListener("abort", stop)
                reject(error)
            }
        )
        if (signal.aborted) stop()
    })
}

/** Sends the member to sign in again, at most once for each upload they
 * make: an upload resumed after a sign-in asks them instead of looping. */
async function stepUpFor(text: string, stepUp?: ITrusteeKeysStepUp): Promise<never> {
    if (!stepUp || stepUp.origin === ETrusteeKeysUploadOrigin.Resumed) {
        throw new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
    }
    await stepUp.start(text)
    throw new ServerCustodyError(EServerCustodyFailure.StepUpRedirect)
}

/** An offline proof is submitted as before. A saved custody file
 * requests a fresh proof from the server without supplying its tally scope.
 * Sealed trustee keys are opened by the platform, which needs a fresh
 * step-up of the member's sign-in first, one for each upload. */
export async function resolveCustodyFile(
    text: string,
    scope: IServerCustodyScope,
    request: (input: IServerCustodyInput) => Promise<IServerCustodyReply>,
    pause: () => Promise<void> = () => new Promise((resolve) => setTimeout(resolve, 2000)),
    maxAttempts = 60,
    signal?: AbortSignal,
    stepUp?: ITrusteeKeysStepUp
): Promise<string> {
    if (signal?.aborted) throw cancellation(signal)
    const kind = custodyFileKind(text)
    if (kind === ECustodyFileKind.Proof) return text
    const sealed = kind === ECustodyFileKind.SealedTrusteeKeys
    if (sealed && !stepUp?.isFresh()) await stepUpFor(text, stepUp)
    const file: IServerCustodyFile = sealed
        ? {sealed_trustee_keys_json: text}
        : {custody_request_json: text}
    for (let attempt = 0; attempt < maxAttempts; attempt++) {
        if (signal?.aborted) throw cancellation(signal)
        if (sealed && attempt === 0 && !stepUp?.spend()) {
            throw new ServerCustodyError(EServerCustodyFailure.StepUpRequired)
        }
        let reply: IServerCustodyReply
        try {
            reply = await abortable(
                request({
                    ...scope,
                    ...file,
                    retry_policy:
                        attempt === 0
                            ? ServerCustodyRetryPolicy.RetryFailed
                            : ServerCustodyRetryPolicy.Keep,
                }),
                signal
            )
        } catch (error) {
            if (
                sealed &&
                error instanceof ServerCustodyError &&
                error.reason === EServerCustodyFailure.StepUpRequired
            ) {
                await stepUpFor(text, stepUp)
            }
            throw error
        }
        if (signal?.aborted) throw cancellation(signal)
        switch (reply.status) {
            case "READY":
                if (!reply.custody_proof_json) {
                    throw new ServerCustodyError(EServerCustodyFailure.InvalidReply)
                }
                return reply.custody_proof_json
            case "FAILED":
                throw failedReplyError(reply)
            case "PENDING":
                if (attempt + 1 < maxAttempts) await abortable(pause(), signal)
                break
            default:
                throw new ServerCustodyError(EServerCustodyFailure.InvalidReply)
        }
    }
    throw new ServerCustodyError(EServerCustodyFailure.Unavailable)
}
