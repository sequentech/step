// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createSlice, PayloadAction} from "@reduxjs/toolkit"
import {RootState} from "../store"
import {IAuditableBallot, IReceivedBallot, IVoterCredential} from "@sequentech/ui-core"

export interface AuditableBallotEntry {
    auditableBallot?: IAuditableBallot
    isBlankBallot: boolean
    auditStatus?: EBallotAuditStatus
    /**
     * The ballot box's receipt for the audited ballot. The audit screen shows its short
     * Ballot ID and adds it to the downloaded ballot, so the verifier can check that ID.
     */
    auditedReceivedBallot?: IReceivedBallot
}

export enum EBallotAuditStatus {
    PREPARED = "prepared",
    AUDITED = "audited",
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
                isBlankBallot: boolean
            }>
        ): AuditableBallotsState => {
            state[action.payload.electionId] = {
                auditableBallot: action.payload.auditableBallot,
                isBlankBallot: action.payload.isBlankBallot,
                auditStatus: EBallotAuditStatus.PREPARED,
            }

            return state
        },
        // Adds the voter's signature and credential to the ballot under review,
        // unless it has been replaced or audited meanwhile.
        setBallotVoterSignature: (
            state,
            action: PayloadAction<{
                electionId: string
                ballotHash: string
                voterSigningPk: string
                voterBallotSignature: string
                voterCredential: IVoterCredential
            }>
        ) => {
            const ballot = state[action.payload.electionId]
            if (
                !ballot?.auditableBallot ||
                ballot.auditableBallot.ballot_hash !== action.payload.ballotHash ||
                ballot.auditStatus === EBallotAuditStatus.AUDITED
            )
                return
            ballot.auditableBallot.voter_signing_pk = action.payload.voterSigningPk
            ballot.auditableBallot.voter_ballot_signature = action.payload.voterBallotSignature
            ballot.auditableBallot.voter_credential = action.payload.voterCredential
        },
        markBallotAudited: (
            state,
            action: PayloadAction<{
                electionId: string
                ballotHash: string
                receivedBallot?: IReceivedBallot
            }>
        ) => {
            const ballot = state[action.payload.electionId]
            if (ballot?.auditableBallot?.ballot_hash === action.payload.ballotHash) {
                ballot.auditStatus = EBallotAuditStatus.AUDITED
                const receivedBallot = action.payload.receivedBallot
                if (receivedBallot?.ballot_hash === action.payload.ballotHash)
                    ballot.auditedReceivedBallot = receivedBallot
            }
        },
        clearAuditableBallot: (state, action: PayloadAction<string>) => {
            const ballot = state[action.payload]
            // The confirmation keeps only its non-identifying blank-ballot flag.
            if (ballot) state[action.payload] = {isBlankBallot: ballot.isBlankBallot}
        },
    },
})

export const {
    setAuditableBallot,
    setBallotVoterSignature,
    markBallotAudited,
    clearAuditableBallot,
} = auditableBallotsSlice.actions

export const selectAuditableBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditStatus === EBallotAuditStatus.AUDITED
        ? undefined
        : state.auditableBallots[electionId]?.auditableBallot

export const selectBallotForAudit = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditableBallot

export const selectAuditedReceivedBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditedReceivedBallot

export const selectBallotAuditStatus = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditStatus

export const selectIsBlankBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.isBlankBallot ?? false

export default auditableBallotsSlice.reducer
