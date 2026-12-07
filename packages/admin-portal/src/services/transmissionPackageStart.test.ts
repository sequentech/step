// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {transmissionPackageStart} from "./transmissionPackageStart"

const answer = (errorMsg: string | null, taskId: string | null) => ({
    create_transmission_package: {
        error_msg: errorMsg,
        task_execution: taskId ? {id: taskId} : null,
    },
})

test("a started package gives its task to follow", () => {
    expect(transmissionPackageStart(answer(null, "task-1"))).toEqual({
        started: true,
        taskId: "task-1",
    })
})

test("a refusal with the live records' problems starts nothing", () => {
    const reason = "election (post-a): has no MIRU annotations"
    expect(transmissionPackageStart(answer(reason, null))).toEqual({started: false, reason})
    // An error message wins even if a task came back.
    expect(transmissionPackageStart(answer(reason, "task-1"))).toEqual({started: false, reason})
})

test("no task, an empty answer or GraphQL errors start nothing", () => {
    expect(transmissionPackageStart(answer(null, null))).toEqual({started: false, reason: null})
    expect(transmissionPackageStart(answer("  ", null))).toEqual({started: false, reason: null})
    expect(transmissionPackageStart(undefined)).toEqual({started: false, reason: null})
    expect(transmissionPackageStart(answer(null, "task-1"), [new Error("denied")])).toEqual({
        started: false,
        reason: null,
    })
})
