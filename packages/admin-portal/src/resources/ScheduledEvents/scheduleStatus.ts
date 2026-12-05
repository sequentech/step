// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {Sequent_Backend_Scheduled_Event} from "@/gql/graphql"
import type {ICronConfig} from "@/types/scheduledEvents"
import {isVotingTransition} from "./CreateScheduledEvent"

export type ScheduleStatusKind = "pending" | "ran" | "cancelled" | "overdue"

export interface ScheduleStatus {
    kind: ScheduleStatusKind
    /** The instant shown next to the status; null for "overdue". */
    instant: string | null
}

type Row = Pick<
    Sequent_Backend_Scheduled_Event,
    "stopped_at" | "archived_at" | "cron_config" | "event_processor"
>

/**
 * The scheduler sets `stopped_at` when it runs a one-shot row (it is the run
 * time, not a "stop"), and `archived_at` when the row is cancelled.
 */
export function scheduleStatus(row: Row, now: Date = new Date()): ScheduleStatus | null {
    if (row.archived_at) return {kind: "cancelled", instant: row.archived_at}
    if (row.stopped_at) return {kind: "ran", instant: row.stopped_at}
    const date = (row.cron_config as ICronConfig | null | undefined)?.scheduled_date
    if (!date) return null
    const at = new Date(date)
    if (!Number.isNaN(at.getTime()) && at.getTime() < now.getTime()) {
        return {kind: "overdue", instant: null}
    }
    return {kind: "pending", instant: date}
}

/** The predicted outcome only applies to pending voting open/close rows. */
export function hasPredictedOutcome(row: Row): boolean {
    return isVotingTransition(row.event_processor) && !row.stopped_at && !row.archived_at
}
