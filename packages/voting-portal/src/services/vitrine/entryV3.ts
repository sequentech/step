// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A `vitrine/election/ballots/v3` entry (Vitrine format v2, F12): the five
// common fields, then suite, c, head0's size, root and log-time and the VRF
// proof, filled for `received` and empty for `cast` and `audited`. Unlike
// v43's ballots/v2 it carries no signatures: head0's signed checkpoint note
// stays on the device, with the receipt.

import type {BallotStage, BallotTail} from "@vitrine/verify"
import type {IVitrineSdk} from "./sdk"

export interface IEntryV3Fields {
    eventId: string
    electionId: string
    stage: BallotStage
    /** 64 lowercase hex digits, or the 32 bytes. */
    ballotId: string | Uint8Array
    acceptedAt: number | bigint
}

/** A `received` entry's own fields, as the SDK's BallotTail takes them. */
export type IEntryV3Tail = BallotTail

/** Builds the ballot's ballots/v3 entry: the tail only for `received`, where
 * it is required (the SDK throws without it). */
export const buildBallotEntry = (
    sdk: IVitrineSdk,
    f: IEntryV3Fields,
    tail?: IEntryV3Tail
): Uint8Array =>
    sdk.verify.buildElectionEntry({
        ...f,
        ...(f.stage === "received" && tail ? {tail} : {}),
    })
