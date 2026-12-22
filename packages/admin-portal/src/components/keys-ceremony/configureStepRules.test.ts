// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    availableSelectedTrustees,
    canChooseAllElections,
    createKeysErrorMessage,
    defaultTrusteeNames,
    needsMoreTrustees,
    trusteeShortfall,
    unavailableTrustees,
} from "./configureStepRules"
import {CreateKeysError} from "../../types/ceremonies"

describe("createKeysErrorMessage", () => {
    it("keeps the permission label messages", () => {
        expect(createKeysErrorMessage(CreateKeysError.PERMISSION_LABELS)).toBe(
            "keysGeneration.configureStep.errorPermisionLabels"
        )
        expect(createKeysErrorMessage(CreateKeysError.ALL_ELECTIONS_WITH_PERMISSION_LABELS)).toBe(
            "keysGeneration.configureStep.errorAllElectionsPermissionLabels"
        )
    })

    it("asks to retry once the HSM runners register or the reset finishes", () => {
        expect(createKeysErrorMessage("trustee-runner-not-registered")).toBe(
            "keysGeneration.configureStep.errorTrusteeRunnerNotRegistered"
        )
        expect(createKeysErrorMessage("tenant-resetting")).toBe(
            "keysGeneration.configureStep.errorTenantResetting"
        )
    })

    it("leaves a success or an unknown error to the generic handling", () => {
        expect(createKeysErrorMessage(undefined)).toBeNull()
        expect(createKeysErrorMessage(null)).toBeNull()
        expect(createKeysErrorMessage("")).toBeNull()
        expect(createKeysErrorMessage("something else")).toBeNull()
    })
})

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

describe("unavailableTrustees", () => {
    it("lists the selected names the latest list no longer has", () => {
        expect(unavailableTrustees(["Alice", "Carol"], ["Alice", "Bob"])).toEqual(["Carol"])
        expect(unavailableTrustees(["Alice", "Bob"], ["Alice", "Bob"])).toEqual([])
        expect(unavailableTrustees(undefined, ["Alice"])).toEqual([])
    })
})

describe("availableSelectedTrustees", () => {
    it("keeps only listed names, each once, and adds none", () => {
        expect(availableSelectedTrustees(["Carol", "Alice", "Alice"], ["Alice", "Bob"])).toEqual([
            "Alice",
        ])
        expect(availableSelectedTrustees(null, ["Alice", "Bob"])).toEqual([])
    })
})

describe("trusteeShortfall", () => {
    it("asks to add trustees when fewer than two distinct ones exist", () => {
        expect(trusteeShortfall(["Alice"], 2, ["Alice"])).toBe("addTrustees")
        expect(trusteeShortfall([], "3", [])).toBe("addTrustees")
    })

    it("does not suggest lowering a threshold that is already the minimum", () => {
        expect(trusteeShortfall(["Alice"], "2", ["Alice", "Bob"])).toBe("selectMore")
    })

    it("suggests either way out above the minimum", () => {
        expect(trusteeShortfall(["Alice", "Bob"], "3", ["Alice", "Bob", "Carol"])).toBe(
            "selectMoreOrLowerThreshold"
        )
    })

    it("does not count unavailable trustees", () => {
        expect(trusteeShortfall(["Alice", "Carol"], 2, ["Alice", "Bob"])).toBe("selectMore")
    })

    it("is satisfied by enough available trustees", () => {
        expect(trusteeShortfall(["Alice", "Bob"], 2, ["Alice", "Bob"])).toBeNull()
    })
})
