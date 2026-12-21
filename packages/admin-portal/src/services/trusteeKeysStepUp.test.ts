// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {
    ETrusteeKeysUploadScreen,
    forgetTrusteeKeysUpload,
    isFreshTrusteeKeysStepUp,
    saveSpentTrusteeKeysStepUp,
    saveTrusteeKeysUpload,
    savedTrusteeKeysUploadTarget,
    spentTrusteeKeysStepUp,
    takeTrusteeKeysUpload,
    TRUSTEE_KEYS_AUDIENCE,
    TRUSTEE_KEYS_SPENT_STEP_UP_KEY,
    TRUSTEE_KEYS_UPLOAD_KEY_PREFIX,
    TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS,
    trusteeKeysReturnUri,
    trusteeKeysUploadStorage,
    trusteeKeysUploadTarget,
    type TrusteeKeysUploadStorage,
} from "./trusteeKeysStepUp"

class MemoryStorage implements TrusteeKeysUploadStorage {
    private readonly items = new Map<string, string>()

    get length(): number {
        return this.items.size
    }

    key(index: number): string | null {
        return Array.from(this.items.keys())[index] ?? null
    }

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

const NOW_SECONDS = 1_800_000_000
const NOW_MS = 1_800_000_000_000
const keysScope = {election_event_id: "event", keys_ceremony_id: "ceremony"}
const tallyScope = {election_event_id: "event", tally_session_id: "tally"}
const checkKey = `${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}check:ceremony`
const sealedFile = JSON.stringify({format: "sequent-trustee-keys-v1", sealed: "sealed"})
const stepUp = {acr: "gold-mfa", auth_time: NOW_SECONDS - 10, aud: [TRUSTEE_KEYS_AUDIENCE]}

const saved = (fields: Record<string, unknown>): string =>
    JSON.stringify({
        election_event_id: "event",
        target_id: "ceremony",
        text: sealedFile,
        saved_at: NOW_MS,
        ...fields,
    })

describe("isFreshTrusteeKeysStepUp", () => {
    it.each([
        ["a step-up a moment old", stepUp],
        ["the audience given alone", {...stepUp, aud: TRUSTEE_KEYS_AUDIENCE}],
        ["the oldest step-up the portal still uses", {...stepUp, auth_time: NOW_SECONDS - 240}],
        ["a clock up to 30 s ahead", {...stepUp, auth_time: NOW_SECONDS + 30}],
    ])("accepts %s", (_, claims) => {
        expect(isFreshTrusteeKeysStepUp(claims, NOW_SECONDS, null)).toBe(true)
    })

    it.each([
        ["no token", undefined],
        ["an ordinary sign-in", {...stepUp, acr: "gold"}],
        ["a token without its sign-in time", {...stepUp, auth_time: undefined}],
        [
            "a step-up too old to reach the platform in time",
            {...stepUp, auth_time: NOW_SECONDS - 241},
        ],
        ["a sign-in time too far ahead", {...stepUp, auth_time: NOW_SECONDS + 31}],
        ["a token for other clients only", {...stepUp, aud: ["admin-portal"]}],
        ["a token without an audience", {...stepUp, aud: undefined}],
    ])("refuses %s", (_, claims) => {
        expect(isFreshTrusteeKeysStepUp(claims, NOW_SECONDS, null)).toBe(false)
    })

    it("refuses the step-up an earlier upload used, also in a refreshed token", () => {
        expect(isFreshTrusteeKeysStepUp(stepUp, NOW_SECONDS, stepUp.auth_time)).toBe(false)
        expect(isFreshTrusteeKeysStepUp(stepUp, NOW_SECONDS + 60, stepUp.auth_time)).toBe(false)
    })

    it("accepts a sign-in made after the step-up an earlier upload used", () => {
        expect(isFreshTrusteeKeysStepUp(stepUp, NOW_SECONDS, stepUp.auth_time - 30)).toBe(true)
    })
})

describe("trusteeKeysUploadTarget", () => {
    it("resumes a tally upload on the tally, even when a keys ceremony is named", () => {
        expect(trusteeKeysUploadTarget({...tallyScope, keys_ceremony_id: "ceremony"})).toEqual({
            screen: ETrusteeKeysUploadScreen.Tally,
            id: "tally",
        })
    })

    it("resumes a custody check on its keys ceremony", () => {
        expect(trusteeKeysUploadTarget(keysScope)).toEqual({
            screen: ETrusteeKeysUploadScreen.Check,
            id: "ceremony",
        })
    })

    it.each([
        ["no election event", {election_event_id: "", keys_ceremony_id: "ceremony"}],
        ["neither a keys ceremony nor a tally", {election_event_id: "event"}],
    ])("has nothing to resume on with %s", (_, scope) => {
        expect(trusteeKeysUploadTarget(scope)).toBeNull()
    })
})

describe("saving and taking an upload", () => {
    it("keeps the upload under its screen and ceremony, and gives it back once", () => {
        const storage = new MemoryStorage()
        expect(saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)).toBe(true)
        expect(JSON.parse(storage.getItem(checkKey) ?? "null")).toEqual({
            election_event_id: "event",
            target_id: "ceremony",
            text: sealedFile,
            saved_at: NOW_MS,
        })
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS + 1000)).toBe(sealedFile)
        expect(storage.length).toBe(0)
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS + 1000)).toBeNull()
    })

    it("keeps a tally upload apart from the custody check", () => {
        const storage = new MemoryStorage()
        saveTrusteeKeysUpload(storage, tallyScope, sealedFile, NOW_MS)
        expect(storage.key(0)).toBe(`${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}tally:tally`)
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBeNull()
        expect(takeTrusteeKeysUpload(storage, tallyScope, NOW_MS)).toBe(sealedFile)
    })

    it("saves nothing without storage or a ceremony to resume on", () => {
        const storage = new MemoryStorage()
        expect(saveTrusteeKeysUpload(undefined, keysScope, sealedFile, NOW_MS)).toBe(false)
        expect(saveTrusteeKeysUpload(storage, {election_event_id: "event"}, "", NOW_MS)).toBe(false)
        expect(storage.length).toBe(0)
    })

    it("reports a full or blocked storage as not saved", () => {
        const storage = new MemoryStorage()
        storage.setItem = () => {
            throw new Error("QuotaExceededError")
        }
        expect(saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)).toBe(false)
    })

    it("gives nothing back without storage or a ceremony", () => {
        const storage = new MemoryStorage()
        storage.setItem(checkKey, saved({}))
        expect(takeTrusteeKeysUpload(undefined, keysScope, NOW_MS)).toBeNull()
        expect(takeTrusteeKeysUpload(storage, {election_event_id: "event"}, NOW_MS)).toBeNull()
        expect(storage.length).toBe(1)
    })

    it.each([
        ["older than ten minutes", saved({saved_at: NOW_MS - TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS - 1})],
        ["saved after now", saved({saved_at: NOW_MS + 1})],
        ["without its save time", saved({saved_at: "yesterday"})],
        ["without its file", saved({text: 7})],
        ["without its ceremony", saved({target_id: null})],
        ["without its election event", saved({election_event_id: undefined})],
        ["that is not JSON", "{not json"],
        ["that is JSON null", "null"],
    ])("discards an upload %s", (_, stored) => {
        const storage = new MemoryStorage()
        storage.setItem(checkKey, stored)
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBeNull()
        expect(storage.length).toBe(0)
    })

    it("submits an upload ten minutes old", () => {
        const storage = new MemoryStorage()
        storage.setItem(checkKey, saved({saved_at: NOW_MS - TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS}))
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBe(sealedFile)
    })

    it("does not resume another election event's upload, and drops it", () => {
        const storage = new MemoryStorage()
        storage.setItem(checkKey, saved({election_event_id: "other-event"}))
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBeNull()
        expect(storage.length).toBe(0)
    })

    it("gives nothing back when the storage cannot be read", () => {
        const storage = new MemoryStorage()
        storage.getItem = () => {
            throw new Error("SecurityError")
        }
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBeNull()
    })
})

