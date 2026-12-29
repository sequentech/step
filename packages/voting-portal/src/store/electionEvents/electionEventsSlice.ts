// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {createSlice, PayloadAction} from "@reduxjs/toolkit"
import {RootState} from "../store"
import {IElectionEventPresentation} from "@sequentech/ui-core"

export interface IElectionEvent {
    alias?: string | null
    annotations?: string | null
    audit_election_event_id?: string
    bulletin_board_reference?: string | null
    created_at?: string | null
    dates?: string | null
    description?: string | null
    elections?: Array<string | null>
    elections_aggregate?: string | null
    encryption_protocol?: string | null
    id: string
    is_archived?: boolean | null
    is_audit?: boolean | null
    labels?: string | null
    name?: string | null
    presentation?: IElectionEventPresentation | null
    public_key?: string | null
    statistics?: string | null
    status?: string | null
    tenant_id?: string
    updated_at?: string | null
    user_boards?: string | null
    voting_channels?: string | null
}

export interface ElectionEventState {
    [electionEventId: string]: IElectionEvent | undefined
}

const initialState: ElectionEventState = {}

export const electionEventSlice = createSlice({
    name: "electionEvent",
    initialState,
    reducers: {
        setElectionEvent: (
            state: ElectionEventState,
            action: PayloadAction<IElectionEvent>
        ): ElectionEventState => {
            // A record without presentation (e.g. no allowed published ballots)
            // must not wipe the presentation seeded from the public event
            // config, or the portal loses its language_conf and falls back to
            // English only.
            const previous = state[action.payload.id]
            state[action.payload.id] = {
                ...action.payload,
                presentation: action.payload.presentation ?? previous?.presentation,
            }
            return state
        },
        seedElectionEvent: (
            state: ElectionEventState,
            action: PayloadAction<IElectionEvent>
        ): ElectionEventState => {
            const stored = state[action.payload.id]
            if (!stored) {
                state[action.payload.id] = action.payload
            } else if (!stored.presentation) {
                // The record of a voter without published ballots may come first.
                stored.presentation = action.payload.presentation
            }
            return state
        },
    },
})

export const {seedElectionEvent, setElectionEvent} = electionEventSlice.actions

export const selectElectionEventById =
    (electionEventId: string | undefined) => (state: RootState) => {
        if (electionEventId) {
            return state.electionEvent[electionEventId]
        }
        return undefined
    }

export default electionEventSlice.reducer
