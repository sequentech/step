// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETenantVoteNotificationPolicy} from "@sequentech/ui-core"
import {EVoteNotificationFormError, IVoteNotificationForm} from "./types"
import {
    EMPTY_VOTE_NOTIFICATION_FORM,
    MAX_KID_LENGTH,
    MIN_RETRY_WINDOW_SECS,
    addKey,
    formFromSettings,
    isValidKid,
    localDateTimeToUtc,
    mergePublicKeys,
    parseCodes,
    publicKeyFileName,
    readTenantVoteNotificationPolicy,
    reconciliationFileName,
    settingsFromForm,
    toLocalDateTimeInput,
} from "./voteNotificationSettings"

const KEY = {kid: "key-2026-01", alg: "RS256", active_from: "2026-01-01T00:00:00Z"}

const STORED = {
    policy: "enabled",
    retry_window_secs: 3600,
    keys: [KEY],
    webhook: {
        endpoint: "https://receiver.test/v1/notifications",
        issuer: "platform",
        audience: "receiver",
        retryable_unauthorized_codes: ["expired_token", "clock_skew"],
        trusted_certificates: "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----",
    },
}

const FORM: IVoteNotificationForm = {
    policy: ETenantVoteNotificationPolicy.ENABLED,
    retryWindowSecs: "3600",
    keys: [KEY],
    endpoint: "https://receiver.test/v1/notifications",
    issuer: "platform",
    audience: "receiver",
    retryableUnauthorizedCodes: "expired_token\nclock_skew",
    retriesNoUnauthorized: false,
    trustedCertificates: "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----",
}

describe("readTenantVoteNotificationPolicy", () => {
    it("is enabled only for the enabled code", () => {
        expect(readTenantVoteNotificationPolicy("enabled")).toBe(
            ETenantVoteNotificationPolicy.ENABLED
        )
    })

    it.each([undefined, null, "", "ENABLED", "unknown", true, 1])("is disabled for %p", (code) => {
        expect(readTenantVoteNotificationPolicy(code)).toBe(ETenantVoteNotificationPolicy.DISABLED)
    })
})

describe("formFromSettings", () => {
    it("reads stored settings", () => {
        expect(formFromSettings(STORED)).toEqual(FORM)
    })

    it("reads settings stored as JSON text", () => {
        expect(formFromSettings(JSON.stringify(STORED))).toEqual(FORM)
    })

    it.each([null, undefined, "", "not json", "[1]", 42, [STORED]])(
        "gives an empty form for %p",
        (settings) => {
            expect(formFromSettings(settings)).toEqual(EMPTY_VOTE_NOTIFICATION_FORM)
        }
    )

    it("reads partial settings with defaults", () => {
        expect(formFromSettings({webhook: {endpoint: "https://receiver.test"}})).toEqual({
            ...EMPTY_VOTE_NOTIFICATION_FORM,
            endpoint: "https://receiver.test",
        })
    })

    it("drops keys and codes of the wrong shape", () => {
        const form = formFromSettings({
            retry_window_secs: "3600",
            keys: [null, "key", {alg: "RS256"}, KEY],
            webhook: {retryable_unauthorized_codes: ["a", 1, null, ""], issuer: 7},
        })
        expect(form.keys).toEqual([KEY])
        expect(form.retryableUnauthorizedCodes).toBe("a")
        expect(form.retryWindowSecs).toBe("")
        expect(form.issuer).toBe("")
    })
})

describe("parseCodes", () => {
    it("splits on commas and new lines, trimming and dropping repeats", () => {
        expect(parseCodes(" a, b\nc\r\n,a ,, \n")).toEqual(["a", "b", "c"])
    })

    it("gives no codes for blank text", () => {
        expect(parseCodes("")).toEqual([])
        expect(parseCodes(" ,\n , ")).toEqual([])
    })
})

