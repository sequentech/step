// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {IPermissions} from "@/types/keycloak"
import {
    ServerHeldSigningAttempt,
    SERVER_HELD_SIGNING_RESUME_KEY,
    SERVER_HELD_SIGNING_RESUME_MAX_AGE_MS,
    isFreshServerHeldSigningStepUp,
    saveServerHeldSigningResume,
    saveSpentServerHeldSigningStepUp,
    spentServerHeldSigningStepUp,
    takeServerHeldSigningResume,
    type ServerHeldSigningStorage,
} from "./serverHeldSigningStepUp"

class MemoryStorage implements ServerHeldSigningStorage {
    readonly items = new Map<string, string>()

    getItem(key: string): string | null {
        return this.items.get(key) ?? null
    }

    setItem(key: string, value: string): void {
        this.items.set(key, value)
    }

    removeItem(key: string): void {
        this.items.delete(key)
    }
}

const NOW = 1_800_000_000
const member = {tenantId: "tenant-1", userId: "member-1"}
const resume = {
    request_id: "request-1",
    election_event_id: "event-1",
    tenant_id: member.tenantId,
    user_id: member.userId,
    payload_sha256: "a".repeat(64),
    attempt: ServerHeldSigningAttempt.First,
}

describe("isFreshServerHeldSigningStepUp", () => {
    const claims = {acr: IPermissions.GOLD_MFA_PERMISSION, auth_time: NOW - 10}

    it("accepts a recent sign-in with password and authenticator", () => {
        expect(isFreshServerHeldSigningStepUp(claims, NOW, null)).toBe(true)
    })

    it.each([
        ["without the authenticator", {...claims, acr: IPermissions.GOLD_PERMISSION}],
        ["without a sign-in time", {acr: IPermissions.GOLD_MFA_PERMISSION}],
        ["older than the window", {...claims, auth_time: NOW - 241}],
        ["too far ahead of the server's clock", {...claims, auth_time: NOW + 31}],
    ])("refuses a sign-in %s", (_label, stepUp) => {
        expect(isFreshServerHeldSigningStepUp(stepUp, NOW, null)).toBe(false)
    })

    it("refuses a sign-in an earlier signature used", () => {
        expect(isFreshServerHeldSigningStepUp(claims, NOW, claims.auth_time)).toBe(false)
    })

    it("needs no trustee audience", () => {
        expect(isFreshServerHeldSigningStepUp({...claims, aud: "admin-portal"}, NOW, null)).toBe(
            true
        )
    })
})

describe("the spent step-up", () => {
    it("keeps the sign-in time of the last signature", () => {
        const storage = new MemoryStorage()
        expect(spentServerHeldSigningStepUp(storage)).toBeNull()
        expect(saveSpentServerHeldSigningStepUp(storage, NOW)).toBe(true)
        expect(spentServerHeldSigningStepUp(storage)).toBe(NOW)
    })

    it("keeps nothing without a sign-in time or a storage", () => {
        const storage = new MemoryStorage()
        expect(saveSpentServerHeldSigningStepUp(storage, undefined)).toBe(false)
        expect(saveSpentServerHeldSigningStepUp(undefined, NOW)).toBe(false)
        expect(spentServerHeldSigningStepUp(undefined)).toBeNull()
    })
})

describe("the signature waiting for the sign-in", () => {
    it("is taken once, by the member who started it", () => {
        const storage = new MemoryStorage()
        expect(saveServerHeldSigningResume(storage, resume, NOW)).toBe(true)
        expect(takeServerHeldSigningResume(storage, member, NOW + 1000)).toEqual({
            ...resume,
            saved_at: NOW,
        })
        expect(takeServerHeldSigningResume(storage, member, NOW + 1000)).toBeNull()
    })

    it.each([
        ["another member", {...member, userId: "member-2"}, NOW],
        ["another tenant", {...member, tenantId: "tenant-2"}, NOW],
        ["too late", member, NOW + SERVER_HELD_SIGNING_RESUME_MAX_AGE_MS + 1],
    ])("is dropped for %s", (_label, who, at) => {
        const storage = new MemoryStorage()
        saveServerHeldSigningResume(storage, resume, NOW)
        expect(takeServerHeldSigningResume(storage, who, at)).toBeNull()
        expect(storage.items.has(SERVER_HELD_SIGNING_RESUME_KEY)).toBe(false)
    })

    it.each([
        ["not JSON", "{"],
        ["without a request", JSON.stringify({...resume, request_id: 1, saved_at: NOW})],
        ["with an unknown attempt", JSON.stringify({...resume, attempt: "third", saved_at: NOW})],
    ])("is dropped when %s", (_label, stored) => {
        const storage = new MemoryStorage()
        storage.setItem(SERVER_HELD_SIGNING_RESUME_KEY, stored)
        expect(takeServerHeldSigningResume(storage, member, NOW)).toBeNull()
        expect(storage.items.has(SERVER_HELD_SIGNING_RESUME_KEY)).toBe(false)
    })

    it("isn't kept without a storage", () => {
        expect(saveServerHeldSigningResume(undefined, resume, NOW)).toBe(false)
        expect(takeServerHeldSigningResume(undefined, member, NOW)).toBeNull()
    })
})
