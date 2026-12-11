// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {IElectionDates, IScheduledEventDates} from "@sequentech/ui-core"
import {getEndDate, getStartDate} from "@sequentech/ui-essentials"

/** A ballot card's voting state: its dates and countdown follow it, never the reverse. */
export enum ECardVotingState {
    NOT_STARTED = "not-started",
    OPEN = "open",
    PAUSED = "paused",
    CLOSED = "closed",
}

export const cardVotingState = ({
    isOpen,
    isPaused,
    isStarted,
}: {
    isOpen: boolean
    isPaused: boolean
    isStarted: boolean
}): ECardVotingState => {
    if (isOpen) return ECardVotingState.OPEN
    if (isPaused) return ECardVotingState.PAUSED
    return isStarted ? ECardVotingState.CLOSED : ECardVotingState.NOT_STARTED
}

/** The scheduled events the card reads its opening from (`getStartDate`). */
const SCHEDULED_OPENINGS = ["START_VOTING_PERIOD", "ALLOW_INIT_REPORT"]
/** The scheduled events the card reads its close from (`getEndDateEntry`). */
const SCHEDULED_CLOSES = ["END_VOTING_PERIOD", "ALLOW_VOTING_PERIOD_END"]

const instant = (date: string | null): number | undefined => {
    const time = date ? Date.parse(date) : NaN
    return Number.isFinite(time) ? time : undefined
}

const withoutScheduled = (
    scheduled: Record<string, IScheduledEventDates> | undefined,
    events: string[]
): Record<string, IScheduledEventDates> | undefined =>
    scheduled &&
    Object.fromEntries(Object.entries(scheduled).filter(([event]) => !events.includes(event)))

const withoutOpening = (dates: IElectionDates): IElectionDates => ({
    ...dates,
    first_started_at: undefined,
    scheduled_event_dates: withoutScheduled(dates.scheduled_event_dates, SCHEDULED_OPENINGS),
})

const withoutClose = (dates: IElectionDates): IElectionDates => ({
    ...dates,
    authoritative_close: undefined,
    last_stopped_at: undefined,
    planned_close: undefined,
    scheduled_event_dates: withoutScheduled(dates.scheduled_event_dates, SCHEDULED_CLOSES),
})

/**
 * The dates a ballot card shows in `state`. The status decides whether voting
 * is open; a scheduled date never does, so the card must not contradict it:
 * - once voting has started (open, paused or closed), a scheduled opening still
 *   ahead gives way to the real one, so no countdown shows;
 * - a close earlier than the opening shows alone (the close that applies), and
 *   before the start neither shows.
 */
export const cardElectionDates = (
    dates: IElectionDates | undefined,
    state: ECardVotingState,
    now: Date
): IElectionDates | undefined => {
    if (!dates) return dates
    let shown = dates
    const scheduledOpening = instant(getStartDate(shown))
    if (
        state !== ECardVotingState.NOT_STARTED &&
        scheduledOpening !== undefined &&
        scheduledOpening > now.getTime()
    ) {
        shown = {
            ...shown,
            scheduled_event_dates: withoutScheduled(
                shown.scheduled_event_dates,
                SCHEDULED_OPENINGS
            ),
        }
    }
    const opening = instant(getStartDate(shown))
    const close = instant(getEndDate(shown, state === ECardVotingState.CLOSED ? now : undefined))
    if (opening === undefined || close === undefined || close >= opening) return shown
    return state === ECardVotingState.NOT_STARTED
        ? withoutClose(withoutOpening(shown))
        : withoutOpening(shown)
}
