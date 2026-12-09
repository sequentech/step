// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    EReceiptsPolicy,
    IAuditableBallot,
    IBallotStyle,
    IReceivedBallot,
    sampleBallotId,
} from "@sequentech/ui-core"
import {resetSequentCore, sequentCore} from "../__mocks__/sequentCore"
import {auditedBallotId} from "./auditedBallotId"

const HASH = "6ecf2608ec0456d32ce6267c62de255511077e51f5a0f23c1ddc48caef6107a7"
const KEY = {key_id: "box-key", public_key: "box-public-key"}

const style = (policy?: EReceiptsPolicy, isDemo = false): IBallotStyle =>
    ({
        id: "style",
        ballot_box_key: KEY,
        public_key: {public_key: "election-key", is_demo: isDemo},
        election_event_presentation: policy ? {receipts: {policy}} : {},
    }) as unknown as IBallotStyle

const receipt = (overrides: Partial<IReceivedBallot> = {}): IReceivedBallot => ({
    tenant_id: "tenant",
    election_event_id: "event",
    election_id: "election",
    ballot_hash: HASH,
    voter_signing_pk: "voter-key",
    voter_ballot_signature: "voter-signature",
    received_at: "2026-12-03T00:00:00Z",
    key_id: "box-key",
    received_signature: "box-signature",
    ballot_id: "QR9T-1M51",
    ...overrides,
})

const ballot = (configStyle: IBallotStyle, received?: IReceivedBallot): IAuditableBallot =>
    ({config: configStyle, ballot_hash: HASH, received_ballot: received}) as IAuditableBallot

beforeEach(() => {
    resetSequentCore()
    jest.spyOn(console, "log").mockImplementation(() => undefined)
})
afterEach(() => jest.restoreAllMocks())

it("is the ID the ballot box's receipt proves, checked with the published key", () => {
    const signed = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
    sequentCore.verify_received_ballot_js.mockReturnValue("QR9T-1M51")
    expect(auditedBallotId(ballot(signed, receipt()), signed, HASH, false)).toBe("QR9T-1M51")
    expect(sequentCore.verify_received_ballot_js).toHaveBeenCalledWith(KEY, receipt())
})

it("rejects a receipt the published ballot box key did not sign", () => {
    const signed = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
    sequentCore.verify_received_ballot_js.mockImplementation(() => {
        throw new Error("Error verifying the received ballot: invalid signature")
    })
    expect(auditedBallotId(ballot(signed, receipt()), signed, HASH, false)).toBeNull()
})

it("rejects a receipt for another ballot, or without a published key", () => {
    const signed = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
    const other = receipt({ballot_hash: "0".repeat(64)})
    expect(auditedBallotId(ballot(signed, other), signed, HASH, false)).toBeNull()
    const keyless = {...signed, ballot_box_key: undefined}
    expect(auditedBallotId(ballot(keyless, receipt()), keyless, HASH, false)).toBeNull()
    expect(sequentCore.verify_received_ballot_js).not.toHaveBeenCalled()
})

it("is the portal's sample for a demo or preview ballot under signed receipts", () => {
    const demo = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX, true)
    expect(auditedBallotId(ballot(demo), demo, HASH, false)).toBe(sampleBallotId(HASH))
    const preview = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
    expect(auditedBallotId(ballot(preview), preview, HASH, true)).toBe("DV7J-C27C")
})

it("is the ballot hash without receipts, or for an older file without its receipt", () => {
    const plain = style()
    expect(auditedBallotId(ballot(plain), plain, HASH, false)).toBe(HASH)
    const signed = style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX)
    expect(auditedBallotId(ballot(signed), signed, HASH, false)).toBe(HASH)
})
