// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {compareStableTreeOrder, sortStableTreeOrder} from "./stableTreeOrder"

const official = {id: "c", name: "Official", created_at: "2026-11-01T10:00:00Z"}
const finalTest = {id: "a", name: "Final Test", created_at: "2026-11-02T10:00:00Z"}
const ert = {id: "b", name: "ERT", created_at: "2026-11-03T10:00:00+00:00"}

const permutations = <T>(items: T[]): T[][] =>
    items.length <= 1
        ? [items]
        : items.flatMap((item, i) =>
              permutations([...items.slice(0, i), ...items.slice(i + 1)]).map((rest) => [
                  item,
                  ...rest,
              ])
          )

describe("sortStableTreeOrder", () => {
    it("orders by creation date, oldest first", () => {
        expect(sortStableTreeOrder([ert, official, finalTest]).map((e) => e.id)).toEqual([
            "c",
            "a",
            "b",
        ])
    })

    it("gives the same order whatever order the rows arrive in", () => {
        for (const input of permutations([official, finalTest, ert])) {
            expect(sortStableTreeOrder(input).map((e) => e.id)).toEqual(["c", "a", "b"])
        }
    })

    it("breaks creation-date ties by name, then by id", () => {
        const at = "2026-11-01T10:00:00Z"
        const items = [
            {id: "2", name: "Beta", created_at: at},
            {id: "9", name: "Alpha", created_at: at},
            {id: "1", name: "Beta", created_at: at},
        ]
        for (const input of permutations(items)) {
            expect(sortStableTreeOrder(input).map((e) => e.id)).toEqual(["9", "1", "2"])
        }
    })

    it("compares instants, not timestamp strings", () => {
        const earlier = {id: "z", name: "Z", created_at: "2026-11-01T12:00:00+02:00"}
        const later = {id: "y", name: "Y", created_at: "2026-11-01T11:00:00Z"}
        expect(sortStableTreeOrder([later, earlier]).map((e) => e.id)).toEqual(["z", "y"])
    })

    it("puts rows without a creation date last, still ordered by name and id", () => {
        const noDateB = {id: "n2", name: "B", created_at: null}
        const noDateA = {id: "n1", name: "A"}
        for (const input of permutations([noDateB, ert, noDateA, official])) {
            expect(sortStableTreeOrder(input).map((e) => e.id)).toEqual(["c", "b", "n1", "n2"])
        }
    })

    it("does not mutate its input", () => {
        const input = [ert, official]
        sortStableTreeOrder(input)
        expect(input).toEqual([ert, official])
    })

    it("is a consistent comparator", () => {
        expect(compareStableTreeOrder(official, official)).toBe(0)
        expect(compareStableTreeOrder(official, ert)).toBe(-1)
        expect(compareStableTreeOrder(ert, official)).toBe(1)
    })
})
