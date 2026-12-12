// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// head0 (v43 decisions, section 3): the newest checkpoint of the ballots log
// this device has verified, witness quorum included, which the ballot's
// Tracking ID commits to. The portal sends its note with `receive_ballot`;
// when it has none within two seconds it sends none and the ballot box uses
// its own latest checkpoint, which the device then checks. Voting never waits
// for it.

import type {Policy} from "@vitrine/verify"
import type {checkpoints} from "@vitrine/verify/pure"
import {FetchLike, httpGet, joinUrl} from "./http"
import type {IVitrineSdk} from "./sdk"
import {EVitrineLog} from "./types"

/** How long the review screen waits for the log's checkpoint. */
export const HEAD0_WAIT_MS = 2_000

export interface IHead0 {
    /** The checkpoint note, as the log served it. */
    note: string
    checkpoint: checkpoints.Checkpoint
}

export interface IHead0Options {
    fetch?: FetchLike
    /** The device clock, POSIX seconds. */
    now?: () => number
    waitMs?: number
}

/** The ballots log's latest checkpoint, verified with the log's one key
 * (whose dated line is the log-time) and a witness quorum; undefined when there is none in time or
 * it doesn't verify. Never throws. */
export const fetchHead0 = async (
    sdk: IVitrineSdk,
    policy: Policy,
    o: IHead0Options = {}
): Promise<IHead0 | undefined> => {
    const log = policy.logs.get(EVitrineLog.BALLOTS)
    if (!log?.url || !log.vrf) return undefined
    const controller = new AbortController()
    const timer = setTimeout(() => controller.abort(), o.waitMs ?? HEAD0_WAIT_MS)
    try {
        const got = await httpGet(joinUrl(log.url, "checkpoint"), {
            ...(o.fetch ? {fetch: o.fetch} : {}),
            signal: controller.signal,
        })
        if (got.status !== 200 || !got.body || controller.signal.aborted) return undefined
        const now = o.now?.() ?? Math.floor(Date.now() / 1000)
        // The log's own dated ML-DSA-44 (0x06) line is required: its
        // timestamp is head0's log-time.
        const checked = sdk.pure.checkpoints.verifyCheckpoint(
            got.body,
            log.vkey,
            policy.witnesses,
            now
        )
        if (!policy.witnesses.meets(checked.cosigs)) return undefined
        return {note: got.body, checkpoint: checked.cp}
    } catch {
        return undefined
    } finally {
        clearTimeout(timer)
    }
}
