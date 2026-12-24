// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {keyFormat} from "./idpAreaMapping"

describe("keyFormat", () => {
    it("joins the sources with the mapper's separator", () => {
        expect(keyFormat({sources: ["region", "precinct"], separator: ":"})).toBe(
            "<region>:<precinct>"
        )
        expect(keyFormat({sources: ["$nameid"], separator: ":"})).toBe("<$nameid>")
        expect(keyFormat({sources: [], separator: ":"})).toBe("")
    })
})
