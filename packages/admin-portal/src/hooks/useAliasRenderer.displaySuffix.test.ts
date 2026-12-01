// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {MISSING_ALIAS, withDisplaySuffix} from "./useAliasRenderer"

// usePresentationName reads records through react-admin, which this Jest
// setup cannot load (an ES-module dependency); no record is read here.
jest.mock("react-admin", () => ({useGetOne: () => ({data: undefined})}))

describe("an event's display name", () => {
    it("is followed by the suffix its labels carry, the ERT event's ERT", () => {
        expect(withDisplaySuffix("COMELEC 2028", {labels: {display_name_suffix: "ERT"}})).toBe(
            "COMELEC 2028 ERT"
        )
    })

    it("is left alone without that label, whatever the name says", () => {
        expect(withDisplaySuffix("COMELEC 2028", {})).toBe("COMELEC 2028")
        expect(withDisplaySuffix("COMELEC 2028", {labels: null})).toBe("COMELEC 2028")
        expect(withDisplaySuffix("COMELEC 2028", {labels: {display_name_suffix: " "}})).toBe(
            "COMELEC 2028"
        )
        expect(withDisplaySuffix("COMELEC 2028", {labels: {display_name_suffix: 7}})).toBe(
            "COMELEC 2028"
        )
        expect(withDisplaySuffix("BANGKOK PCG TEST", {})).toBe("BANGKOK PCG TEST")
        expect(withDisplaySuffix(MISSING_ALIAS, {labels: {display_name_suffix: "ERT"}})).toBe(
            MISSING_ALIAS
        )
    })
})
