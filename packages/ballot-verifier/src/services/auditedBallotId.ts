// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    IAuditableBallot,
    IBallotStyle,
    isSignedReceiptsStyle,
    sampleBallotId,
    verifyReceivedBallot,
} from "@sequentech/ui-core"

/**
 * The Ballot ID the Voting Portal showed for an audited ballot, the one the voter is told
 * to save. `null` when the file carries a receipt that does not hold: one for another
 * ballot, or one the published ballot box key did not sign.
 *
 * - With the ballot box's receipt in the file, the ID that receipt proves.
 * - Under signed receipts without one, for a ballot that never reached the ballot box (a
 *   preview or a demo vote), the sample the Voting Portal writes from the ballot hash.
 * - Otherwise the ballot hash, which is the Ballot ID without receipts and what earlier
 *   releases showed.
 */
export const auditedBallotId = (
    auditableBallot: IAuditableBallot,
    ballotStyle: IBallotStyle,
    ballotHash: string,
    disableAuth: boolean
): string | null => {
    const receivedBallot = auditableBallot.received_ballot
    if (receivedBallot) {
        const ballotBoxKey = ballotStyle.ballot_box_key
        if (!ballotBoxKey || receivedBallot.ballot_hash !== ballotHash) return null
        try {
            return verifyReceivedBallot(ballotBoxKey, receivedBallot)
        } catch {
            return null
        }
    }
    const offBallotBox = !!ballotStyle.public_key?.is_demo || disableAuth
    if (offBallotBox && isSignedReceiptsStyle(ballotStyle)) {
        return sampleBallotId(ballotHash) ?? ballotHash
    }
    return ballotHash
}
