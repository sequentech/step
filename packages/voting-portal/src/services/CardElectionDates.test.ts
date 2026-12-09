// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {IElectionDates} from "@sequentech/ui-core"
import {getEndDate, getStartDate} from "@sequentech/ui-essentials"
import {ECardVotingState, cardElectionDates, cardVotingState} from "./CardElectionDates"

const now = new Date("2026-12-07T10:00:00Z")
const FUTURE_START = "2027-12-20T00:00:00Z"
const FUTURE_END = "2027-12-20T09:00:00Z"
const STARTED = "2026-12-07T01:00:00Z"
const PLANNED_CLOSE = "2026-12-15T09:00:00Z"

// An event-wide scheduled opening a year ahead, the Post's earlier
// initialization date and its display-only planned close.
const scheduled = (extra: IElectionDates = {}): IElectionDates => ({
    scheduled_event_dates: {
        ALLOW_INIT_REPORT: {scheduled_at: "2026-11-29T04:00:00Z"},
        START_VOTING_PERIOD: {scheduled_at: FUTURE_START},
        END_VOTING_PERIOD: {scheduled_at: FUTURE_END},
    },
    ...extra,
})

/** The countdown shows only for an opening still ahead (`SelectElection`). */
const countsDown = (dates: IElectionDates | undefined) => {
    const start = getStartDate(dates)
    return !!start && Date.parse(start) > now.getTime()
}

const shownClose = (dates: IElectionDates | undefined, state: ECardVotingState) =>
    getEndDate(dates, state === ECardVotingState.CLOSED ? now : undefined)

describe("cardVotingState", () => {
    it("reads the state from the status flags", () => {
        expect(cardVotingState({isOpen: true, isPaused: false, isStarted: true})).toBe(
            ECardVotingState.OPEN
        )
        expect(cardVotingState({isOpen: false, isPaused: true, isStarted: true})).toBe(
            ECardVotingState.PAUSED
        )
        expect(cardVotingState({isOpen: false, isPaused: false, isStarted: true})).toBe(
            ECardVotingState.CLOSED
        )
        expect(cardVotingState({isOpen: false, isPaused: false, isStarted: false})).toBe(
            ECardVotingState.NOT_STARTED
        )
    })
})

describe("cardElectionDates", () => {
    it("leaves missing dates alone", () => {
        expect(cardElectionDates(undefined, ECardVotingState.OPEN, now)).toBeUndefined()
    })

    it("shows an open Post's real opening, not a scheduled one still ahead", () => {
        const dates = cardElectionDates(
            scheduled({first_started_at: STARTED}),
            ECardVotingState.OPEN,
            now
        )
        expect(getStartDate(dates)).toBe(STARTED)
        expect(countsDown(dates)).toBe(false)
        expect(shownClose(dates, ECardVotingState.OPEN)).toBe(FUTURE_END)
    })

    it("shows an open Post no opening at all when it has no recorded start", () => {
        const dates = cardElectionDates(scheduled(), ECardVotingState.OPEN, now)
        expect(getStartDate(dates)).toBeNull()
        expect(countsDown(dates)).toBe(false)
    })

    it("keeps a not-started Post's schedule and countdown when the dates agree", () => {
        const input = scheduled()
        const dates = cardElectionDates(input, ECardVotingState.NOT_STARTED, now)
        expect(dates).toEqual(input)
        expect(getStartDate(dates)).toBe(FUTURE_START)
        expect(countsDown(dates)).toBe(true)
        expect(shownClose(dates, ECardVotingState.NOT_STARTED)).toBe(FUTURE_END)
    })

    it("shows a paused Post with no countdown", () => {
        const dates = cardElectionDates(
            scheduled({first_started_at: STARTED, last_paused_at: "2026-12-07T05:00:00Z"}),
            ECardVotingState.PAUSED,
            now
        )
        expect(getStartDate(dates)).toBe(STARTED)
        expect(countsDown(dates)).toBe(false)
    })

    it("shows a closed Post when it really opened and closed, with no countdown", () => {
        const stopped = "2026-12-07T08:00:00Z"
        const dates = cardElectionDates(
            scheduled({
                first_started_at: STARTED,
                last_started_at: STARTED,
                last_stopped_at: stopped,
            }),
            ECardVotingState.CLOSED,
            now
        )
        expect(getStartDate(dates)).toBe(STARTED)
        expect(countsDown(dates)).toBe(false)
        expect(shownClose(dates, ECardVotingState.CLOSED)).toBe(stopped)
    })

    describe("a close earlier than the opening", () => {
        // A signed close with no date: the planned close is the close shown.
        const contradicting = (extra: IElectionDates = {}): IElectionDates =>
            scheduled({
                authoritative_close: {scheduled_at: null},
                planned_close: {scheduled_at: PLANNED_CLOSE, timezone: "Asia/Hong_Kong"},
                ...extra,
            })

        it("is what the published dates show without the card's rule", () => {
            const input = contradicting()
            expect(getStartDate(input)).toBe(FUTURE_START)
            expect(getEndDate(input)).toBe(PLANNED_CLOSE)
        })

        it("shows neither date on a not-started Post", () => {
            const dates = cardElectionDates(contradicting(), ECardVotingState.NOT_STARTED, now)
            expect(getStartDate(dates)).toBeNull()
            expect(shownClose(dates, ECardVotingState.NOT_STARTED)).toBeNull()
            expect(countsDown(dates)).toBe(false)
        })

        it("shows only the planned close on an open Post", () => {
            const lateStart = "2026-12-16T01:00:00Z"
            const dates = cardElectionDates(
                contradicting({first_started_at: lateStart}),
                ECardVotingState.OPEN,
                new Date("2026-12-17T00:00:00Z")
            )
            expect(getStartDate(dates)).toBeNull()
            expect(shownClose(dates, ECardVotingState.OPEN)).toBe(PLANNED_CLOSE)
        })

        it("never shows a close before the opening, whatever the state", () => {
            for (const state of Object.values(ECardVotingState)) {
                const dates = cardElectionDates(
                    contradicting({first_started_at: "2026-12-16T01:00:00Z"}),
                    state,
                    now
                )
                const start = getStartDate(dates)
                const close = shownClose(dates, state)
                if (start && close) {
                    expect(Date.parse(close)).toBeGreaterThanOrEqual(Date.parse(start))
                }
            }
        })
    })
})
