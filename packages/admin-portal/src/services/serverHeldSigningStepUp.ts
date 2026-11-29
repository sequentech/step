// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {isFreshGoldMfaStepUp, type ITrusteeKeysStepUpClaims} from "./trusteeKeysStepUp"

/** Where the signature waiting for the member's sign-in is kept. */
export const SERVER_HELD_SIGNING_RESUME_KEY = "sequent:server-held-signing-resume"
/** Where the sign-in time of the step-up the last signature used is kept. */
export const SERVER_HELD_SIGNING_SPENT_STEP_UP_KEY = "sequent:server-held-signing-step-up-spent"
/** A signature saved longer ago than this is not resumed. */
export const SERVER_HELD_SIGNING_RESUME_MAX_AGE_MS = 10 * 60 * 1000

/** Which sign-in a resumed signature follows: after a refusal, it's the last one. */
export enum ServerHeldSigningAttempt {
    First = "first",
    Retry = "retry",
}

const ATTEMPTS = new Set<string>(Object.values(ServerHeldSigningAttempt))

/** A signature the member started, resumed once they signed in again. */
export interface IServerHeldSigningResume {
    request_id: string
    election_event_id: string
    tenant_id: string
    user_id: string
    /** The payload the member saw: a request that changed meanwhile isn't signed on return. */
    payload_sha256: string
    attempt: ServerHeldSigningAttempt
    saved_at: number
}

export type ServerHeldSigningStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">

/** Storage that is full, blocked or gone, or a saved value that is not JSON, gives `fallback`. */
function guarded<T>(operation: () => T, fallback: T): T {
    try {
        return operation()
    } catch {
        return fallback
    }
}

/** The browser's session storage, where it can be used. */
export function serverHeldSigningStorage(): ServerHeldSigningStorage | undefined {
    return guarded<ServerHeldSigningStorage | undefined>(() => window.sessionStorage, undefined)
}

/** Whether the member signed in again, with password and authenticator,
 * recently enough to sign with their server-held key, and no signature used
 * that sign-in yet. */
export function isFreshServerHeldSigningStepUp(
    claims: ITrusteeKeysStepUpClaims | undefined,
    nowSeconds: number,
    spentAuthTime: number | null
): boolean {
    return isFreshGoldMfaStepUp(claims, nowSeconds, spentAuthTime)
}

/** The sign-in time of the step-up the last signature used, if known. */
export function spentServerHeldSigningStepUp(
    storage: ServerHeldSigningStorage | undefined
): number | null {
    if (!storage) return null
    return guarded(() => {
        const stored = storage.getItem(SERVER_HELD_SIGNING_SPENT_STEP_UP_KEY)
        const authTime: unknown = stored === null ? null : JSON.parse(stored)
        return typeof authTime === "number" ? authTime : null
    }, null)
}

/** Each signature takes its own step-up. Returns whether it was saved. */
export function saveSpentServerHeldSigningStepUp(
    storage: ServerHeldSigningStorage | undefined,
    authTime: number | undefined
): boolean {
    if (!storage || typeof authTime !== "number") return false
    return guarded(() => {
        storage.setItem(SERVER_HELD_SIGNING_SPENT_STEP_UP_KEY, JSON.stringify(authTime))
        return true
    }, false)
}

/** Keeps the signature across the sign-in. Returns whether it was saved. */
export function saveServerHeldSigningResume(
    storage: ServerHeldSigningStorage | undefined,
    resume: Omit<IServerHeldSigningResume, "saved_at">,
    now: number
): boolean {
    if (!storage) return false
    return guarded(() => {
        storage.setItem(SERVER_HELD_SIGNING_RESUME_KEY, JSON.stringify({...resume, saved_at: now}))
        return true
    }, false)
}

export function forgetServerHeldSigningResume(storage: ServerHeldSigningStorage | undefined): void {
    if (storage) guarded(() => storage.removeItem(SERVER_HELD_SIGNING_RESUME_KEY), undefined)
}

const isResume = (value: unknown): value is IServerHeldSigningResume => {
    const resume = (value && typeof value === "object" ? value : {}) as Record<string, unknown>
    return (
        ["request_id", "election_event_id", "tenant_id", "user_id", "payload_sha256"].every(
            (field) => typeof resume[field] === "string"
        ) &&
        typeof resume.attempt === "string" &&
        ATTEMPTS.has(resume.attempt) &&
        typeof resume.saved_at === "number"
    )
}

/** The signature the same member saved in this tenant, removed so that it resumes only once. */
export function takeServerHeldSigningResume(
    storage: ServerHeldSigningStorage | undefined,
    {tenantId, userId}: {tenantId: string; userId: string},
    now: number
): IServerHeldSigningResume | null {
    if (!storage) return null
    return guarded(() => {
        const stored = storage.getItem(SERVER_HELD_SIGNING_RESUME_KEY)
        if (stored === null) return null
        storage.removeItem(SERVER_HELD_SIGNING_RESUME_KEY)
        const resume: unknown = guarded(() => JSON.parse(stored), null)
        if (!isResume(resume)) return null
        const age = now - resume.saved_at
        return resume.tenant_id === tenantId &&
            resume.user_id === userId &&
            age >= 0 &&
            age <= SERVER_HELD_SIGNING_RESUME_MAX_AGE_MS
            ? resume
            : null
    }, null)
}
