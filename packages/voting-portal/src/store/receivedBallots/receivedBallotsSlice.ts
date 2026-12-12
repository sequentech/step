// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createSlice, PayloadAction} from "@reduxjs/toolkit"
import {RootState} from "../store"
import {IReceivedBallot} from "@sequentech/ui-core"
import type {IVerifiedTracking} from "../../services/vitrine/trackingV3"

/** A received ballot and, with Tracking ID v3, the Tracking ID this device
 * checked against the ballot box's VRF answer. */
export interface IReceivedBallotV3 extends IReceivedBallot {
    tracking?: IVerifiedTracking
    /** The ballot box's answer did not check: no code is shown for it. */
    trackingProblem?: string
    /** The v1 Tracking ID, only for a ballot box that gives no v3 answer under
     * a policy without a VRF key (or an event without transparency). */
    legacyTrackingId?: string
}

// Receipts this device has checked against the published ballot box key.
export interface ReceivedBallotsState {
    [electionId: string]: IReceivedBallotV3 | undefined
}

const initialState: ReceivedBallotsState = {}

export const receivedBallotsSlice = createSlice({
    name: "receivedBallots",
    initialState,
    reducers: {
        setReceivedBallot: (
            state,
            action: PayloadAction<{
                electionId: string
                receivedBallot: IReceivedBallotV3
            }>
        ): ReceivedBallotsState => {
            state[action.payload.electionId] = action.payload.receivedBallot

            return state
        },
        clearReceivedBallot: (state, action: PayloadAction<string>) => {
            delete state[action.payload]
        },
    },
})

export const {setReceivedBallot, clearReceivedBallot} = receivedBallotsSlice.actions

export const selectReceivedBallot = (electionId: string) => (state: RootState) =>
    state.receivedBallots[electionId]

// The Ballot ID the ballot box signed for this ballot, if it has received it.
export const selectReceivedBallotId =
    (electionId: string, ballotHash: string | undefined) =>
    (state: RootState): string | undefined => {
        const receivedBallot = state.receivedBallots[electionId]
        return receivedBallot && receivedBallot.ballot_hash === ballotHash
            ? receivedBallot.ballot_id
            : undefined
    }

export default receivedBallotsSlice.reducer
