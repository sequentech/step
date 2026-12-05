// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {EReceiptsPolicy} from "@sequentech/ui-core"
import {offBallotBoxBallotId, sampleBallotId} from "./sampleBallotId"
import type {IBallotStyle} from "../store/ballotStyles/ballotStylesSlice"

// Stands in for sequent-core's reader, whose own tests cover it; the Storybook
// preview stories check the result against the real one.
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("@sequentech/ui-core"),
    normalizeBallotId: jest.fn((typed: string) => {
        const characters = typed.replace(/[-\s]/g, "").toUpperCase()
        return /^[0-9A-HJKMNP-TV-Z]{8}$/.test(characters)
            ? `${characters.slice(0, 4)}-${characters.slice(4)}`
            : null
    }),
}))

/** What `ballot_receipt.rs` writes: eight Crockford base32 characters in two groups. */
const REAL_FORMAT = /^[0-9A-HJKMNP-TV-Z]{4}-[0-9A-HJKMNP-TV-Z]{4}$/

// The sample the Architect showed in meta#15591, in the old format.
const PREVIEW_HASH = "6ecf2608ec0456d32ce6267c62de255511077e51f5a0f23c1ddc48caef6107a7"

const styleWith = (policy?: EReceiptsPolicy): IBallotStyle =>
    ({
        ballot_eml: {
            election_event_presentation: policy ? {receipts: {policy}} : {},
        },
    }) as unknown as IBallotStyle

describe("a sample Ballot ID", () => {
    it("has the real one's length, alphabet and grouping", () => {
        const id = sampleBallotId(PREVIEW_HASH)
        expect(id).toMatch(REAL_FORMAT)
        expect(id).toBe("DV7J-C27C")
    })

    // The vectors of `a_ballot_id_is_eight_unambiguous_characters_in_two_groups`,
    // so the sample writes 40 bits exactly as `format_ballot_id` does.
    it.each([
        ["0000000000", "0000-0000"],
        ["ffffffffff", "ZZZZ-ZZZZ"],
        ["00443214c7", "0123-4567"],
    ])("writes the 40 bits %s as the ballot box does: %s", (prefix, expected) => {
        expect(sampleBallotId(prefix + "0".repeat(54))).toBe(expected)
    })

    it("is the same for the same ballot", () => {
        expect(sampleBallotId(PREVIEW_HASH)).toBe(sampleBallotId(PREVIEW_HASH))
    })

    it.each(["", "6ecf2608e", "not-a-hash-at-all"])("is not made from %p", (hash) => {
        expect(sampleBallotId(hash)).toBeNull()
    })
})

describe("the Ballot ID of a ballot that never reaches the ballot box", () => {
    it("is a sample in the ballot box's format when the ballot box signs receipts", () => {
        expect(
            offBallotBoxBallotId(styleWith(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX), PREVIEW_HASH)
        ).toBe("DV7J-C27C")
    })

    it.each([
        ["receipts are disabled", styleWith(EReceiptsPolicy.DISABLED)],
        ["no receipt policy is set", styleWith()],
        ["there is no ballot style", undefined],
    ])("is the ballot hash, as a real one is, when %s", (_, style) => {
        expect(offBallotBoxBallotId(style, PREVIEW_HASH)).toBe(PREVIEW_HASH)
    })

    it("is empty while there is no ballot", () => {
        expect(offBallotBoxBallotId(styleWith(EReceiptsPolicy.SIGNED_BY_BALLOT_BOX), "")).toBe("")
    })
})
