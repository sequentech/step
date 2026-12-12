// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A `vitrine/election/ballots/v3` entry (Vitrine format v2): the five common
// fields and, for `received`, the tail the ballot box's tracking answer
// gives (suite, commit, head0's size, root and time, the VRF proof). It
// holds no signatures: head0's signed note rides in the receipt chain's
// `head0` block instead (withHead0).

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

/** Builds the ballot's ballots/v3 entry: the tail only for `received`, which
 * needs one (the SDK throws without it). */
export const buildBallotEntry = (
    sdk: IVitrineSdk,
    f: IEntryV3Fields,
    tail?: IEntryV3Tail
): Uint8Array =>
    sdk.verify.buildElectionEntry({
        ...f,
        ...(f.stage === "received" && tail ? {tail} : {}),
    })

/** The chain with head0's signed note as its `head0` block
 * (receipt-chain/v2), so the check proves the note is the entry's pinned
 * head, signed by the log's own dated line. */
export const withHead0 = (sdk: IVitrineSdk, chain: string, headNote: string): string => {
    const parsed = sdk.pure.parseChain(chain)
    parsed.head0 = sdk.pure.bytes.utf8(headNote)
    return sdk.pure.bytes.fromUtf8(sdk.pure.formatChain(parsed))
}
