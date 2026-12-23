// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it} from "@jest/globals"
import {getContestClassName, toValidClassName} from "./cssClassNameFormatter"

describe("toValidClassName", () => {
    it("adds the default prefix and drops spaces and unsupported characters", () => {
        expect(toValidClassName("Mayor 2026 / Año_1-a")).toBe("e-Mayor2026Ao_1-a")
    })

    it("cuts long names to 40 characters, prefix included", () => {
        const className = toValidClassName("a".repeat(60), "x-")

        expect(className).toHaveLength(40)
        expect(className.startsWith("x-a")).toBe(true)
    })
})

describe("getContestClassName", () => {
    it("names a contest after its external ID", () => {
        expect(getContestClassName("contest 1")).toBe("c-contest1")
    })

    it.each([undefined, null, "", " / "])("gives no class name for %p", (externalId) => {
        expect(getContestClassName(externalId)).toBe("")
    })
})
