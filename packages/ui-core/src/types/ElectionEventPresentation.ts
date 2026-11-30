// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {IVotingPortalCountdownPolicy} from "./CoreTypes"
import {ILanguageConf} from "./LanguageConf"

export enum ESupportMaterialsPolicy {
    OFF = "off",
    OPTIONAL = "optional",
    MANDATORY_FOR_VOTING = "mandatory_for_voting",
}

export interface IElectionEventMaterials {
    policy?: ESupportMaterialsPolicy
}

/** Mirrors `ElectionEventMaterials::effective_policy` in `sequent-core`. */
export const getEffectiveSupportMaterialsPolicy = (
    materials?: IElectionEventMaterials
): ESupportMaterialsPolicy => {
    return materials?.policy ?? ESupportMaterialsPolicy.OFF
}

export interface ICustomUrls {
    login?: string
    enrollment?: string
    saml?: string
}

export enum EVoterSigningPolicy {
    NO_SIGNATURE = "no-signature",
    WITH_SIGNATURE = "with-signature",
    WITH_CREDENTIAL = "with-credential",
}

export enum EReceiptsPolicy {
    DISABLED = "disabled",
    SIGNED_BY_BALLOT_BOX = "signed-by-ballot-box",
}

export enum EShowCastVoteLogsPolicy {
    SHOW_LOGS_TAB = "show-logs-tab",
    HIDE_LOGS_TAB = "hide-logs-tab",
}

export enum EChecksPeriodPolicy {
    UNLIMITED = "unlimited",
    UNTIL_DATE = "until-date",
}

export interface IReceiptsPresentation {
    policy?: EReceiptsPolicy
    checks_period_policy?: EChecksPeriodPolicy
    checks_available_until?: string
}

export enum ElectionsOrder {
    RANDOM = "random",
    CUSTOM = "custom",
    ALPHABETICAL = "alphabetical",
}

export enum KeysCeremonyPolicy {
    ELECTION_EVENT,
    ELECTION,
}

export interface IActiveTemplateIds {
    manual_verification?: string
}

export enum EElectionEventLockedDown {
    LOCKED_DOWN = "locked-down",
    NOT_LOCKED_DOWN = "not-locked-down",
}

/** Integrity required for voter-file imports; absent preserves legacy behavior. */
export enum EFileIntegrityPolicy {
    OPTIONAL = "OPTIONAL",
    REQUIRED_SHA256 = "REQUIRED_SHA256",
}

/** Whether each ballot box is sealed when voting closes (VOTE-FREEZE). Sealing is the default. Locked once voting has opened. */
export enum EBallotBoxSealPolicy {
    DO_NOT_SEAL = "do-not-seal",
    SEAL_AT_CLOSE = "seal-at-close",
}

/**
 * Who can download a sealed ballot box's seal record (VOTE-FREEZE): Restricted
 * (the default) keeps it a private event document for administrators; Public
 * puts it in the public bucket. Locked once voting has opened on a
 * seal-at-close event.
 */
export enum EBallotBoxSealRecordPolicy {
    RESTRICTED = "restricted",
    PUBLIC = "public",
}

export enum EElectionEventDecodedBallots {
    INCLUDED = "included",
    NOT_INCLUDED = "not-included",
}

export enum EElectionEventContestEncryptionPolicy {
    MULTIPLE_CONTESTS = "multiple-contests",
    SINGLE_CONTEST = "single-contest",
}

export enum EElectionEventPublishPolicy {
    ALWAYS = "always",
    AFTER_LOCKDOWN = "after-lockdown",
}

