// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETenantVoteNotificationPolicy} from "@sequentech/ui-core"
import {
    EVoteNotificationFormError,
    IVoteNotificationForm,
    IVoteNotificationKeyConfig,
    IVoteNotificationPublicKey,
    IVoteNotificationSettings,
    IVoteNotificationWebhook,
    VoteNotificationSettingsResult,
} from "./types"

/** Longest key ID the platform accepts. */
export const MAX_KID_LENGTH = 64

/** Shortest retry window the platform turns notifications on with. */
export const MIN_RETRY_WINDOW_SECS = 300

const KID_PATTERN = /^[A-Za-z0-9._-]+$/
const CODES_SEPARATOR = /[,\n]/
const WHOLE_NUMBER = /^\d+$/
const PEM_EXTENSION = ".pub.pem"
const RECONCILIATION_PREFIX = "vote-notification-reconciliation-"
const RECONCILIATION_EXTENSION = ".jws"

export const EMPTY_VOTE_NOTIFICATION_FORM: IVoteNotificationForm = {
    policy: ETenantVoteNotificationPolicy.DISABLED,
    retryWindowSecs: "",
    keys: [],
    endpoint: "",
    issuer: "",
    audience: "",
    retryableUnauthorizedCodes: "",
    retriesNoUnauthorized: false,
    trustedCertificates: "",
}

type JsonObject = Record<string, unknown>

const asObject = (value: unknown): JsonObject | undefined =>
    typeof value === "object" && value !== null && !Array.isArray(value)
        ? (value as JsonObject)
        : undefined

const asString = (value: unknown): string => (typeof value === "string" ? value : "")

const readSettingsObject = (settings: unknown): JsonObject | undefined => {
    if (typeof settings !== "string") {
        return asObject(settings)
    }
    try {
        return asObject(JSON.parse(settings))
    } catch {
        return undefined
    }
}

const readKeys = (value: unknown): IVoteNotificationKeyConfig[] =>
    Array.isArray(value)
        ? value
              .map(asObject)
              .filter((key): key is JsonObject => key !== undefined)
              .map((key) => ({
                  kid: asString(key.kid),
                  alg: asString(key.alg),
                  active_from: asString(key.active_from),
              }))
              .filter((key) => key.kid !== "")
        : []

/** A missing or unknown code reads as `DISABLED`. */
export const readTenantVoteNotificationPolicy = (value: unknown): ETenantVoteNotificationPolicy =>
    value === ETenantVoteNotificationPolicy.ENABLED
        ? ETenantVoteNotificationPolicy.ENABLED
        : ETenantVoteNotificationPolicy.DISABLED

/** The form for stored settings, which can be missing, partial or JSON in a string. */
export const formFromSettings = (settings: unknown): IVoteNotificationForm => {
    const object = readSettingsObject(settings)
    if (!object) {
        return {...EMPTY_VOTE_NOTIFICATION_FORM}
    }
    const webhook = asObject(object.webhook) ?? {}
    const storedCodes = webhook.retryable_unauthorized_codes
    const codes = Array.isArray(storedCodes)
        ? storedCodes.map(asString).filter((code) => code !== "")
        : []
    return {
        policy: readTenantVoteNotificationPolicy(object.policy),
        retryWindowSecs:
            typeof object.retry_window_secs === "number" ? String(object.retry_window_secs) : "",
        keys: readKeys(object.keys),
        endpoint: asString(webhook.endpoint),
        issuer: asString(webhook.issuer),
        audience: asString(webhook.audience),
        retryableUnauthorizedCodes: codes.join("\n"),
        retriesNoUnauthorized: Array.isArray(storedCodes) && storedCodes.length === 0,
        trustedCertificates: asString(webhook.trusted_certificates),
    }
}

/** The codes of a comma- or line-separated text, without blanks or repeats. */
export const parseCodes = (text: string): string[] => {
    const codes = text
        .split(CODES_SEPARATOR)
        .map((code) => code.trim())
        .filter((code) => code !== "")
    return Array.from(new Set(codes))
}

/** The settings the form gives, or why it gives none. */
export const settingsFromForm = (form: IVoteNotificationForm): VoteNotificationSettingsResult => {
    const endpoint = form.endpoint.trim()
    const issuer = form.issuer.trim()
    const audience = form.audience.trim()
    if (!endpoint || !issuer || !audience) {
        return {error: EVoteNotificationFormError.MISSING_RECEIVER}
    }

    const retryWindow = form.retryWindowSecs.trim()
    const minRetryWindow =
        form.policy === ETenantVoteNotificationPolicy.ENABLED ? MIN_RETRY_WINDOW_SECS : 0
    if (
        retryWindow !== "" &&
        !(WHOLE_NUMBER.test(retryWindow) && Number(retryWindow) >= minRetryWindow)
    ) {
        return {error: EVoteNotificationFormError.INVALID_RETRY_WINDOW}
    }

    const webhook: IVoteNotificationWebhook = {endpoint, issuer, audience}
    const codes = parseCodes(form.retryableUnauthorizedCodes)
    if (codes.length > 0 || form.retriesNoUnauthorized) {
        webhook.retryable_unauthorized_codes = codes
    }
    const certificates = form.trustedCertificates.trim()
    if (certificates !== "") {
        webhook.trusted_certificates = certificates
    }

    const settings: IVoteNotificationSettings = {
        policy: form.policy,
        keys: form.keys.map(({kid, alg, active_from}) => ({kid, alg, active_from})),
        webhook,
    }
    if (retryWindow !== "") {
        settings.retry_window_secs = Number(retryWindow)
    }
    return {settings}
}

/** Whether a key ID can name a secret and travel in a signature header. */
export const isValidKid = (kid: string): boolean =>
    kid.length > 0 && kid.length <= MAX_KID_LENGTH && KID_PATTERN.test(kid)

/** The RFC 3339 UTC time of a `datetime-local` input value, or nothing if it is not a time. */
export const localDateTimeToUtc = (value: string): string | undefined => {
    if (value.trim() === "") {
        return undefined
    }
    const date = new Date(value)
    return Number.isNaN(date.getTime()) ? undefined : date.toISOString()
}

const pad = (value: number): string => String(value).padStart(2, "0")

/** A `datetime-local` input value for a time, in the browser's time zone. */
export const toLocalDateTimeInput = (date: Date): string =>
    `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(
        date.getHours()
    )}:${pad(date.getMinutes())}`

/** Adds an imported key to the form's keys, replacing an entry with the same ID. */
export const addKey = (
    keys: IVoteNotificationKeyConfig[],
    key: IVoteNotificationKeyConfig
): IVoteNotificationKeyConfig[] => [
    ...keys.filter((existing) => existing.kid !== key.kid),
    {kid: key.kid, alg: key.alg, active_from: key.active_from},
]

/** Merges public keys by key ID, the later ones winning. */
export const mergePublicKeys = (
    current: IVoteNotificationPublicKey[],
    added: IVoteNotificationPublicKey[]
): IVoteNotificationPublicKey[] => {
    const byKid = new Map(current.map((key) => [key.kid, key]))
    added.forEach((key) => byKid.set(key.kid, key))
    return Array.from(byKid.values())
}

export const publicKeyFileName = (kid: string): string => `${kid}${PEM_EXTENSION}`

export const reconciliationFileName = (electionEventId: string): string =>
    `${RECONCILIATION_PREFIX}${electionEventId}${RECONCILIATION_EXTENSION}`
