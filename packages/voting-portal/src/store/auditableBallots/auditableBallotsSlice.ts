// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createSlice, PayloadAction} from "@reduxjs/toolkit"
import {RootState} from "../store"
import {IAuditableBallot} from "@sequentech/ui-core"

export interface AuditableBallotEntry {
    auditableBallot?: IAuditableBallot
    /** The ballot's audit seed (64 hex digits), in memory only: it opens the
     * ballot on a second device after an audit. */
    auditSeed?: string
    isBlankBallot: boolean
    auditStatus?: EBallotAuditStatus
    /** The audited ballot's Tracking ID, kept with it once the received
     * ballot is dropped with the audit. */
    auditedTracking?: IAuditedTracking
}

/** An audited ballot's Tracking ID, as this device checked it at review. */
export interface IAuditedTracking {
    trackingId: string
    shortLen: 8 | 12
    /** The 32-byte ballot ID, 64 hex digits. */
    digest: string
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
                auditSeed?: string
            }>
        ): AuditableBallotsState => {
            state[action.payload.electionId] = {
                auditableBallot: action.payload.auditableBallot,
                ...(action.payload.auditSeed ? {auditSeed: action.payload.auditSeed} : {}),
                isBlankBallot: action.payload.isBlankBallot,
                auditStatus: EBallotAuditStatus.PREPARED,
            }

            return state
        },
        markBallotAudited: (
            state,
            action: PayloadAction<{
                electionId: string
                ballotHash: string
                tracking?: IAuditedTracking
            }>
        ) => {
            const ballot = state[action.payload.electionId]
            if (ballot?.auditableBallot?.ballot_hash === action.payload.ballotHash) {
                ballot.auditStatus = EBallotAuditStatus.AUDITED
                if (action.payload.tracking) ballot.auditedTracking = action.payload.tracking
            }
        },
        clearAuditableBallot: (state, action: PayloadAction<string>) => {
            const ballot = state[action.payload]
            // The confirmation keeps only its non-identifying blank-ballot flag.
            if (ballot) state[action.payload] = {isBlankBallot: ballot.isBlankBallot}
        },
    },
})

export const {setAuditableBallot, markBallotAudited, clearAuditableBallot} =
    auditableBallotsSlice.actions

export const selectAuditableBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditStatus === EBallotAuditStatus.AUDITED
        ? undefined
        : state.auditableBallots[electionId]?.auditableBallot

export const selectBallotForAudit = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditableBallot

/** The audit seed of the ballot prepared for this election, if any. */
export const selectAuditSeed = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditSeed

export const selectAuditedTracking = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditedTracking

export const selectBallotAuditStatus = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.auditStatus

export const selectIsBlankBallot = (electionId: string) => (state: RootState) =>
    state.auditableBallots[electionId]?.isBlankBallot ?? false

export default auditableBallotsSlice.reducer
