// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {describe, expect, it, jest} from "@jest/globals"

jest.mock("@sequentech/ui-core", () => ({toBCP47: (locale: string) => locale}))

import {areaContent, areaPath, AreaRow, readAreas, searchAreas, sortAreas} from "./areas"

const ROWS: AreaRow[] = [
    ["north", null, "Región Norte"],
    ["north-1", 0, "District 1"],
    ["north-1-38", 1, "Section 0038"],
    ["north-1-387", 1, "Section 387"],
    ["north-2", 0, "District 2"],
    ["north-2-387", 4, "Section 387"],
    ["north-2-3870", 4, "Section 3870"],
    ["south", null, "Región Sur"],
]
const areas = readAreas(ROWS)
const find = (query: string) => searchAreas(areas, query).map(({id}) => id)

describe("readAreas", () => {
    it("places each area inside the one that contains it", () => {
        const section = areas[3]

        expect(areaPath(section).map(({label}) => label)).toEqual([
            "Región Norte",
            "District 1",
            "Section 387",
        ])
        expect(areas[0].inside.map(({id}) => id)).toEqual(["north-1", "north-2"])
        expect(areaPath(undefined)).toEqual([])
        expect(areaContent(areas[4]).map(({id}) => id)).toEqual([
            "north-2",
            "north-2-387",
            "north-2-3870",
        ])
    })
})

describe("searchAreas", () => {
    it("finds a number exactly before longer ones that start with it", () => {
        expect(find("387")).toEqual(["north-1-387", "north-2-387", "north-2-3870"])
    })

    it("lists those that match equally well by name when the areas are", () => {
        const towns = ["Town 294", "Town 2910", "Town 291", "Town 29"].map(
            (label): AreaRow => [label, null, label]
        )
        const found = searchAreas(sortAreas(readAreas(towns), "en"), "29")

        expect(found.map(({label}) => label)).toEqual([
            "Town 29",
            "Town 291",
            "Town 294",
            "Town 2910",
        ])
    })

    it("ignores leading zeros, accents and case", () => {
        expect(find("0387")).toEqual(find("387"))
        expect(find("38")[0]).toBe("north-1-38")
        expect(find("region NORTE")).toEqual(["north"])
    })

    it("narrows the search by the areas that contain the one searched for", () => {
        expect(find("district 2 section 387")).toEqual(["north-2-387", "north-2-3870"])
        expect(find("387 sur")).toEqual([])
    })

    it("does not find an area only by the name of one that contains it", () => {
        expect(find("norte")).toEqual(["north"])
    })

    it("finds nothing for a text that is in no area", () => {
        expect(find("999")).toEqual([])
    })

    it("offers the largest areas first when there is nothing to search for", () => {
        expect(find(" ").slice(0, 3)).toEqual(["north", "south", "north-1"])
    })
})
