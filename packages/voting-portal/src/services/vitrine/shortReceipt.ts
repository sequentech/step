// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the status dialog says about the short receipt (Vitrine's
// specs/receipt.md, section 1.4): the log signs a landmark at the end of each
// epoch, and witnesses sign it within cosign-max. Until then the voter keeps
// the full receipt. The portal keeps no receipt itself; the explorer and the
// Vitrine extension fetch the short one.

import type {Policy} from "@vitrine/verify"

/** Minutes until the landmark that covers an entry the log signed at
 * `logTime` (POSIX seconds) is out, or undefined once it should be. */
export const shortReceiptMinutes = (
    policy: Pick<Policy, "epoch" | "cosignMax"> | undefined,
    logTime: number | undefined,
    nowMs: number
): number | undefined => {
    if (!policy || logTime === undefined || !(policy.epoch > 0)) return undefined
    const end = (Math.floor(logTime / policy.epoch) + 1) * policy.epoch
    const left = (end + policy.cosignMax) * 1000 - nowMs
    return left > 0 ? Math.max(1, Math.ceil(left / 60_000)) : undefined
}

/** When the log signed the record in: its witnesses' earliest cosignature
 * of the record's checkpoint, in POSIX seconds. */
export const recordLogTime = (
    witnesses: ReadonlyMap<string, number> | undefined
): number | undefined => {
    let first: number | undefined
    witnesses?.forEach((time) => {
        if (first === undefined || time < first) first = time
    })
    return first
}
