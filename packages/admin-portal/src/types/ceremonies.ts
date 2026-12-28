// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

export enum IExecutionStatus {
    NOT_STARTED = "NOT_STARTED",
    IN_PROCESS = "IN_PROCESS",
    SUCCESS = "SUCCESS",
    CANCELLED = "CANCELLED",
}

export interface ILog {
    created_date: string
    log_text: string
}

export enum ITrusteeStatus {
    WAITING = "WAITING",
    KEY_GENERATED = "KEY_GENERATED",
    CUSTODY_REQUEST_RETRIEVED = "CUSTODY_REQUEST_RETRIEVED",
    CUSTODY_CONFIRMED = "CUSTODY_CONFIRMED",
    HALTED = "HALTED",
}

/** Where a trustee's keys are kept. A ceremony that doesn't say keeps them self-held. */
export enum ETrusteeKeysCustody {
    /** The trustee's server keeps its keys itself. */
    SELF_HELD = "SELF_HELD",
    /** The trustee's keys are sealed by the platform's HSM, and the member keeps the file. */
    HSM_SEALED = "HSM_SEALED",
}

export interface ITrustee {
    name: string
    status: ITrusteeStatus
    keys_custody?: ETrusteeKeysCustody
}

export interface ICeremonyStatus {
    stop_date?: string
    public_key: string
    logs: Array<ILog>
    trustees: Array<ITrustee>
}

export enum ITallyExecutionStatus {
    NOT_STARTED = "NOT_STARTED",
    STARTED = "STARTED",
    CONNECTED = "CONNECTED",
    IN_PROGRESS = "IN_PROGRESS",
    AWAITING_INPUT = "AWAITING_INPUT",
    SUCCESS = "SUCCESS",
    FAILED = "FAILED",
    CANCELLED = "CANCELLED",
}

export enum ITallyTrusteeStatus {
    WAITING = "WAITING",
    CUSTODY_CONFIRMED = "CUSTODY_CONFIRMED",
    HALTED = "HALTED",
}

export enum ETallyKeyRestoreEligibility {
    ALLOWED = "ALLOWED",
    DENIED = "DENIED",
}

export interface ITallyTrustee {
    name: string
    status: ITallyTrusteeStatus
}

export enum ITallyElectionStatus {
    WAITING = "WAITING",
    MIXING = "MIXING",
    DECRYPTING = "DECRYPTING",
    SUCCESS = "SUCCESS",
    ERROR = "ERROR",
}

export interface ITallyElection {
    election_id: string
    status: ITallyElectionStatus
    progress: number
}

export enum ETallyFailureReason {
    BOARD_CONFIGURATION_MISMATCH = "BOARD_CONFIGURATION_MISMATCH",
    INVALID_BOARD_CONTENT = "INVALID_BOARD_CONTENT",
    TRUSTEE_HALTED = "TRUSTEE_HALTED",
    SEALED_BALLOTS_REFUSED = "SEALED_BALLOTS_REFUSED",
}

export interface ITallyFailure {
    reason: ETallyFailureReason
    detail: string
    failed_at: string
}

export interface ITallyCeremonyStatus {
    stop_date?: string
    failure?: ITallyFailure | null
    logs: Array<ILog>
    trustees: Array<ITallyTrustee>
    quorum?: string[] | null
    elections_status: Array<ITallyElection>
}

export enum ETallyType {
    ELECTORAL_RESULTS = "ELECTORAL_RESULTS",
    INITIALIZATION_REPORT = "INITIALIZATION_REPORT",
}

export enum ETallyTypeCssClass {
    ELECTORAL_RESULTS = "electoral-results",
    INITIALIZATION_REPORT = "init-report",
}

export enum CreateKeysError {
    PERMISSION_LABELS = "permission-labels",
    ALL_ELECTIONS_WITH_PERMISSION_LABELS = "all-elections-permission-labels",
    // Retryable: nothing was created.
    TRUSTEE_RUNNER_NOT_REGISTERED = "trustee-runner-not-registered",
    TENANT_RESETTING = "tenant-resetting",
}
