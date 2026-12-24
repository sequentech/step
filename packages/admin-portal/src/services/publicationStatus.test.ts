// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {ETaskExecutionStatus} from "@sequentech/ui-core"
import {
    EPublicationStatus,
    getGenerationTaskId,
    getPublicationStatus,
    hasBallots,
} from "./publicationStatus"

jest.mock("@sequentech/ui-core", () => jest.requireActual("../../../ui-core/src/types/CoreTypes"))

const DATE = "2026-12-22T18:12:52Z"

describe("getPublicationStatus", () => {
    it.each([
        [
            "a retired publication is replaced, even if it was published",
            {deleted_at: DATE, published_at: DATE, is_generated: true},
            EPublicationStatus.REPLACED,
        ],
        [
            "a published publication is published",
            {published_at: DATE, is_generated: true},
            EPublicationStatus.PUBLISHED,
        ],
        [
            "a generated publication can still be published",
            {is_generated: true},
            EPublicationStatus.NOT_PUBLISHED,
        ],
    ])("%s", (_name, publication, expected) => {
        // Whatever the task says, the publication itself decides
        expect(getPublicationStatus(publication, ETaskExecutionStatus.FAILED)).toBe(expected)
        expect(getPublicationStatus(publication, undefined)).toBe(expected)
    })

    it.each([
        [ETaskExecutionStatus.STARTED, EPublicationStatus.GENERATING],
        [ETaskExecutionStatus.IN_PROGRESS, EPublicationStatus.GENERATING],
        [ETaskExecutionStatus.SUCCESS, EPublicationStatus.GENERATING],
        [ETaskExecutionStatus.FAILED, EPublicationStatus.FAILED],
        [ETaskExecutionStatus.CANCELLED, EPublicationStatus.FAILED],
        [undefined, EPublicationStatus.NOT_GENERATED],
        [null, EPublicationStatus.NOT_GENERATED],
    ])("without ballots, a task that is %s makes it %s", (taskStatus, expected) => {
        expect(getPublicationStatus({is_generated: false}, taskStatus)).toBe(expected)
        expect(getPublicationStatus({}, taskStatus)).toBe(expected)
    })
})

describe("hasBallots", () => {
    it.each([
        [{is_generated: true}, true],
        [{is_generated: true, deleted_at: DATE}, true],
        [{is_generated: false}, false],
        [{is_generated: false, deleted_at: DATE}, false],
        [{}, false],
    ])("for %j is %s", (publication, expected) => {
        expect(hasBallots(publication)).toBe(expected)
    })
})

describe("getGenerationTaskId", () => {
    it("reads the task from the annotations", () => {
        expect(getGenerationTaskId({annotations: {task_execution_id: "task", other: 1}})).toBe(
            "task"
        )
    })

    it.each([undefined, {}, {annotations: null}, {annotations: {}}])(
        "knows no task for %j",
        (publication) => {
            expect(getGenerationTaskId(publication)).toBeUndefined()
        }
    )

    it.each(["", 7, null])("ignores the malformed task id %j", (task_execution_id) => {
        expect(getGenerationTaskId({annotations: {task_execution_id}})).toBeUndefined()
    })
})
