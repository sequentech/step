// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {Sequent_Backend_Scheduled_Event} from "@/gql/graphql"
import type {IFiredOutcome, IFiredPost} from "@/types/lifecycle"
import type {ICronConfig} from "@/types/scheduledEvents"
import {isVotingTransition} from "./CreateScheduledEvent"

export type ScheduleStatusKind =
    | "pending"
    | "ran"
    | "refused"
    | "skipped"
    | "mixed"
    | "unknownOutcome"
    | "cancelled"
    | "overdue"

export interface ScheduleStatus {
    kind: ScheduleStatusKind
    /** The instant shown next to the status; null for "overdue". */
    instant: string | null
}

type Row = Pick<
    Sequent_Backend_Scheduled_Event,
    "stopped_at" | "archived_at" | "cron_config" | "event_processor" | "annotations"
>

/** Legacy imports store annotations as arrays, sometimes starting with null. */
function firedOutcome(annotations: unknown): IFiredOutcome | undefined {
    const entries = Array.isArray(annotations) ? annotations : [annotations]
    for (let index = entries.length - 1; index >= 0; index--) {
        const entry = entries[index] as {fired_outcome?: IFiredOutcome} | null | undefined
        if (!entry || typeof entry !== "object" || !("fired_outcome" in entry)) continue
        const fired = entry.fired_outcome
        // A newer empty or malformed result must not revive an older success.
        return fired && Array.isArray(fired.posts) && fired.posts.length ? fired : undefined
    }
}

function firedPostKind(post: IFiredPost | null): ScheduleStatusKind {
    if (post?.outcome === "refused") return "refused"
    if (post?.outcome === "runs" || post?.outcome === "runs-unsigned") {
        return post.nothing_to_change ? "skipped" : "ran"
    }
    return "unknownOutcome"
}

/**
 * A stopped voting row is a finished scheduler attempt, not proof voting changed.
 * Use its terminal evidence. Missing evidence and mixed Post outcomes must not
 * be promoted to a successful run.
 */
export function scheduleStatus(row: Row, now: Date = new Date()): ScheduleStatus | null {
    if (row.archived_at) return {kind: "cancelled", instant: row.archived_at}
    const date = (row.cron_config as ICronConfig | null | undefined)?.scheduled_date
    if (row.stopped_at) {
        if (!isVotingTransition(row.event_processor)) {
            return {kind: "ran", instant: row.stopped_at}
        }
        const fired = firedOutcome(row.annotations)
        if (!fired) return {kind: "unknownOutcome", instant: row.stopped_at}
        // Re-arming keeps historical results. Match this occurrence, allowing
        // the scheduler's documented one-minute early dispatch tolerance.
        const scheduledAt = Date.parse(date ?? "")
        const earliest = Number.isFinite(scheduledAt) ? scheduledAt - 60_000 : -Infinity
        const recordedAt = Date.parse(fired.at)
        const stoppedAt = Date.parse(row.stopped_at)
        // A prior result can be inside the early window of a newly armed row.
        // Only accept an early result if this attempt also stopped that early.
        if (
            !Number.isFinite(recordedAt) ||
            recordedAt < earliest ||
            (recordedAt < scheduledAt && (!Number.isFinite(stoppedAt) || recordedAt < stoppedAt))
        ) {
            return {kind: "unknownOutcome", instant: row.stopped_at}
        }
        const kinds = fired.posts
            .filter((post) => Date.parse(post?.fired_at ?? fired.at) >= earliest)
            .map(firedPostKind)
        const kind = !kinds.length
            ? "unknownOutcome"
            : kinds.every((entry) => entry === kinds[0])
              ? kinds[0]
              : "mixed"
        return {kind, instant: fired.at}
    }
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
