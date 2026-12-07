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
        "ran",
        row({stopped_at: "2028-05-07T01:00:00Z"}),
        {kind: "ran", instant: "2028-05-07T01:00:00Z"},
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
