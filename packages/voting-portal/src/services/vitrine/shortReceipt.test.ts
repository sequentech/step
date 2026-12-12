// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {recordLogTime, shortReceiptMinutes} from "./shortReceipt"

describe("shortReceiptMinutes", () => {
    const policy = {epoch: 600, cosignMax: 10}

    it("counts to the end of the entry's epoch plus cosign-max", () => {
        // Signed in at 1,000 s: the epoch ends at 1,200 s, the landmark is
        // signed by 1,210 s. At 1,000 s that is 3.5 minutes away.
        expect(shortReceiptMinutes(policy, 1000, 1_000_000)).toBe(4)
        expect(shortReceiptMinutes(policy, 1000, 1_150_000)).toBe(1)
    })

    it("says nothing once the landmark should be out, or without a time", () => {
        expect(shortReceiptMinutes(policy, 1000, 1_210_000)).toBeUndefined()
        expect(shortReceiptMinutes(policy, undefined, 0)).toBeUndefined()
        expect(shortReceiptMinutes(undefined, 1000, 0)).toBeUndefined()
    })

    it("reads the log time from the earliest witness cosignature", () => {
        expect(
            recordLogTime(
                new Map([
                    ["w1", 50],
                    ["w2", 40],
                ])
            )
        ).toBe(40)
        expect(recordLogTime(new Map())).toBeUndefined()
    })
})
