// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
// The table's styles pull in react-admin, which jest does not transform.
jest.mock("@/components/styles/WizardStyles", () => ({WizardStyles: {}}))

import {areaSbeiRoster, hasSbeiSigned, resolveAreaSbeiRoster} from "./MiruSignatures"

const NORTH = "a0000000-0000-4000-8000-000000000001"
const SOUTH = "a0000000-0000-4000-8000-000000000002"
const ROSTER = ["sbei-1", "sbei-2", "sbei-3"]
const KEY = "roster"

const area = (id: string, annotations: unknown) => ({id, annotations})
const withRoster = (id: string, roster: unknown = JSON.stringify(ROSTER)) =>
    area(id, {"miru:area-trustee-users": roster})

describe("areaSbeiRoster", () => {
    it("reads the roster an area stores as a JSON string", () => {
        expect(areaSbeiRoster(withRoster(NORTH))).toEqual(ROSTER)
    })

    it("reads an area whose annotations are themselves serialized (tally snapshot)", () => {
        const annotations = JSON.stringify({"miru:area-trustee-users": JSON.stringify(ROSTER)})
        expect(areaSbeiRoster(area(NORTH, annotations))).toEqual(ROSTER)
    })

    it("reads an already decoded roster", () => {
        expect(areaSbeiRoster(withRoster(NORTH, ROSTER))).toEqual(ROSTER)
    })

    it("keeps an empty roster empty", () => {
        expect(areaSbeiRoster(withRoster(NORTH, "[]"))).toEqual([])
    })

    it.each([
        ["no area", null],
        ["no annotations", area(NORTH, null)],
        ["no roster", area(NORTH, {})],
        ["serialized annotations without a roster", area(NORTH, "{}")],
        ["unparseable annotations", area(NORTH, "{not json")],
        ["an unparseable roster", withRoster(NORTH, "[not json")],
        ["a roster that is not a list", withRoster(NORTH, JSON.stringify({sbei: "sbei-1"}))],
        ["a roster of a number", withRoster(NORTH, 3)],
    ])("has no roster with %s", (_, value) => {
        expect(areaSbeiRoster(value)).toBeNull()
    })

    it("drops blank, non-text and repeated members", () => {
        const roster = JSON.stringify(["sbei-1", "", "  ", 7, null, {id: "x"}, "sbei-2", "sbei-1"])
        expect(areaSbeiRoster(withRoster(NORTH, roster))).toEqual(["sbei-1", "sbei-2"])
    })
})

describe("resolveAreaSbeiRoster", () => {
    it("uses the live area of the selected package", () => {
        expect(resolveAreaSbeiRoster(NORTH, withRoster(NORTH), area(NORTH, "{}"))).toEqual(ROSTER)
    })

    it("does not let the snapshot replace an authoritative empty live roster", () => {
        expect(resolveAreaSbeiRoster(NORTH, withRoster(NORTH, "[]"), withRoster(NORTH))).toEqual([])
    })

    it("does not let the snapshot replace a live area without a roster", () => {
        expect(resolveAreaSbeiRoster(NORTH, area(NORTH, {}), withRoster(NORTH))).toBeNull()
    })

    it("ignores a live area of another package (stale navigation)", () => {
        expect(resolveAreaSbeiRoster(NORTH, withRoster(SOUTH, '["sbei-9"]'), null)).toBeNull()
    })

    it("falls back to the decoded snapshot of the same area while the live one is unavailable", () => {
        const snapshot = area(
            NORTH,
            JSON.stringify({"miru:area-trustee-users": JSON.stringify(ROSTER)})
        )
        expect(resolveAreaSbeiRoster(NORTH, withRoster(SOUTH, '["sbei-9"]'), snapshot)).toEqual(
            ROSTER
        )
        expect(resolveAreaSbeiRoster(NORTH, undefined, snapshot)).toEqual(ROSTER)
    })

    it("ignores a snapshot of another area", () => {
        expect(resolveAreaSbeiRoster(NORTH, undefined, withRoster(SOUTH))).toBeNull()
    })

    it("has no roster without a selected area", () => {
        expect(resolveAreaSbeiRoster(undefined, withRoster(NORTH), withRoster(NORTH))).toBeNull()
        expect(resolveAreaSbeiRoster("", withRoster(NORTH), withRoster(NORTH))).toBeNull()
    })
})

describe("hasSbeiSigned", () => {
    const signature = (sbei_miru_id: string, pub_key = KEY, value = "c2lnbmF0dXJl") => ({
        sbei_miru_id,
        pub_key,
        signature: value,
    })

    it("counts a signature with both the signature and the public key", () => {
        expect(hasSbeiSigned([signature("sbei-1")], "sbei-1")).toBe(true)
    })

    it("does not count an entry without a signature or a public key", () => {
        expect(hasSbeiSigned([signature("sbei-1", KEY, "")], "sbei-1")).toBe(false)
        expect(hasSbeiSigned([signature("sbei-1", "")], "sbei-1")).toBe(false)
    })

    it("finds a complete entry after an incomplete one of the same member", () => {
        expect(hasSbeiSigned([signature("sbei-1", "", ""), signature("sbei-1")], "sbei-1")).toBe(
            true
        )
    })

    it("does not count another member's signature", () => {
        expect(hasSbeiSigned([signature("sbei-2")], "sbei-1")).toBe(false)
    })

    it("tolerates missing and malformed signature lists", () => {
        expect(hasSbeiSigned(undefined, "sbei-1")).toBe(false)
        expect(hasSbeiSigned(null, "sbei-1")).toBe(false)
        expect(hasSbeiSigned([null, 3, {}] as never, "sbei-1")).toBe(false)
    })
})
