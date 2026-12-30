// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETenantVoteNotificationPolicy} from "@sequentech/ui-core"

/** The signing algorithms the platform accepts. Mirrors the Rust `KeyAlgorithm`. */
export enum EVoteNotificationKeyAlgorithm {
    RS256 = "RS256",
}

/** A key as the tenant's settings name it. */
export interface IVoteNotificationKeyConfig {
    kid: string
    alg: string
    active_from: string
}

export interface IVoteNotificationPublicKey extends IVoteNotificationKeyConfig {
    public_key: string
    public_key_sha256: string
}

export interface IVoteNotificationWebhook {
    endpoint: string
    issuer: string
    audience: string
    retryable_unauthorized_codes?: string[]
    trusted_certificates?: string
}

/** The settings as `save_vote_notification_settings` takes them. */
export interface IVoteNotificationSettings {
    policy: ETenantVoteNotificationPolicy
    retry_window_secs?: number
    keys: IVoteNotificationKeyConfig[]
    webhook: IVoteNotificationWebhook
}

export interface IVoteNotificationSettingsOutput {
    settings?: unknown
    keys: IVoteNotificationPublicKey[]
}

export interface IGetVoteNotificationSettingsResult {
    vote_notification_settings?: IVoteNotificationSettingsOutput | null
}

export interface ISaveVoteNotificationSettingsResult {
    save_vote_notification_settings?: IVoteNotificationSettingsOutput | null
}

export interface IImportVoteNotificationKeyResult {
    import_vote_notification_key?: IVoteNotificationPublicKey | null
}

export interface IVoteNotificationStatus {
    pending: number
    delivered: number
    failed: number
    expired: number
    not_due: number
    off: number
    oldest_pending?: string | null
}

export interface IGetVoteNotificationStatusResult {
    vote_notification_status?: IVoteNotificationStatus | null
}

export interface IResendVoteNotificationsResult {
    resend_vote_notifications?: {task_execution: {id: string}} | null
}

export interface IGetVoteNotificationReconciliationResult {
    vote_notification_reconciliation?: {document: string} | null
}

/** What the settings form edits; numbers and lists are kept as typed. */
export interface IVoteNotificationForm {
    policy: ETenantVoteNotificationPolicy
    retryWindowSecs: string
    keys: IVoteNotificationKeyConfig[]
    endpoint: string
    issuer: string
    audience: string
    retryableUnauthorizedCodes: string
    /** The stored list of codes is empty: no `401` is retried while the field is left empty. */
    retriesNoUnauthorized: boolean
    trustedCertificates: string
}

export enum EVoteNotificationFormError {
    MISSING_RECEIVER = "missingReceiver",
    INVALID_RETRY_WINDOW = "invalidRetryWindow",
}

export type VoteNotificationSettingsResult =
    | {settings: IVoteNotificationSettings; error?: undefined}
    | {settings?: undefined; error: EVoteNotificationFormError}
