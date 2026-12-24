// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETaskExecutionStatus} from "@sequentech/ui-core"

jest.mock("@sequentech/ui-core", () => jest.requireActual("../../../ui-core/src/types/CoreTypes"))
import {
    ETaskProgressState,
    getLastTaskLog,
    getProgressAgeMs,
    getTaskProgressState,
    parseTaskProgress,
    STALE_PROGRESS_MS,
} from "./taskProgress"

const progress = {percentage: 47, updated_at: "2026-12-23T10:00:00Z"}

describe("parseTaskProgress", () => {
    it("reads what a worker writes", () => {
        const written = {
            percentage: 47,
            message: {key: "ballotPublication.uploading", text: "Uploading ballot files"},
            unit: "files",
            done: 38400,
            total: 154000,
            updated_at: "2026-12-23T10:00:00Z",
        }

        expect(parseTaskProgress(written)).toEqual(written)
    })

    it.each([null, undefined, "47", 47, []])("ignores %p", (value) => {
        expect(parseTaskProgress(value)).toBeUndefined()
    })

    it("leaves out malformed fields and keeps the percentage in range", () => {
        expect(
            parseTaskProgress({percentage: 140.5, message: "text", done: -1, total: "9", unit: 3})
        ).toEqual({percentage: 100, message: {}})
    })
})

describe("getTaskProgressState", () => {
    it.each([
        [ETaskExecutionStatus.IN_PROGRESS, progress, 0, ETaskProgressState.RUNNING],
        [ETaskExecutionStatus.STARTED, progress, undefined, ETaskProgressState.RUNNING],
        [
            ETaskExecutionStatus.IN_PROGRESS,
            progress,
            STALE_PROGRESS_MS - 1,
            ETaskProgressState.RUNNING,
        ],
        [ETaskExecutionStatus.IN_PROGRESS, progress, STALE_PROGRESS_MS, ETaskProgressState.STALE],
        [ETaskExecutionStatus.IN_PROGRESS, undefined, undefined, ETaskProgressState.UNREPORTED],
        [ETaskExecutionStatus.FAILED, progress, STALE_PROGRESS_MS, ETaskProgressState.FAILED],
        [ETaskExecutionStatus.FAILED, undefined, undefined, ETaskProgressState.NONE],
        [ETaskExecutionStatus.SUCCESS, progress, 0, ETaskProgressState.NONE],
        [ETaskExecutionStatus.CANCELLED, progress, 0, ETaskProgressState.NONE],
    ])("%s with %p, %p ms old, is %s", (status, value, age, expected) => {
        expect(getTaskProgressState(status, value, age)).toBe(expected)
    })
})

describe("getProgressAgeMs", () => {
    const updatedAt = "2026-12-23T10:00:00Z"
    const now = Date.parse("2026-12-23T10:05:00Z")

    it("measures from the task's own time until a change is seen here", () => {
        expect(getProgressAgeMs(updatedAt, undefined, now)).toBe(5 * 60 * 1000)
        expect(getProgressAgeMs(updatedAt, now - 1000, now)).toBe(1000)
    })

    it("is never negative when the browser's clock is behind", () => {
        expect(getProgressAgeMs(updatedAt, undefined, now - 10 * 60 * 1000)).toBe(0)
    })

    it.each([undefined, "yesterday"])("is unknown for %p", (value) => {
        expect(getProgressAgeMs(value, undefined, now)).toBeUndefined()
    })
})

describe("getLastTaskLog", () => {
    it("returns the last line's text", () => {
        expect(getLastTaskLog([{log_text: "Task started"}, {log_text: "No space left"}])).toBe(
            "No space left"
        )
    })

    it.each([undefined, null, [], [{}]])("has nothing to say about %p", (logs) => {
        expect(getLastTaskLog(logs)).toBeUndefined()
    })
})