describe("settingsFromForm", () => {
    it("builds the whole settings", () => {
        expect(settingsFromForm(FORM)).toEqual({settings: STORED})
    })

    it("round-trips stored settings", () => {
        expect(settingsFromForm(formFromSettings(STORED)).settings).toEqual(STORED)
    })

    it("omits the optional fields that are empty", () => {
        const result = settingsFromForm({
            ...FORM,
            retryWindowSecs: " ",
            retryableUnauthorizedCodes: " , ",
            trustedCertificates: "\n",
        })
        expect(result.settings).toEqual({
            policy: "enabled",
            keys: [KEY],
            webhook: {
                endpoint: STORED.webhook.endpoint,
                issuer: STORED.webhook.issuer,
                audience: STORED.webhook.audience,
            },
        })
    })

    it("keeps a stored empty list of codes, with which no 401 is retried", () => {
        const stored = {...STORED, webhook: {...STORED.webhook, retryable_unauthorized_codes: []}}
        const form = formFromSettings(stored)
        expect(form.retriesNoUnauthorized).toBe(true)
        expect(settingsFromForm(form)).toEqual({settings: stored})

        const typed = settingsFromForm({...form, retryableUnauthorizedCodes: "clock_skew"})
        expect(typed.settings?.webhook.retryable_unauthorized_codes).toEqual(["clock_skew"])
    })

    it("trims the receiver fields", () => {
        const result = settingsFromForm({...FORM, endpoint: `  ${FORM.endpoint} `})
        expect(result.settings?.webhook.endpoint).toBe(FORM.endpoint)
    })

    it("keeps only the key fields the settings name", () => {
        const withPublicKey = {...KEY, public_key: "PEM", public_key_sha256: "abc"}
        const result = settingsFromForm({...FORM, keys: [withPublicKey]})
        expect(result.settings?.keys).toEqual([KEY])
    })

    it("keeps a disabled policy", () => {
        const result = settingsFromForm({...FORM, policy: ETenantVoteNotificationPolicy.DISABLED})
        expect(result.settings?.policy).toBe("disabled")
    })

    it.each(["endpoint", "issuer", "audience"] as const)("refuses a missing %s", (field) => {
        expect(settingsFromForm({...FORM, [field]: "  "})).toEqual({
            error: EVoteNotificationFormError.MISSING_RECEIVER,
        })
    })

    it.each(["-1", "1.5", "1e3", "abc", "10 s", "0", String(MIN_RETRY_WINDOW_SECS - 1)])(
        "refuses the retry window %p",
        (retryWindow) => {
            expect(settingsFromForm({...FORM, retryWindowSecs: retryWindow})).toEqual({
                error: EVoteNotificationFormError.INVALID_RETRY_WINDOW,
            })
        }
    )

    it.each([
        [ETenantVoteNotificationPolicy.ENABLED, MIN_RETRY_WINDOW_SECS],
        // A shorter one stored earlier does not stop turning them off.
        [ETenantVoteNotificationPolicy.DISABLED, 0],
    ])("accepts with the policy %p a retry window of %p seconds", (policy, seconds) => {
        const {settings} = settingsFromForm({...FORM, policy, retryWindowSecs: String(seconds)})
        expect(settings?.retry_window_secs).toBe(seconds)
    })
})

describe("isValidKid", () => {
    it.each(["k", "key-2026-01", "k_1.a", "k".repeat(MAX_KID_LENGTH)])("accepts %p", (kid) => {
        expect(isValidKid(kid)).toBe(true)
    })

    it.each(["", " ", "a b", "a/b", "clé", "k".repeat(MAX_KID_LENGTH + 1)])("refuses %p", (kid) => {
        expect(isValidKid(kid)).toBe(false)
    })
})

describe("localDateTimeToUtc", () => {
    it("gives the UTC time of a local time", () => {
        const local = "2026-03-01T10:30"
        expect(localDateTimeToUtc(local)).toBe(new Date(local).toISOString())
        expect(localDateTimeToUtc(local)).toMatch(/Z$/)
    })

    it.each(["", "  ", "tomorrow", "2026-13-45T99:99"])("gives nothing for %p", (value) => {
        expect(localDateTimeToUtc(value)).toBeUndefined()
    })

    it("reads back what toLocalDateTimeInput writes", () => {
        const date = new Date(2026, 0, 2, 3, 4)
        expect(toLocalDateTimeInput(date)).toBe("2026-01-02T03:04")
        expect(localDateTimeToUtc(toLocalDateTimeInput(date))).toBe(date.toISOString())
    })
})

describe("addKey", () => {
    it("appends a new key", () => {
        const added = {kid: "key-2", alg: "RS256", active_from: "2026-02-01T00:00:00Z"}
        expect(addKey([KEY], added)).toEqual([KEY, added])
    })

    it("replaces a key with the same ID and drops extra fields", () => {
        const replaced = {...KEY, active_from: "2027-01-01T00:00:00Z", public_key: "PEM"}
        expect(addKey([KEY], replaced)).toEqual([{...KEY, active_from: "2027-01-01T00:00:00Z"}])
    })
})

describe("mergePublicKeys", () => {
    const publicKey = {...KEY, public_key: "PEM", public_key_sha256: "abc"}

    it("adds new keys and replaces those with the same ID", () => {
        const other = {...publicKey, kid: "key-2"}
        const updated = {...publicKey, public_key_sha256: "def"}
        expect(mergePublicKeys([publicKey], [other, updated])).toEqual([updated, other])
    })

    it("keeps the current keys when none are added", () => {
        expect(mergePublicKeys([publicKey], [])).toEqual([publicKey])
    })
})

describe("file names", () => {
    it("names a public key after its ID", () => {
        expect(publicKeyFileName("key-2026-01")).toBe("key-2026-01.pub.pem")
    })

    it("names the reconciliation after its election event", () => {
        expect(reconciliationFileName("0b6e")).toBe("vote-notification-reconciliation-0b6e.jws")
    })
})
