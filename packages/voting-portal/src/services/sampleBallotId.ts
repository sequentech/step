// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {sampleBallotId} from "@sequentech/ui-core"
import {isReceivedAtReview} from "../hooks/useReceiveBallot"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"

// The ballot verifier writes the same sample, so ui-core holds it.
export {sampleBallotId}

/**
 * The Ballot ID shown for a ballot that never reaches the ballot box: a preview, or a
 * demo vote. A real ballot under signed receipts shows the ID the ballot box signed, so
 * this one shows a sample in that format; without receipts the real ID is the ballot
 * hash, and so is this one.
 */
export const offBallotBoxBallotId = (
    ballotStyle: IBallotStyle | undefined,
    ballotHash: string
): string => (isReceivedAtReview(ballotStyle) && sampleBallotId(ballotHash)) || ballotHash
