// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {hasPredictedOutcome, scheduleStatus} from "./scheduleStatus"

jest.mock("./CreateScheduledEvent", () => ({
    isVotingTransition: (p: string) => p === "START_VOTING_PERIOD" || p === "END_VOTING_PERIOD",
}))

const now = new Date("2028-05-08T00:00:00Z")
const row = (fields: Record<string, unknown>) =>
    ({
        stopped_at: null,
        archived_at: null,
        event_processor: "START_VOTING_PERIOD",
        cron_config: {scheduled_date: "2028-05-09T08:00:00+08:00"},
        ...fields,
    }) as Parameters<typeof scheduleStatus>[0]

it.each([
    ["pending", row({}), {kind: "pending", instant: "2028-05-09T08:00:00+08:00"}],
    [
        "unknown outcome",
        row({stopped_at: "2028-05-07T01:00:00Z"}),
        {kind: "unknownOutcome", instant: "2028-05-07T01:00:00Z"},
    ],
    [
        "cancelled",
        row({archived_at: "2028-05-06T01:00:00Z", stopped_at: "2028-05-07T01:00:00Z"}),
        {kind: "cancelled", instant: "2028-05-06T01:00:00Z"},
    ],
    [
        "overdue",
        row({cron_config: {scheduled_date: "2028-05-01T08:00:00+08:00"}}),
        {kind: "overdue", instant: null},
    ],
])("maps a %s row", (_label, input, expected) => {
    expect(scheduleStatus(input, now)).toEqual(expected)
})

it("has no status without a date or a run", () => {
    expect(scheduleStatus(row({cron_config: {}}), now)).toBeNull()
})

it("predicts outcomes only for pending voting rows", () => {
    expect(hasPredictedOutcome(row({}))).toBe(true)
    expect(hasPredictedOutcome(row({event_processor: "END_LOCKDOWN_PERIOD"}))).toBe(false)
    expect(hasPredictedOutcome(row({event_processor: "SEND_TEMPLATE"}))).toBe(false)
    expect(hasPredictedOutcome(row({stopped_at: "2028-05-07T01:00:00Z"}))).toBe(false)
    expect(hasPredictedOutcome(row({archived_at: "2028-05-07T01:00:00Z"}))).toBe(false)
})

const stoppedAt = "2028-05-07T01:00:00Z"
const attemptedAt = "2028-05-07T01:00:03Z"

it.each([
    ["refused", [{outcome: "refused"}]],
    ["ran", [{outcome: "runs"}, {outcome: "runs-unsigned"}]],
    ["skipped", [{outcome: "runs", nothing_to_change: true}]],
    ["mixed", [{outcome: "runs"}, {outcome: "refused"}]],
    ["unknownOutcome", [null, {outcome: "unrecognized"}]],
])("shows %s using the recorded outcome", (kind, posts) => {
    const annotations = [null, {fired_outcome: {at: attemptedAt, posts}}]
    expect(
        scheduleStatus(
            row({stopped_at: stoppedAt, cron_config: {scheduled_date: stoppedAt}, annotations}),
            now
        )
    ).toEqual({
        kind,
        instant: attemptedAt,
    })
})

it("reads object annotations and preserves a non-voting run", () => {
    const annotations = {fired_outcome: {at: attemptedAt, posts: [{outcome: "refused"}]}}
    expect(
        scheduleStatus(
            row({stopped_at: stoppedAt, cron_config: {scheduled_date: stoppedAt}, annotations}),
            now
        )
    ).toEqual({
        kind: "refused",
        instant: attemptedAt,
    })
    expect(
        scheduleStatus(
            row({stopped_at: stoppedAt, event_processor: "START_ENROLLMENT_PERIOD"}),
            now
        )
    ).toEqual({kind: "ran", instant: stoppedAt})
})

it("does not treat an empty outcome or a prediction as execution evidence", () => {
    const annotations = {
        fired_outcome: {posts: []},
        predicted_outcome: {outcomes: [{outcome: "runs"}]},
    }
    expect(
        scheduleStatus(
            row({stopped_at: stoppedAt, cron_config: {scheduled_date: stoppedAt}, annotations}),
            now
        )
    ).toEqual({
        kind: "unknownOutcome",
        instant: stoppedAt,
    })
})

it("does not confuse a re-armed attempt with the previous occurrence", () => {
    const later = "2028-05-09T00:00:00Z"
    const annotations = {fired_outcome: {at: attemptedAt, posts: [{outcome: "runs"}]}}
    expect(
        scheduleStatus(row({stopped_at: later, cron_config: {scheduled_date: later}, annotations}))
    ).toEqual({kind: "unknownOutcome", instant: later})
})

it("accepts an on-time dispatch within the scheduler's early tolerance", () => {
    const scheduled = "2028-05-07T01:01:00Z"
    const annotations = {fired_outcome: {at: attemptedAt, posts: [{outcome: "runs"}]}}
    expect(
        scheduleStatus(
            row({stopped_at: stoppedAt, cron_config: {scheduled_date: scheduled}, annotations})
        )
    ).toEqual({kind: "ran", instant: attemptedAt})
})

it("does not fall back to an older success when the newest record is empty", () => {
    const annotations = [
        {fired_outcome: {at: attemptedAt, posts: [{outcome: "runs"}]}},
        {fired_outcome: {at: attemptedAt, posts: []}},
    ]
    expect(scheduleStatus(row({stopped_at: stoppedAt, annotations}))).toEqual({
        kind: "unknownOutcome",
        instant: stoppedAt,
    })
})

it("rejects an old early-window result when a newer attempt stops without evidence", () => {
    const scheduled = "2028-05-07T01:01:00Z"
    const annotations = {fired_outcome: {at: attemptedAt, posts: [{outcome: "runs"}]}}
    expect(
        scheduleStatus(
            row({stopped_at: scheduled, cron_config: {scheduled_date: scheduled}, annotations})
        )
    ).toEqual({kind: "unknownOutcome", instant: scheduled})
})