describe("forgetTrusteeKeysUpload", () => {
    it("drops the upload of a sign-in that did not start", () => {
        const storage = new MemoryStorage()
        saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)
        saveTrusteeKeysUpload(storage, tallyScope, sealedFile, NOW_MS)
        forgetTrusteeKeysUpload(storage, keysScope)
        expect(storage.getItem(checkKey)).toBeNull()
        expect(storage.length).toBe(1)
    })

    it("does nothing without storage, without a ceremony, or when storage fails", () => {
        const storage = new MemoryStorage()
        saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)
        expect(() => forgetTrusteeKeysUpload(undefined, keysScope)).not.toThrow()
        forgetTrusteeKeysUpload(storage, {election_event_id: "event"})
        expect(storage.length).toBe(1)
        storage.removeItem = () => {
            throw new Error("SecurityError")
        }
        expect(() => forgetTrusteeKeysUpload(storage, keysScope)).not.toThrow()
    })
})

describe("savedTrusteeKeysUploadTarget", () => {
    it("opens the ceremony of the latest upload waiting on that screen", () => {
        const storage = new MemoryStorage()
        storage.setItem("unrelated", "value")
        saveTrusteeKeysUpload(storage, {...keysScope, keys_ceremony_id: "older"}, "a", NOW_MS)
        saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS + 5)
        saveTrusteeKeysUpload(storage, {...keysScope, keys_ceremony_id: "old"}, "b", NOW_MS + 1)
        saveTrusteeKeysUpload(storage, tallyScope, sealedFile, NOW_MS + 9)
        expect(
            savedTrusteeKeysUploadTarget(
                storage,
                ETrusteeKeysUploadScreen.Check,
                "event",
                NOW_MS + 10
            )
        ).toBe("ceremony")
        expect(
            savedTrusteeKeysUploadTarget(
                storage,
                ETrusteeKeysUploadScreen.Tally,
                "event",
                NOW_MS + 10
            )
        ).toBe("tally")
        expect(storage.length).toBe(5)
    })

    it("leaves the upload for the screen that takes it", () => {
        const storage = new MemoryStorage()
        saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)
        savedTrusteeKeysUploadTarget(storage, ETrusteeKeysUploadScreen.Check, "event", NOW_MS)
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBe(sealedFile)
    })

    it("ignores other events, expired uploads and entries under another ceremony's key", () => {
        const storage = new MemoryStorage()
        storage.setItem(checkKey, saved({election_event_id: "other-event"}))
        storage.setItem(`${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}check:moved`, saved({}))
        storage.setItem(
            `${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}check:expired`,
            saved({target_id: "expired", saved_at: NOW_MS - TRUSTEE_KEYS_UPLOAD_MAX_AGE_MS - 1})
        )
        expect(
            savedTrusteeKeysUploadTarget(storage, ETrusteeKeysUploadScreen.Check, "event", NOW_MS)
        ).toBeNull()
        expect(storage.getItem(`${TRUSTEE_KEYS_UPLOAD_KEY_PREFIX}check:expired`)).toBeNull()
    })

    it("finds nothing without storage, without an election event, or when storage fails", () => {
        const storage = new MemoryStorage()
        saveTrusteeKeysUpload(storage, keysScope, sealedFile, NOW_MS)
        const screen = ETrusteeKeysUploadScreen.Check
        expect(savedTrusteeKeysUploadTarget(undefined, screen, "event", NOW_MS)).toBeNull()
        expect(savedTrusteeKeysUploadTarget(storage, screen, undefined, NOW_MS)).toBeNull()
        storage.key = () => {
            throw new Error("SecurityError")
        }
        expect(savedTrusteeKeysUploadTarget(storage, screen, "event", NOW_MS)).toBeNull()
    })
})

