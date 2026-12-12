// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The Tracking ID of a ballot: what the voter reads (52 characters in groups
// of four) and, decoded, the `ballot_id` of every entry the ballot gets in the
// ballots log (Vitrine's specs/receipt.md, section 1.1).
//
// Tracking ID v3 (ballots/v3 logs) comes from the ballot box's VRF answer,
// which this device checks before it shows the code (trackingV3.ts); it rides
// with the received ballot. Only a ballot box that gives no such answer leaves
// the v1 ID, which the ballot's hash and the voter's key make.

import {trackingId} from "@sequentech/ui-core"
import type {IReceivedBallotV3} from "../../store/receivedBallots/receivedBallotsSlice"
import {loadVitrineSdk} from "./sdk"

/** The v1 Tracking ID of the ballot with this hash, signed by this voter key.
 * Undefined when it cannot be computed. */
export const trackingIdOf = (
    ballotHash: string | undefined,
    voterSigningPk: string | undefined | null
): string | undefined => {
    if (!ballotHash || !voterSigningPk) return undefined
    try {
        return trackingId(ballotHash, voterSigningPk)
    } catch {
        return undefined
    }
}

/** The Tracking ID the voter reads for a received ballot: the checked v3 one,
 * else v1's when the receive step took it (no v3 answer under a policy
 * without a VRF key), else none. Never the ballot box's receipt key. */
export const receivedTrackingIdOf = (
    received: IReceivedBallotV3 | undefined
): string | undefined => {
    if (!received) return undefined
    if (received.tracking) return received.tracking.trackingId
    if (received.trackingProblem) return undefined
    return received.legacyTrackingId
}

/** The short Tracking ID's length for a received ballot: 8, or 12 from about
 * a million ballots. */
export const receivedShortLen = (received: IReceivedBallotV3 | undefined): 8 | 12 =>
    received?.tracking?.shortLen ?? 8

/** The Tracking ID's digest as 64 lowercase hex digits. Undefined when `id` is
 * not a full Tracking ID. */
export const trackingDigestHex = async (id: string): Promise<string | undefined> => {
    try {
        const sdk = await loadVitrineSdk()
        return sdk.pure.encoding.hexEncode(sdk.verify.decodeTrackingId(id))
    } catch {
        return undefined
    }
}

/** The received ballot's digest: its checked v3 ID's, else v1's. */
export const receivedTrackingDigest = async (
    received: IReceivedBallotV3 | undefined
): Promise<string | undefined> => {
    if (received?.tracking) return received.tracking.digest
    const id = receivedTrackingIdOf(received)
    return id ? trackingDigestHex(id) : undefined
}
