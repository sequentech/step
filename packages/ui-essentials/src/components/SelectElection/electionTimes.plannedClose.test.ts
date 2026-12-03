// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {getEndDateEntry} from "./electionTimes"

// meta#15607: a display-only planned close fills "Close: -" and nothing else.
const planned = {scheduled_at: "2026-12-11T19:00:00+08:00", timezone: "Asia/Manila"}

describe("planned close (meta#15607)", () => {
    it("shows where the authoritative close names no deadline", () => {
        expect(
            getEndDateEntry({authoritative_close: {scheduled_at: null}, planned_close: planned})
        ).toEqual({date: planned.scheduled_at, timeZone: "Asia/Manila"})
    })

    it("shows where nothing is scheduled or recorded", () => {
        expect(getEndDateEntry({planned_close: planned})).toEqual({
            date: planned.scheduled_at,
            timeZone: "Asia/Manila",
        })
    })

    it("never replaces a real close", () => {
        const real = "2026-12-10T10:00:00Z"
        expect(
            getEndDateEntry({
                authoritative_close: {scheduled_at: real},
                planned_close: planned,
            })?.date
        ).toBe(real)
        expect(
            getEndDateEntry({
                scheduled_event_dates: {
                    END_VOTING_PERIOD: {scheduled_at: real, stopped: false},
                } as never,
                planned_close: planned,
            })?.date
        ).toBe(real)
        expect(
            getEndDateEntry({last_stopped_at: real, planned_close: planned})?.date
        ).toBe(real)
    })

    it("is not shown for a closed ballot", () => {
        const closedAt = new Date("2026-12-09T00:00:00Z")
        expect(
            getEndDateEntry(
                {authoritative_close: {scheduled_at: null}, planned_close: planned},
                closedAt
            )
        ).toBeNull()
    })

    it("ignores an unreadable date", () => {
        expect(getEndDateEntry({planned_close: {scheduled_at: "soon"}})).toBeNull()
    })
})