describe("the step-up an upload used", () => {
    it("is kept by its sign-in time until the next upload's replaces it", () => {
        const storage = new MemoryStorage()
        expect(spentTrusteeKeysStepUp(storage)).toBeNull()
        saveSpentTrusteeKeysStepUp(storage, NOW_SECONDS - 100)
        expect(spentTrusteeKeysStepUp(storage)).toBe(NOW_SECONDS - 100)
        saveSpentTrusteeKeysStepUp(storage, NOW_SECONDS)
        expect(spentTrusteeKeysStepUp(storage)).toBe(NOW_SECONDS)
        expect(storage.length).toBe(1)
    })

    it("sends the next upload to sign in again, and that sign-in is fresh", () => {
        const storage = new MemoryStorage()
        saveSpentTrusteeKeysStepUp(storage, stepUp.auth_time)
        expect(isFreshTrusteeKeysStepUp(stepUp, NOW_SECONDS, spentTrusteeKeysStepUp(storage))).toBe(
            false
        )
        const signedInAgain = {...stepUp, auth_time: NOW_SECONDS}
        expect(
            isFreshTrusteeKeysStepUp(signedInAgain, NOW_SECONDS, spentTrusteeKeysStepUp(storage))
        ).toBe(true)
    })

    it("is not an upload to resume", () => {
        const storage = new MemoryStorage()
        saveSpentTrusteeKeysStepUp(storage, NOW_SECONDS)
        expect(
            savedTrusteeKeysUploadTarget(storage, ETrusteeKeysUploadScreen.Check, "event", NOW_MS)
        ).toBeNull()
        expect(takeTrusteeKeysUpload(storage, keysScope, NOW_MS)).toBeNull()
        expect(spentTrusteeKeysStepUp(storage)).toBe(NOW_SECONDS)
    })

    it.each([
        ["that is not JSON", "{not json"],
        ["that is JSON null", "null"],
        ["that is not a number", JSON.stringify(String(NOW_SECONDS))],
    ])("is unknown when the stored value is one %s", (_, stored) => {
        const storage = new MemoryStorage()
        storage.setItem(TRUSTEE_KEYS_SPENT_STEP_UP_KEY, stored)
        expect(spentTrusteeKeysStepUp(storage)).toBeNull()
    })

    it("is unknown without storage, or when storage cannot be read", () => {
        const storage = new MemoryStorage()
        storage.getItem = () => {
            throw new Error("SecurityError")
        }
        expect(spentTrusteeKeysStepUp(undefined)).toBeNull()
        expect(spentTrusteeKeysStepUp(storage)).toBeNull()
    })

    it("says whether it was saved: not without storage or a sign-in time, or when storage fails", () => {
        const storage = new MemoryStorage()
        expect(saveSpentTrusteeKeysStepUp(undefined, NOW_SECONDS)).toBe(false)
        expect(saveSpentTrusteeKeysStepUp(storage, undefined)).toBe(false)
        expect(storage.length).toBe(0)
        expect(saveSpentTrusteeKeysStepUp(storage, NOW_SECONDS)).toBe(true)
        storage.setItem = () => {
            throw new Error("QuotaExceededError")
        }
        expect(saveSpentTrusteeKeysStepUp(storage, NOW_SECONDS + 1)).toBe(false)
    })
})

