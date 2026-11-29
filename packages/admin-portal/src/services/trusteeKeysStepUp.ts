// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {IPermissions} from "@/types/keycloak"
import type {IServerCustodyScope} from "@/services/serverCustody"

/** The audience of a token the platform accepts for opening trustee keys. */
export const TRUSTEE_KEYS_AUDIENCE = "sequent-trustee-keys"
/** The client scope that adds that audience and the trustee's claims. */
export const TRUSTEE_KEYS_CLIENT_SCOPE = "trustee-keys"
/** The platform accepts a step-up up to 300 s old. The portal asks for a new
 * one sooner, so that the upload still arrives in time. */
export const TRUSTEE_KEYS_STEP_UP_MAX_AGE_SECONDS = 240
/** How far ahead of the platform's clock a step-up may seem to be. */
export const TRUSTEE_KEYS_STEP_UP_MAX_SKEW_SECONDS = 30
export const TRUSTEE_KEYS_UPLOAD_KEY_PREFIX = "sequent:trustee-keys-upload:"
/** Where the sign-in time of the step-up the last sealed upload used is kept. */
export const TRUSTEE_KEYS_SPENT_STEP_UP_KEY = "sequent:trustee-keys-step-up-spent"
/** A saved upload older than this is discarded rather than submitted. */
export const TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS = 10 * 60 * 1000
/** The election event tabs a sign-in returns to, selected by `tabId`. */
export const KEYS_TAB_ID = "keys"
export const TALLY_TAB_ID = "tally"
const TAB_ID_PARAM = "tabId"

/** The claims of the member's token that make a step-up. */
export interface ITrusteeKeysStepUpClaims {
    acr?: string
    auth_time?: number
    aud?: string | string[]
}

/** Whether the member signed in again recently enough, with password and
 * authenticator, and no earlier step used that sign-in yet. `nowSeconds` is
 * the server's time, as the token's issue time shows it; `spentAuthTime` is
 * the sign-in time of the step-up the last step used. */
export function isFreshGoldMfaStepUp(
    claims: ITrusteeKeysStepUpClaims | undefined,
    nowSeconds: number,
    spentAuthTime: number | null
): boolean {
    if (claims?.acr !== IPermissions.GOLD_MFA_PERMISSION) return false
    if (typeof claims.auth_time !== "number") return false
    if (claims.auth_time === spentAuthTime) return false
    const age = nowSeconds - claims.auth_time
    return (
        age <= TRUSTEE_KEYS_STEP_UP_MAX_AGE_SECONDS && age >= -TRUSTEE_KEYS_STEP_UP_MAX_SKEW_SECONDS
    )
}

/** Whether the member's step-up is fresh (see `isFreshGoldMfaStepUp`) and
 * made for opening their trustee keys. */
export function isFreshTrusteeKeysStepUp(
    claims: ITrusteeKeysStepUpClaims | undefined,
    nowSeconds: number,
    spentAuthTime: number | null
): boolean {
    if (!isFreshGoldMfaStepUp(claims, nowSeconds, spentAuthTime)) return false
    const audience = Array.isArray(claims?.aud) ? claims.aud : [claims?.aud]
    return audience.includes(TRUSTEE_KEYS_AUDIENCE)
}

/** The screen a saved upload resumes on. */
export enum ETrusteeKeysUploadScreen {
    Check = "check",
    Tally = "tally",
}

const TAB_IDS: Record<ETrusteeKeysUploadScreen, string> = {
    [ETrusteeKeysUploadScreen.Check]: KEYS_TAB_ID,
    [ETrusteeKeysUploadScreen.Tally]: TALLY_TAB_ID,
}

export type TrusteeKeysUploadStorage = Pick<
    Storage,
    "getItem" | "setItem" | "removeItem" | "key" | "length"
>

interface ISavedTrusteeKeysUpload {
    election_event_id: string
    target_id: string
    text: string
    saved_at: number
}

interface IUploadTarget {
    screen: ETrusteeKeysUploadScreen
    id: string
}

/** The browser's session storage, where it can be used. */
export function trusteeKeysUploadStorage(): TrusteeKeysUploadStorage | undefined {
    return guarded<TrusteeKeysUploadStorage | undefined>(() => window.sessionStorage, undefined)
}

/** The screen and the tally or keys ceremony an upload in `scope` is for. */
export function trusteeKeysUploadTarget(scope: IServerCustodyScope): IUploadTarget | null {
    if (!scope.election_event_id) return null
    if (scope.tally_session_id) {
        return {screen: ETrusteeKeysUploadScreen.Tally, id: scope.tally_session_id}
    }
    if (scope.keys_ceremony_id) {
        return {screen: ETrusteeKeysUploadScreen.Check, id: scope.keys_ceremony_id}
    }
    return null
}

/** Storage that is full, blocked or gone, or a saved upload that is not
 * JSON, gives `fallback`. */
