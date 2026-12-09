// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import type {IAuditableBallot, IVoterCredential} from "@sequentech/ui-core"
import reducer, {
    AuditableBallotsState,
    EBallotAuditStatus,
    markBallotAudited,
    setAuditableBallot,
    setBallotVoterSignature,
} from "./auditableBallotsSlice"

const BALLOT_HASH = "0123456789abcdef".repeat(4)
const CREDENTIAL = {signature: "issuer-signature"} as IVoterCredential
const SIGNATURE = {
    electionId: "election-1",
    ballotHash: BALLOT_HASH,
    voterSigningPk: "voter-key",
    voterBallotSignature: "voter-signature",
    voterCredential: CREDENTIAL,
}

const prepared = (): AuditableBallotsState =>
    reducer(
        {},
        setAuditableBallot({
            electionId: "election-1",
            auditableBallot: {ballot_hash: BALLOT_HASH} as IAuditableBallot,
            isBlankBallot: false,
        })
    )

it("adds the voter's signature and credential to the ballot under review", () => {
    const state = reducer(prepared(), setBallotVoterSignature(SIGNATURE))

    expect(state["election-1"]).toEqual({
        auditableBallot: {
            ballot_hash: BALLOT_HASH,
            voter_signing_pk: "voter-key",
            voter_ballot_signature: "voter-signature",
            voter_credential: CREDENTIAL,
        },
        isBlankBallot: false,
        auditStatus: EBallotAuditStatus.PREPARED,
    })
})

it("leaves a ballot that replaced the signed one, or another election's, as it is", () => {
    const state = prepared()

    expect(
        reducer(state, setBallotVoterSignature({...SIGNATURE, ballotHash: "f".repeat(64)}))
    ).toEqual(state)
    expect(
        reducer(state, setBallotVoterSignature({...SIGNATURE, electionId: "election-2"}))
    ).toEqual(state)
})

it("does not make an audited ballot castable again", () => {
    const audited = reducer(
        prepared(),
        markBallotAudited({electionId: "election-1", ballotHash: BALLOT_HASH})
    )

    const state = reducer(audited, setBallotVoterSignature(SIGNATURE))

    expect(state).toEqual(audited)
    expect(state["election-1"]?.auditStatus).toBe(EBallotAuditStatus.AUDITED)
})
