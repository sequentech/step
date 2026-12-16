// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

interface CreatedPackage {
    error_msg?: string | null
    task_execution?: {id?: string | null} | null
}

/** What Create Transmission Package answered. */
export interface TransmissionPackageAnswer {
    create_transmission_package?: CreatedPackage | null
}

/**
 * The task to follow, or why there is none. The server refuses a package
 * for a Post the caller can't use with a generic message, and names the
 * missing MIRU fields of the live records only to a caller allowed that
 * Post; either way no task was started, so the caller must not wait for one.
 */
export type TransmissionPackageStart =
    | {started: true; taskId: string}
    | {started: false; reason: string | null}

export const transmissionPackageStart = (
    data: TransmissionPackageAnswer | null | undefined,
    errors?: ReadonlyArray<unknown> | null
): TransmissionPackageStart => {
    if (errors?.length) return {started: false, reason: null}
    const answer = data?.create_transmission_package
    const reason = answer?.error_msg?.trim()
    if (reason) return {started: false, reason}
    const taskId = answer?.task_execution?.id
    return taskId ? {started: true, taskId} : {started: false, reason: null}
}