function guarded<T>(operation: () => T, fallback: T): T {
    try {
        return operation()
    } catch {
        return fallback
    }
}

const uploadKey = ({screen, id}: IUploadTarget): string =>
    `${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}${screen}:${id}`

function readUpload(
    storage: TrusteeKeysUploadStorage,
    key: string,
    now: number
): ISavedTrusteeKeysUpload | null {
    const stored = storage.getItem(key)
    if (stored === null) return null
    const upload = guarded<Partial<ISavedTrusteeKeysUpload> | null>(() => JSON.parse(stored), null)
    const age = typeof upload?.saved_at === "number" ? now - upload.saved_at : Number.NaN
    if (
        !upload ||
        typeof upload.election_event_id !== "string" ||
        typeof upload.target_id !== "string" ||
        typeof upload.text !== "string" ||
        !(age >= 0 && age <= TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS)
    ) {
        storage.removeItem(key)
        return null
    }
    return upload as ISavedTrusteeKeysUpload
}

/** Keeps the upload across the sign-in. Returns whether it was saved. */
export function saveTrusteeKeysUpload(
    storage: TrusteeKeysUploadStorage | undefined,
    scope: IServerCustodyScope,
    text: string,
    now: number
): boolean {
    const target = trusteeKeysUploadTarget(scope)
    if (!storage || !target) return false
    const upload: ISavedTrusteeKeysUpload = {
        election_event_id: scope.election_event_id,
        target_id: target.id,
        text,
        saved_at: now,
    }
    return guarded(() => {
        storage.setItem(uploadKey(target), JSON.stringify(upload))
        return true
    }, false)
}

/** The upload saved for `scope`, removed so that it is submitted only once. */
export function takeTrusteeKeysUpload(
    storage: TrusteeKeysUploadStorage | undefined,
    scope: IServerCustodyScope,
    now: number
): string | null {
    const target = trusteeKeysUploadTarget(scope)
    if (!storage || !target) return null
    return guarded(() => {
        const key = uploadKey(target)
        const upload = readUpload(storage, key, now)
        if (!upload) return null
        storage.removeItem(key)
        return upload.election_event_id === scope.election_event_id ? upload.text : null
    }, null)
}

export function forgetTrusteeKeysUpload(
    storage: TrusteeKeysUploadStorage | undefined,
    scope: IServerCustodyScope
): void {
    const target = trusteeKeysUploadTarget(scope)
    if (!storage || !target) return
    guarded(() => storage.removeItem(uploadKey(target)), undefined)
}

/** The sign-in time of the step-up the last sealed upload used, if known. */
export function spentTrusteeKeysStepUp(
    storage: TrusteeKeysUploadStorage | undefined
): number | null {
    if (!storage) return null
    return guarded(() => {
        const stored = storage.getItem(TRUSTEE_KEYS_SPENT_STEP_UP_KEY)
        const authTime: unknown = stored === null ? null : JSON.parse(stored)
        return typeof authTime === "number" ? authTime : null
    }, null)
}

/** Each sealed upload takes its own step-up: once one used the step-up signed
 * in at `authTime`, the next one asks for a new sign-in. A refreshed token
 * keeps its sign-in time, so it does not count as a new step-up. Returns
 * whether it was saved. */
export function saveSpentTrusteeKeysStepUp(
    storage: TrusteeKeysUploadStorage | undefined,
    authTime: number | undefined
): boolean {
    if (!storage || typeof authTime !== "number") return false
    return guarded(() => {
        storage.setItem(TRUSTEE_KEYS_SPENT_STEP_UP_KEY, JSON.stringify(authTime))
        return true
    }, false)
}

/** The keys ceremony or tally of the election event whose upload on `screen`
 * waits to resume, the latest if there are several. */
export function savedTrusteeKeysUploadTarget(
    storage: TrusteeKeysUploadStorage | undefined,
    screen: ETrusteeKeysUploadScreen,
    electionEventId: string | undefined,
    now: number
): string | null {
    if (!storage || !electionEventId) return null
    const prefix = `${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}${screen}:`
    return guarded(() => {
        const keys: string[] = []
        for (let index = 0; index < storage.length; index++) {
            const key = storage.key(index)
            if (key?.startsWith(prefix)) keys.push(key)
        }
        let latest: ISavedTrusteeKeysUpload | null = null
        for (const key of keys) {
            const upload = readUpload(storage, key, now)
            if (
                upload &&
                upload.election_event_id === electionEventId &&
                key === `${prefix}${upload.target_id}` &&
                (!latest || upload.saved_at > latest.saved_at)
            ) {
                latest = upload
            }
        }
        return latest?.target_id ?? null
    }, null)
}

/** The page to come back to after the sign-in, opening the upload's tab. */
export function trusteeKeysReturnUri(href: string, screen: ETrusteeKeysUploadScreen): string {
    const url = new URL(href)
    url.hash = ""
    url.searchParams.set(TAB_ID_PARAM, TAB_IDS[screen])
    return url.toString()
}
