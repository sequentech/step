// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {canChooseAllElections, defaultTrusteeNames, needsMoreTrustees} from "./configureStepRules"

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

    it("selects a name listed twice once, and skips empty names", () => {
        expect(
            defaultTrusteeNames([{name: "Bob"}, {name: ""}, {name: "Alice"}, {name: "Bob"}, {}])
        ).toEqual(["Alice", "Bob"])
    })
})

describe("needsMoreTrustees", () => {
    it("asks for more trustees than the threshold has", () => {
        expect(needsMoreTrustees(["Alice"], "2")).toBe(true)
        expect(needsMoreTrustees([], 2)).toBe(true)
        expect(needsMoreTrustees(undefined, 2)).toBe(true)
        expect(needsMoreTrustees(["Alice", "Bob"], "3")).toBe(true)
    })

    it("accepts as many trustees as the threshold or more", () => {
        expect(needsMoreTrustees(["Alice", "Bob"], "2")).toBe(false)
        expect(needsMoreTrustees(["Alice", "Bob", "Carol"], 2)).toBe(false)
    })

    it("leaves an invalid threshold to the threshold field", () => {
        expect(needsMoreTrustees([], "")).toBe(false)
        expect(needsMoreTrustees([], "1")).toBe(false)
        expect(needsMoreTrustees([], "2.5")).toBe(false)
    })
})
