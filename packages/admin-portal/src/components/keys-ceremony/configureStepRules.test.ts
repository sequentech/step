// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {canChooseAllElections, defaultTrusteeNames} from "./configureStepRules"

describe("canChooseAllElections", () => {
    it("is allowed for users without permission labels", () => {
        expect(canChooseAllElections(undefined)).toBe(true)
        expect(canChooseAllElections(null)).toBe(true)
        expect(canChooseAllElections([])).toBe(true)
    })

    it("is refused for users with permission labels", () => {
        expect(canChooseAllElections(["inspector-a"])).toBe(false)
        expect(canChooseAllElections(["label-a", "label-b"])).toBe(false)
    })
})

describe("defaultTrusteeNames", () => {
    it("selects every named trustee", () => {
        expect(
            defaultTrusteeNames([
                {name: "trustee3"},
                {name: "trustee1"},
                {name: null},
                {name: "trustee2"},
            ])
        ).toEqual(["trustee1", "trustee2", "trustee3"])
    })

    it("selects nothing until the trustees are loaded", () => {
        expect(defaultTrusteeNames(undefined)).toEqual([])
    })
})