describe("trusteeKeysReturnUri", () => {
    it("comes back to the keys tab of the same page, without the sign-in's fragment", () => {
        expect(
            trusteeKeysReturnUri(
                "https://admin.example.org/sequent_backend_election_event/event?x=1#state=abc",
                ETrusteeKeysUploadScreen.Check
            )
        ).toBe("https://admin.example.org/sequent_backend_election_event/event?x=1&tabId=keys")
    })

    it("replaces the tab a link selected with the tally tab", () => {
        expect(
            trusteeKeysReturnUri(
                "https://admin.example.org/event?tabId=keys",
                ETrusteeKeysUploadScreen.Tally
            )
        ).toBe("https://admin.example.org/event?tabId=tally")
    })
})

describe("trusteeKeysUploadStorage", () => {
    const globals = globalThis as {window?: unknown}

    afterEach(() => {
        delete globals.window
    })

    it("uses the browser's session storage", () => {
        const sessionStorage = new MemoryStorage()
        globals.window = {sessionStorage}
        expect(trusteeKeysUploadStorage()).toBe(sessionStorage)
    })

    it("has no storage where the browser blocks it", () => {
        globals.window = {
            get sessionStorage(): Storage {
                throw new Error("SecurityError")
            },
        }
        expect(trusteeKeysUploadStorage()).toBeUndefined()
    })
})