export enum EElectionEventEnrollment {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EElectionEventOTP {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EElectionEventCeremoniesPolicy {
    MANUAL_CEREMONIES = "manual-ceremonies",
    AUTOMATED_CEREMONIES = "automated-ceremonies",
}

export enum EElectionEventAutomaticRecountPolicy {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EElectionEventWeightedVotingPolicy {
    AREAS_WEIGHTED_VOTING = "areas-weighted-voting",
    DISABLED_WEIGHTED_VOTING = "disabled-weighted-voting",
    VOTERS_WEIGHTED_VOTING = "voters-weighted-voting",
}

export enum EElectionEventDelegatedVotingPolicy {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EElectionEventBatchAnonymityPolicy {
    WARN = "warn",
    REFUSE = "refuse",
}

export enum EVoterCertificatePolicy {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EVoterAccessibilitySettingsPolicy {
    DISABLED = "disabled",
    ENABLED = "enabled",
}

export enum EAudioInstructionsPolicy {
    DISABLED = "disabled",
    RECORDED = "recorded",
    RECORDED_OR_SYNTHESIZED = "recorded-or-synthesized",
}

export enum EResultsWebsiteStatus {
    ENABLED = "enabled",
    DISABLED = "disabled",
}

export enum EResultsWebsiteAccess {
    PUBLIC = "public",
    AUTHENTICATED = "authenticated",
}

export enum EResultsWebsiteVisibilityScope {
    FULL_EVENT = "full_event",
    AREA_BASED = "area_based",
}

export enum EResultsRouteScope {
    EVENT = "event",
    ELECTION = "election",
}

export enum EResultsPublicationStatus {
    PUBLISHING = "Publishing",
    PUBLISHED = "Published",
    FAILED = "Failed",
    REVOKED = "Revoked",
    SUPERSEDED = "Superseded",
}

export interface IResultsWebsitePolicy {
    status: EResultsWebsiteStatus
    access: EResultsWebsiteAccess
    visibility_scope: EResultsWebsiteVisibilityScope
}

export const defaultResultsWebsitePolicy = (): IResultsWebsitePolicy => ({
    status: EResultsWebsiteStatus.DISABLED,
    access: EResultsWebsiteAccess.PUBLIC,
    visibility_scope: EResultsWebsiteVisibilityScope.FULL_EVENT,
})

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

export const parseResultsWebsitePolicy = (value: unknown): IResultsWebsitePolicy | undefined => {
    try {
        const parsed: unknown = typeof value === "string" ? JSON.parse(value) : value
        if (!isRecord(parsed)) return undefined

        const {status, access, visibility_scope: visibilityScope} = parsed
        if (status !== EResultsWebsiteStatus.ENABLED && status !== EResultsWebsiteStatus.DISABLED) {
            return undefined
        }
        if (
            access !== EResultsWebsiteAccess.PUBLIC &&
            access !== EResultsWebsiteAccess.AUTHENTICATED
        ) {
            return undefined
        }
        if (
            visibilityScope !== EResultsWebsiteVisibilityScope.FULL_EVENT &&
            visibilityScope !== EResultsWebsiteVisibilityScope.AREA_BASED
        ) {
            return undefined
        }

        return {status, access, visibility_scope: visibilityScope}
    } catch {
        return undefined
    }
}
export enum EVotingPortalDateTimeFormat {
    LEGACY_GB_24H = "legacy-gb-24h",
    ISO_LOCAL = "iso-local",
    US_12H = "us-12h",
    LOCALE_MEDIUM = "locale-medium",
    DATE_ONLY = "date-only",
    CUSTOM = "custom",
}

/**
 * The `CUSTOM` policy carries the operator-supplied pattern inline, mirroring the
 * Rust `VotingPortalDateTimeFormat::Custom(String)` variant. Stored in the same
 * `voting_portal_datetime_format` field as `{custom: "<pattern>"}`; presets remain
 * plain strings.
 */
export interface IVotingPortalCustomDateTimeFormat {
    custom: string
}

export type VotingPortalDateTimeFormat =
    | EVotingPortalDateTimeFormat
    | IVotingPortalCustomDateTimeFormat

export enum EBallotIdentity {
    PSEUDONYM = "pseudonym",
    VOTER_ID = "voter-id",
}

export enum ENetworkDataPolicy {
    FORENSIC_STORE = "forensic-store",
    DO_NOT_STORE = "do-not-store",
}

/**
 * Whether the pages a voter sees carry the platform's own branding: its logo
 * and favicon where the election event sets none, the "powered by" footer and
 * the version label. Mirrors the Rust `PlatformBrandingPolicy`.
 */
export enum EPlatformBrandingPolicy {
    SHOW = "show",
    HIDE = "hide",
}

export interface IElectionEventPresentation {
    /** Immutable identity mode; absent on historical events. */
    ballot_identity?: EBallotIdentity
    network_data_policy?: ENetworkDataPolicy
    i18n?: Record<string, Record<string, string>>
    materials?: IElectionEventMaterials
    language_conf?: ILanguageConf
    logo_url?: string
    redirect_finish_url?: string
    kiosk_redirect_finish_url?: string
    css?: string
    skip_election_list?: boolean
    show_user_profile?: boolean
    show_cast_vote_logs?: EShowCastVoteLogsPolicy
    elections_order?: ElectionsOrder
    voting_portal_countdown_policy?: IVotingPortalCountdownPolicy
    custom_urls?: ICustomUrls
    keys_ceremony_policy?: KeysCeremonyPolicy
    locked_down?: EElectionEventLockedDown
    contest_encryption_policy?: EElectionEventContestEncryptionPolicy
    decoded_ballot_inclusion_policy?: EElectionEventDecodedBallots
    publish_policy?: EElectionEventPublishPolicy
    enrollment?: EElectionEventEnrollment
    otp?: EElectionEventOTP
    ceremonies_policy?: EElectionEventCeremoniesPolicy
    automatic_recount_policy?: EElectionEventAutomaticRecountPolicy
    weighted_voting_policy?: EElectionEventWeightedVotingPolicy
    voter_signing_policy?: EVoterSigningPolicy
    voter_certificate_policy?: EVoterCertificatePolicy
    results_website?: string
    delegated_voting_policy: EElectionEventDelegatedVotingPolicy
    voting_portal_datetime_format?: VotingPortalDateTimeFormat
    batch_anonymity_policy?: EElectionEventBatchAnonymityPolicy
    receipts?: IReceiptsPresentation
    voter_accessibility_settings_policy?: EVoterAccessibilitySettingsPolicy
    audio_instructions_policy?: EAudioInstructionsPolicy
    /** Configured timezones and the primary one (VOTE-LIFECYCLE). */
    timezones?: IElectionEventTimeZones
    /** Lifecycle decisions that are part of the (signed) configuration. */
    lifecycle_policies?: ILifecyclePolicies
    /** Unset preserves optional integrity checks for legacy imports. */
    file_integrity_policy?: EFileIntegrityPolicy
    /** Unset means seal-at-close (VOTE-FREEZE). */
    ballot_box_seal_policy?: EBallotBoxSealPolicy
    /** Unset means restricted (VOTE-FREEZE). */
    ballot_box_seal_record_policy?: EBallotBoxSealRecordPolicy
    /** The browser tab's icon for the event's voter pages. */
    favicon_url?: string | null
    /** The browser tab's title for the event's voter pages. */
    page_title?: string | null
    /**
     * An `EPlatformBrandingPolicy` code. Events saved before the policy
     * existed have none, which reads as `SHOW`, as does a code this version
     * doesn't know.
     */
    platform_branding_policy?: string | null
}

/** Which timezone the Logs tab and log exports show. */
export enum ELogTimeZonePolicy {
    PRIMARY = "primary",
    ELECTION = "election",
}

/** IANA zone names in tzdata canonical form (Asia/Kolkata, not Asia/Calcutta). */
export interface IElectionEventTimeZones {
    /** At least one; elections choose theirs from this list. */
    configured: Array<string>
    /** One of `configured`. */
    primary: string
    logs?: ELogTimeZonePolicy
}

export enum EInitializationScope {
    POST = "post",
    EVENT = "event",
    POST_AND_COUNTRY = "post-and-country",
}

export enum EUnsignedScheduledClosePolicy {
    REFUSE = "refuse",
    RUN_AS_SYSTEM = "run-as-system",
}

export interface ILifecyclePolicies {
    initialization_scope?: EInitializationScope
    unsigned_scheduled_close?: EUnsignedScheduledClosePolicy
}
