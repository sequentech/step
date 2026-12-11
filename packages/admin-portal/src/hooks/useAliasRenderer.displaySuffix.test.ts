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

    const official = {labels: {kept: "yes"}}
    const finalTest = {
        labels: {display_name_suffix_i18n: {en: "(Final Test)", tl: "(Huling Pagsubok)"}},
    }
    const ert = {
        labels: {display_name_suffix: "ERT", display_name_suffix_i18n: {en: "(ERT)", tl: "(ERT)"}},
    }

    it("tells the official, final test and ERT events apart in English and Tagalog", () => {
        for (const language of ["en", "tl"]) {
            const names = [official, finalTest, ert].map((item) =>
                withDisplaySuffix("COMELEC 2028", item, language)
            )
            expect(new Set(names).size).toBe(3)
            expect(names[0]).toBe("COMELEC 2028")
        }
        expect(withDisplaySuffix("COMELEC 2028", finalTest, "en")).toBe("COMELEC 2028 (Final Test)")
        expect(withDisplaySuffix("COMELEC 2028", finalTest, "tl")).toBe(
            "COMELEC 2028 (Huling Pagsubok)"
        )
        expect(withDisplaySuffix("COMELEC 2028", ert, "en")).toBe("COMELEC 2028 (ERT)")
        expect(withDisplaySuffix("COMELEC 2028", ert, "tl")).toBe("COMELEC 2028 (ERT)")
    })

    it("uses English for another language, and the region's base language", () => {
        expect(withDisplaySuffix("COMELEC 2028", finalTest, "es")).toBe("COMELEC 2028 (Final Test)")
        expect(withDisplaySuffix("COMELEC 2028", finalTest, "tl-PH")).toBe(
            "COMELEC 2028 (Huling Pagsubok)"
        )
        expect(withDisplaySuffix("COMELEC 2028", finalTest)).toBe("COMELEC 2028 (Final Test)")
    })

    it("is never suffixed twice", () => {
        const once = withDisplaySuffix("COMELEC 2028", finalTest, "en")
        expect(withDisplaySuffix(once, finalTest, "en")).toBe(once)
    })
})
