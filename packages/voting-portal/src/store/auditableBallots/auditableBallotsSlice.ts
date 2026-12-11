// SPDX-FileCopyrightText: 2023 Félix Robles <felix@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createSlice, PayloadAction} from "@reduxjs/toolkit"
import {RootState} from "../store"
import {IAuditableBallot} from "@sequentech/ui-core"

export enum EBallotAuditStatus {
    PREPARED = "prepared",
    // The audit reveals the ballot's randomness, so it must never be cast.
    AUDITED = "audited",
}

export interface AuditableBallotEntry {
    auditableBallot: IAuditableBallot
    auditStatus: EBallotAuditStatus
}

export interface AuditableBallotsState {
    [ballotStyleId: string]: AuditableBallotEntry | undefined
}

const initialState: AuditableBallotsState = {}

export const auditableBallotsSlice = createSlice({
    name: "auditableBallots",
    initialState,
    reducers: {
        setAuditableBallot: (
            state,
            action: PayloadAction<{
                electionId: string
                auditableBallot: IAuditableBallot
            }>
        ): AuditableBallotsState => {
            state[action.payload.electionId] = {
                auditableBallot: action.payload.auditableBallot,
                auditStatus: EBallotAuditStatus.PREPARED,
            }

            return state
        },
        markBallotAudited: (state, action: PayloadAction<string>) => {
            const ballot = state[action.payload]
            if (ballot) {
                ballot.auditStatus = EBallotAuditStatus.AUDITED
            }
        },
        // A cast ballot is removed, so it can't be audited afterwards.
        clearAuditableBallot: (state, action: PayloadAction<string>) => {
            delete state[action.payload]
        },
    },
})

export const {setAuditableBallot, markBallotAudited, clearAuditableBallot} =
    auditableBallotsSlice.actions

export const selectAuditableBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditableBallot

export const selectBallotAuditStatus = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditStatus

export default auditableBallotsSlice.reducer
