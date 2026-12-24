// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETaskExecutionStatus} from "@sequentech/ui-core"

/** What a task's row says about its progress. Workers write it, so every field is optional. */
export interface ITaskProgress {
    /** 0-100, absent when the total is not known. */
    percentage?: number
    message?: {
        /** Translation key under `tasksScreen.progress`. */
        key?: string
        /** English text, for keys this portal does not know. */
        text?: string
    }
    /** Translation key under `tasksScreen.progress.units`. */
    unit?: string
    done?: number
    total?: number
    updated_at?: string
}

export enum ETaskProgressState {
    /** The task finished, or failed before reporting anything. */
    NONE = "NONE",
    /** Running, but this type of task does not report progress. */
    UNREPORTED = "UNREPORTED",
    RUNNING = "RUNNING",
    /** Running, but nothing new arrived for a while: it may be stuck. */
    STALE = "STALE",
    /** The task failed: its last progress shows where it stopped. */
    FAILED = "FAILED",
}

const MS_PER_MINUTE = 60 * 1000

export const STALE_PROGRESS_MS = 2 * MS_PER_MINUTE

const isObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const asText = (value: unknown): string | undefined =>
    typeof value === "string" && value.length > 0 ? value : undefined

const asCount = (value: unknown): number | undefined =>
    typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined

/** Reads the `progress` column, leaving out whatever is missing or malformed. */
export const parseTaskProgress = (value: unknown): ITaskProgress | undefined => {
    if (!isObject(value)) {
        return undefined
    }
    const message = isObject(value.message) ? value.message : {}
    const percentage = asCount(value.percentage)

    return {
        percentage: percentage === undefined ? undefined : Math.min(Math.floor(percentage), 100),
        message: {key: asText(message.key), text: asText(message.text)},
        unit: asText(value.unit),
        done: asCount(value.done),
        total: asCount(value.total),
        updated_at: asText(value.updated_at),
    }
}

export const isTaskRunning = (status: unknown): boolean =>
    status === ETaskExecutionStatus.STARTED || status === ETaskExecutionStatus.IN_PROGRESS

export const getTaskProgressState = (
    status: unknown,
    progress: ITaskProgress | undefined,
    ageMs: number | undefined
): ETaskProgressState => {
    if (status === ETaskExecutionStatus.FAILED) {
        return progress ? ETaskProgressState.FAILED : ETaskProgressState.NONE
    }
    if (!isTaskRunning(status)) {
        return ETaskProgressState.NONE
    }
    if (!progress) {
        return ETaskProgressState.UNREPORTED
    }
    return ageMs !== undefined && ageMs >= STALE_PROGRESS_MS
        ? ETaskProgressState.STALE
        : ETaskProgressState.RUNNING
}

/**
 * How long ago the progress changed. The browser's clock may be wrong, so when the
 * change was seen here (`changedAtMs`) that moment counts, and not `updated_at`.
 */
export const getProgressAgeMs = (
    updatedAt: string | undefined,
    changedAtMs: number | undefined,
    nowMs: number
): number | undefined => {
    const since = changedAtMs ?? (updatedAt ? Date.parse(updatedAt) : NaN)

    return Number.isNaN(since) ? undefined : Math.max(0, nowMs - since)
}

export const toWholeMinutes = (ageMs: number): number => Math.floor(ageMs / MS_PER_MINUTE)

/** The text of the last log line, which is the reason when the task failed. */
export const getLastTaskLog = (logs: unknown): string | undefined => {
    const last: unknown = Array.isArray(logs) ? logs[logs.length - 1] : undefined

    return isObject(last) ? asText(last.log_text) : undefined
}
