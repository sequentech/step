// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import type {IAuditableBallot} from "@sequentech/ui-core"
import reducer, {
    clearAuditableBallot,
    EBallotAuditStatus,
    markBallotAudited,
    setAuditableBallot,
} from "./auditableBallotsSlice"

const encrypt = setAuditableBallot({
    electionId: "election-1",
    auditableBallot: {ballot_hash: "hash"} as IAuditableBallot,
    isBlankBallot: true,
})

it("marks only the audited election's ballot, until it is encrypted again", () => {
    const prepared = reducer({}, encrypt)
    expect(prepared["election-1"]?.auditStatus).toBe(EBallotAuditStatus.PREPARED)
    expect(reducer(prepared, markBallotAudited("election-2"))).toEqual(prepared)

    const audited = reducer(prepared, markBallotAudited("election-1"))
    expect(audited["election-1"]?.auditStatus).toBe(EBallotAuditStatus.AUDITED)
    expect(reducer(audited, encrypt)).toEqual(prepared)
})

it("keeps only the blank-ballot flag of a cast ballot", () => {
    const cast = reducer(reducer({}, encrypt), clearAuditableBallot("election-1"))
    expect(cast).toEqual({"election-1": {isBlankBallot: true}})
    expect(reducer(cast, markBallotAudited("election-1"))).toEqual(cast)
})
