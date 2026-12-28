// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/** Which log a list, an entry popup or an export is about. */
export enum ELogScope {
    /** An election event's log. */
    EVENT = "event",
    /** The tenant log (Settings > Logs). */
    TENANT = "tenant",
}

/** One log: an election event's, by its id, or the tenant's. */
export type ILogTarget = {kind: ELogScope.EVENT; electionEventId: string} | {kind: ELogScope.TENANT}

/** The react-admin `meta` key that carries the scope to the data provider. */
export const LOG_SCOPE_META = "logScope"

/** The statement kinds the tenant log holds. */
export const TENANT_LOG_STATEMENT_KINDS = [
    "KeycloakUserEvent",
    "AdminChange",
    "TenantAdminAction",
    "KeycloakAdminEvent",
    "LogsExported",
    "LogWriterStarted",
    "LogWriterStopped",
    "AdminPublicKey",
] as const

/**
 * Every statement kind an election event's log can hold: the variants of the
 * backend's `StatementType`, in its order. Kinds removed from it years ago
 * are left out: nothing reads them any more.
 */
export const EVENT_LOG_STATEMENT_KINDS = [
    "Unknown",
    "CastVote",
    "CastVoteError",
    "ElectionPublish",
    "ElectionVotingPeriodOpen",
    "ElectionVotingPeriodClose",
    "ElectionVotingPeriodPause",
    "ElectionEventVotingPeriodOpen",
    "ElectionEventVotingPeriodClose",
    "ElectionEventVotingPeriodPause",
    "KeyGeneration",
    "KeyInsertionStart",
    "KeyInsertionCeremony",
    "TallyOpen",
    "TallyClose",
    "TallyResumedWithResolution",
    "TallyPausedPendingResolution",
    "TallyTieResolved",
    "TallyTieResolutionUpdated",
    "SendTemplate",
    "SendCommunications",
    "KeycloakUserEvent",
    "VoterPublicKey",
    "AdminPublicKey",
    "CertificateAuthEvent",
    "PhoneBlacklistUpdated",
    "ResultsPublicationAction",
    "ExternalApiRequest",
    "ExternalReconciliation",
    "BallotPublicationFailure",
    "ElectoralLogCheckpoint",
    "ElectoralLogContinuation",
    "MonitoringConfigChanged",
    "SigningRequestCreated",
    "SigningCertificateOpenFailed",
    "SigningRequestSigned",
    "SigningSignatureRefused",
    "SigningCertificateRegistered",
    "SigningHandover",
    "SigningRequestCancelled",
    "SigningRequestExpired",
    "SigningRequestCompleted",
    "SigningActionExecuted",
    "SigningRuleChanged",
    "SigningPermissionChanged",
    "SigningIssuerChanged",
    "SigningChecksChanged",
    "SigningCertificateRevoked",
    "SigningRequestsExported",
    "LifecycleWindowChanged",
    "ScheduleRecomputeApplied",
    "ScheduleImported",
    "ScheduledOutcomeChanged",
    "ElectionInitialized",
    "LockdownChanged",
    "ConfigurationPackageImported",
    "ReportGenerated",
    "ApprovalMatrixUpdated",
    "BallotBoxSealed",
    "BallotBoxSealFailed",
    "TallyBallotBoxVerified",
    "TallyBallotBoxRejected",
    "TenantLogOpened",
    "TenantAdminAction",
    "AdminChange",
    "KeycloakAdminEvent",
    "LogsExported",
    "LogWriterStarted",
    "LogWriterStopped",
    "TransmissionFileDownloaded",
    "VotersImported",
    "ReadinessVerified",
    "BallotReceived",
    "BallotAudited",
    "PseudonymResolved",
    "ForensicRead",
    "CastVoteSealKeyPublished",
    "BallotDatabaseSealed",
    "TallyTieResolutionsSuperseded",
] as const

/**
 * The event log's kinds whose name in the Statement kind filter also shows
 * the kind as the list prints it, so the entry is found by either.
 */
export const STATEMENT_KINDS_NAMED_WITH_THEIR_KIND: readonly string[] = ["SigningRequestSigned"]

/** A kind's option in the Statement kind filter: its translated `name`, and the kind if above. */
export const statementKindOptionName = (kind: string, name: string): string =>
    STATEMENT_KINDS_NAMED_WITH_THEIR_KIND.includes(kind) ? `${name} (${kind})` : name

export const LOG_EVENT_TYPES = ["USER", "SYSTEM"] as const
export const LOG_TYPES = ["INFO", "ERROR"] as const

export const LOG_FILTER_EVENT_TYPE = "event_type"
export const LOG_FILTER_LOG_TYPE = "log_type"
/** Entries whose message holds this reference code (such as a Scanovate attempt id). */
export const LOG_FILTER_REFERENCE = "reference"

/** Below this width of the list, Created starts hidden under Columns. */
export const LOG_LIST_WIDE = 1500
/** Below this width of the list, each entry is two lines. */
export const LOG_LIST_COMPACT = 1000

export enum ELogListLayout {
    WIDE = "wide",
    MEDIUM = "medium",
    COMPACT = "compact",
}

/** The layout of a list that is `width` pixels wide; wide until it is measured. */
export const logListLayout = (width: number | null): ELogListLayout => {
    if (width === null || width >= LOG_LIST_WIDE) return ELogListLayout.WIDE
    return width >= LOG_LIST_COMPACT ? ELogListLayout.MEDIUM : ELogListLayout.COMPACT
}
