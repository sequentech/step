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
}

export enum EShowCastVoteLogsPolicy {
    SHOW_LOGS_TAB = "show-logs-tab",
    HIDE_LOGS_TAB = "hide-logs-tab",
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

export enum EVoterCertificatePolicy {
    ENABLED = "enabled",
    DISABLED = "disabled",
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

export enum EResultsWebsiteLayout {
    BY_CONTEST = "by_contest",
    BY_AREA = "by_area",
}

export enum EResultsWebsiteContestTypeFilter {
    OPTIONAL = "optional",
    REQUIRED = "required",
}

export interface IResultsWebsitePolicy {
    status: EResultsWebsiteStatus
    access: EResultsWebsiteAccess
    visibility_scope: EResultsWebsiteVisibilityScope
    layout?: EResultsWebsiteLayout
    contest_type_annotation?: string
    contest_type_filter?: EResultsWebsiteContestTypeFilter
    last_area_level?: number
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

        const {
            status,
            access,
            visibility_scope: visibilityScope,
            layout,
            contest_type_annotation: contestTypeAnnotation,
            contest_type_filter: contestTypeFilter,
            last_area_level: lastAreaLevel,
        } = parsed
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

        return {
            status,
            access,
            visibility_scope: visibilityScope,
            ...(layout === EResultsWebsiteLayout.BY_AREA && {layout}),
            ...(typeof contestTypeAnnotation === "string" && {
                contest_type_annotation: contestTypeAnnotation,
            }),
            ...(contestTypeFilter === EResultsWebsiteContestTypeFilter.REQUIRED && {
                contest_type_filter: contestTypeFilter,
            }),
            ...(typeof lastAreaLevel === "number" && {last_area_level: lastAreaLevel}),
        }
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

/**
 * How an election event writes numbers such as vote counts and percentages,
 * named after its thousands separator, then its decimal separator. Mirrors the
 * Rust `NumberFormatPolicy`.
 */
export enum ENumberFormatPolicy {
    COMMA_PERIOD = "comma-period",
    PERIOD_COMMA = "period-comma",
    SPACE_COMMA = "space-comma",
    SPACE_PERIOD = "space-period",
    APOSTROPHE_PERIOD = "apostrophe-period",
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

/**
 * Whether anyone holding a Ballot ID can check, without logging in, that the
 * ballot is in the ballot box. Mirrors the Rust `PublicBallotLookupPolicy`.
 */
export enum EPublicBallotLookupPolicy {
    DISABLED = "disabled",
    ENABLED = "enabled",
}

/** A missing or unknown code reads as `DISABLED`. */
export const getPublicBallotLookupPolicy = (
    presentation?: IElectionEventPresentation | null
): EPublicBallotLookupPolicy =>
    presentation?.public_ballot_lookup_policy === EPublicBallotLookupPolicy.ENABLED
        ? EPublicBallotLookupPolicy.ENABLED
        : EPublicBallotLookupPolicy.DISABLED

/**
 * Whether, and how, the votes of an election event are notified to the
 * tenant's vote notification receiver. A vote is notified only when the
 * tenant's policy is enabled too. Mirrors the Rust `VoteNotificationPolicy`.
 */
export enum EVoteNotificationPolicy {
    DISABLED = "disabled",
    /** One notification per voter, once they have cast every ballot available to them. */
    ALL_BALLOTS_CAST = "all-ballots-cast",
    /** One notification per voter and election, when they cast a ballot in it. */
    EACH_ELECTION = "each-election",
}

const VOTE_NOTIFICATION_POLICIES: ReadonlyArray<string> = Object.values(EVoteNotificationPolicy)

/** A missing or unknown code reads as `DISABLED`. */
export const getVoteNotificationPolicy = (
    presentation?: IElectionEventPresentation | null
): EVoteNotificationPolicy => {
    const code = presentation?.vote_notification_policy
    return typeof code === "string" && VOTE_NOTIFICATION_POLICIES.includes(code)
        ? (code as EVoteNotificationPolicy)
        : EVoteNotificationPolicy.DISABLED
}

/**
 * Whether a voter who votes again is notified of again. Mirrors the Rust
 * `VoteNotificationRevotePolicy`.
 */
export enum EVoteNotificationRevotePolicy {
    FIRST_VOTE = "first-vote",
    EVERY_VOTE = "every-vote",
}

/** A missing or unknown code reads as `FIRST_VOTE`. */
export const getVoteNotificationRevotePolicy = (
    presentation?: IElectionEventPresentation | null
): EVoteNotificationRevotePolicy =>
    presentation?.vote_notification_revote_policy === EVoteNotificationRevotePolicy.EVERY_VOTE
        ? EVoteNotificationRevotePolicy.EVERY_VOTE
        : EVoteNotificationRevotePolicy.FIRST_VOTE

/**
 * Whether a tenant's votes are notified of at all, in its vote notification
 * settings. An election event notifies only when its own
 * `EVoteNotificationPolicy` is not disabled too.
 */
export enum ETenantVoteNotificationPolicy {
    DISABLED = "disabled",
    ENABLED = "enabled",
}

export interface IElectionEventPresentation {
    i18n?: Record<string, Record<string, string>>
    materials?: IElectionEventMaterials
    language_conf?: ILanguageConf
    logo_url?: string
    redirect_finish_url?: string
    kiosk_redirect_finish_url?: string
    css?: string
    skip_election_list?: boolean
    show_user_profile?: boolean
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
    /**
     * An `ENumberFormatPolicy` code. Events saved before the policy existed
     * have none, or `null`, and an event from a newer version can name a code
     * this version doesn't know. Read it with `resolveNumberFormatPolicy`.
     */
    number_format_policy?: string | null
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
    /**
     * An `EPublicBallotLookupPolicy` code. Read it with
     * `getPublicBallotLookupPolicy`.
     */
    public_ballot_lookup_policy?: string | null
    /**
     * An `EVoteNotificationPolicy` code. Read it with
     * `getVoteNotificationPolicy`.
     */
    vote_notification_policy?: string | null
    /**
     * An `EVoteNotificationRevotePolicy` code. Read it with
     * `getVoteNotificationRevotePolicy`.
     */
    vote_notification_revote_policy?: string | null
}
