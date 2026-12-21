// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {EReceiptsPolicy} from "../types/ElectionEventPresentation"
import type {IBallotStyle} from "../types/CoreTypes"
import {isBallotHash, isMatchingBallotId, isSignedReceiptsStyle, sampleBallotId} from "./ballotId"

// Stands in for sequent-core's reader, which its own tests cover.
jest.mock("./wasm", () => ({
    normalizeBallotId: (typed: string) => {
        const characters = typed
            .replace(/[-\s]/g, "")
            .toUpperCase()
            .replace(/O/g, "0")
            .replace(/[IL]/g, "1")
        return /^[0-9A-HJKMNP-TV-Z]{8}$/.test(characters)
            ? `${characters.slice(0, 4)}-${characters.slice(4)}`
            : null
    },
}))

const HASH = "6ecf2608ec0456d32ce6267c62de255511077e51f5a0f23c1ddc48caef6107a7"

describe("sampleBallotId", () => {
    it("writes a hash's first 40 bits in the ballot box's format", () => {
        expect(sampleBallotId(HASH)).toBe("DV7J-C27C")
    })

    // The vectors of `format_ballot_id` in sequent-core.
    it.each([
        ["0000000000", "0000-0000"],
        ["ffffffffff", "ZZZZ-ZZZZ"],
        ["00443214c7", "0123-4567"],
    ])("writes %s as %s", (prefix, expected) => {
        expect(sampleBallotId(prefix + "0".repeat(54))).toBe(expected)
    })

    it.each(["", "6ecf2608e", "not-a-hash"])("is not made from %p", (hash) => {
        expect(sampleBallotId(hash)).toBeNull()
    })
})

describe("isMatchingBallotId", () => {
    const ballot = {ballotId: "DV7J-C27C", ballotHash: HASH}

    it.each(["DV7J-C27C", "dv7jc27c", " DV7J C27C ", "dv7j-c27c"])("accepts %p", (typed) => {
        expect(isMatchingBallotId(ballot, typed)).toBe(true)
    })

    it("reads O as 0 and I or L as 1, as the ballot box does", () => {
        expect(isMatchingBallotId({ballotId: "0123-4567", ballotHash: HASH}, "O123-4567")).toBe(
            true
        )
        expect(isMatchingBallotId({ballotId: "0123-4567", ballotHash: HASH}, "0l23-4567")).toBe(
            true
        )
    })

    it("still accepts the long ballot hash, in any case", () => {
        expect(isMatchingBallotId(ballot, HASH)).toBe(true)
        expect(isMatchingBallotId(ballot, HASH.toUpperCase())).toBe(true)
    })

    it.each(["", "DV7J-C27D", "DV7J", `0${HASH.slice(1)}`])("rejects %p", (typed) => {
        expect(isMatchingBallotId(ballot, typed)).toBe(false)
    })

    it("matches a ballot without receipts, whose Ballot ID is its hash", () => {
        expect(isMatchingBallotId({ballotId: HASH, ballotHash: HASH}, HASH)).toBe(true)
        expect(isMatchingBallotId({ballotId: HASH, ballotHash: HASH}, "DV7J-C27C")).toBe(false)
    })
})

it("knows a long ballot hash and the signed receipts policy", () => {
    expect(isBallotHash(HASH)).toBe(true)
    expect(isBallotHash(HASH + HASH)).toBe(true)
    expect(isBallotHash("DV7J-C27C")).toBe(false)
    const style = (policy?: EReceiptsPolicy) =>
        ({election_event_presentation: {receipts: {policy}}}) as unknown as IBallotStyle
    expect(isSignedReceiptsStyle(style(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX))).toBe(true)
    expect(isSignedReceiptsStyle(style())).toBe(false)
    expect(isSignedReceiptsStyle(undefined)).toBe(false)
})
