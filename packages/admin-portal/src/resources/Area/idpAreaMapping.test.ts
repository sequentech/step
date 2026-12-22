// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {EVotingStatus, IElectionEventStatus} from "@sequentech/ui-core"
import {isVotingInProgress, keyFormat} from "./idpAreaMapping"

const status = (changes: Partial<IElectionEventStatus> = {}): IElectionEventStatus => ({
    voting_status: EVotingStatus.NOT_STARTED,
    kiosk_voting_status: EVotingStatus.NOT_STARTED,
    early_voting_status: EVotingStatus.CLOSED,
    telephone_voting_status: EVotingStatus.NOT_STARTED,
    ...changes,
})

describe("keyFormat", () => {
    it("joins the sources with the mapper's separator", () => {
        expect(keyFormat({sources: ["region", "precinct"], separator: ":"})).toBe(
            "<region>:<precinct>"
        )
        expect(keyFormat({sources: ["$nameid"], separator: ":"})).toBe("<$nameid>")
        expect(keyFormat({sources: [], separator: ":"})).toBe("")
    })
})

describe("isVotingInProgress", () => {
    it("is false before and after voting, or without a status", () => {
        expect(isVotingInProgress(undefined)).toBe(false)
        expect(isVotingInProgress(null)).toBe(false)
        expect(isVotingInProgress(status())).toBe(false)
    })

    it("is true when any channel is open or paused", () => {
        expect(isVotingInProgress(status({voting_status: EVotingStatus.OPEN}))).toBe(true)
        expect(isVotingInProgress(status({kiosk_voting_status: EVotingStatus.PAUSED}))).toBe(true)
        expect(isVotingInProgress(status({early_voting_status: EVotingStatus.OPEN}))).toBe(true)
        expect(isVotingInProgress(status({telephone_voting_status: EVotingStatus.OPEN}))).toBe(true)
    })
})
