// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The embed answers the portal's list filters and Hasura `where`/`order_by` arguments from a
// test's rows, the way the server would, and refuses every write.
import {memoryDataProvider, orderedBy, ReadOnlyError, satisfies} from "./memoryData"
import type {Row} from "./protocol"

const ids = (rows: Row[]) => rows.map(({id}) => id)

const rows: Row[] = [
    {
        id: "r1",
        name: "North Ward",
        seats: 3,
        opened: "2026-01-02",
        status: null,
        labels: ["urban", "large"],
        presentation: {i18n: {en: {name: "North"}}, order: 1},
    },
    {
        id: "r2",
        name: "south ward",
        seats: 10,
        opened: "2026-01-10",
        status: "open",
        labels: ["rural"],
        presentation: {i18n: {es: {name: "Sur"}}},
    },
    {id: "r3", name: "East", seats: 2, opened: undefined, status: "closed", labels: []},
]

const where = (expression: unknown) => ids(rows.filter((row) => satisfies(row, expression)))

describe("satisfies: Hasura comparison operators", () => {
    test.each([
        ["_eq", {seats: {_eq: 3}}, ["r1"]],
        ["_neq", {seats: {_neq: 3}}, ["r2", "r3"]],
        ["_in", {id: {_in: ["r1", "r3"]}}, ["r1", "r3"]],
        ["_in of a non-list", {id: {_in: "r1"}}, []],
        ["_nin", {id: {_nin: ["r1"]}}, ["r2", "r3"]],
        ["_nin of a non-list", {id: {_nin: "r1"}}, []],
        ["_is_null true", {status: {_is_null: true}}, ["r1"]],
        ["_is_null false", {status: {_is_null: false}}, ["r2", "r3"]],
        // Numbers compare as numbers, not as text ("10" < "3").
        ["_gt numbers", {seats: {_gt: 3}}, ["r2"]],
        ["_gte numbers", {seats: {_gte: 3}}, ["r1", "r2"]],
        ["_lt numbers", {seats: {_lt: 3}}, ["r3"]],
        ["_lte numbers", {seats: {_lte: 3}}, ["r1", "r3"]],
        // A missing value is never ordered against an operand.
        ["_gt text, missing excluded", {opened: {_gt: "2026-01-05"}}, ["r2"]],
        ["_gte text", {opened: {_gte: "2026-01-02"}}, ["r1", "r2"]],
        ["_lt text", {opened: {_lt: "2026-01-05"}}, ["r1"]],
        ["_lte text", {opened: {_lte: "2026-01-10"}}, ["r1", "r2"]],
        ["_ilike ignores case and %", {name: {_ilike: "%WARD%"}}, ["r1", "r2"]],
        ["_like", {name: {_like: "%east%"}}, ["r3"]],
        ["_like on a missing value", {status: {_like: "%"}}, ["r2", "r3"]],
        ["_contains a list", {labels: {_contains: ["urban"]}}, ["r1"]],
        ["_contains every item", {labels: {_contains: ["urban", "rural"]}}, []],
        ["_contains an object", {presentation: {_contains: {i18n: {en: {}}}}}, ["r1"]],
        ["_contains a scalar in an object", {presentation: {_contains: {order: 1}}}, ["r1"]],
        ["_contains a scalar in a list", {labels: {_contains: "rural"}}, ["r2"]],
        ["_contains a list in a scalar", {name: {_contains: ["East"]}}, []],
        ["_contains an object in a list", {labels: {_contains: {a: 1}}}, []],
        ["_has_key", {presentation: {_has_key: "order"}}, ["r1"]],
        ["_has_key of a non-object", {labels: {_has_key: "0"}}, []],
        // `_cast: {String: …}` compares the value's JSON text.
        ["_cast to text", {presentation: {_cast: {String: {_ilike: "%sur%"}}}}, ["r2"]],
        ["_cast of a missing value", {status: {_cast: {String: {_is_null: true}}}}, ["r1"]],
        ["_cast to another type matches", {seats: {_cast: {Int: {_eq: 0}}}}, ["r1", "r2", "r3"]],
        ["_cast of a non-object matches", {seats: {_cast: "String"}}, ["r1", "r2", "r3"]],
        ["an unmodelled operator matches", {name: {_similar: "x"}}, ["r1", "r2", "r3"]],
        ["several operators all apply", {seats: {_gt: 2, _lt: 10}}, ["r1"]],
    ])("%s", (_name, expression, expected) => {
        expect(where(expression)).toEqual(expected)
    })
})

describe("satisfies: boolean expressions", () => {
    test("no expression, or one that is not an object, matches every row", () => {
        expect(where(undefined)).toEqual(["r1", "r2", "r3"])
        expect(where([{id: {_eq: "r1"}}])).toEqual(["r1", "r2", "r3"])
    })

    test("_and needs every part, _or any part; a single part need not be a list", () => {
        expect(where({_and: [{seats: {_gt: 2}}, {status: {_eq: "open"}}]})).toEqual(["r2"])
        expect(where({_and: {seats: {_gt: 2}}})).toEqual(["r1", "r2"])
        expect(where({_or: [{id: {_eq: "r1"}}, {id: {_eq: "r3"}}]})).toEqual(["r1", "r3"])
        expect(where({_or: {id: {_eq: "r2"}}})).toEqual(["r2"])
        // Parts that are not expressions are left out.
        expect(where({_or: [null, "x"]})).toEqual([])
        expect(where({_and: [null, "x"]})).toEqual(["r1", "r2", "r3"])
    })

    test("_not negates its expression, and a malformed one matches", () => {
        expect(where({_not: {id: {_eq: "r1"}}})).toEqual(["r2", "r3"])
        expect(where({_not: true})).toEqual(["r1", "r2", "r3"])
    })

    test("a plain value or a relationship's expression is not followed: it matches", () => {
        expect(where({id: "r1"})).toEqual(["r1", "r2", "r3"])
        expect(where({election: {id: {_eq: "nowhere"}}})).toEqual(["r1", "r2", "r3"])
    })
})

describe("orderedBy", () => {
    test("without terms, the rows keep their order", () => {
        expect(orderedBy(rows, undefined)).toBe(rows)
        expect(orderedBy(rows, [{seats: {nested: "asc"}}])).toBe(rows)
    })

    test("sorts numbers as numbers and text naturally, either way", () => {
        expect(ids(orderedBy(rows, {seats: "asc"}))).toEqual(["r3", "r1", "r2"])
        expect(ids(orderedBy(rows, {seats: "desc"}))).toEqual(["r2", "r1", "r3"])
        const items = [{id: "item10"}, {id: "item2"}, {id: "item1"}]
        expect(ids(orderedBy(items, {id: "asc"}))).toEqual(["item1", "item2", "item10"])
        // Does not sort the caller's rows in place.
        expect(ids(items)).toEqual(["item10", "item2", "item1"])
    })

    test("missing values go last ascending and first descending", () => {
        expect(ids(orderedBy(rows, {status: "asc"}))).toEqual(["r3", "r2", "r1"])
        expect(ids(orderedBy(rows, {status: "desc_nulls_first"}))).toEqual(["r1", "r2", "r3"])
        const twoMissing = [{id: "a"}, {id: "b", rank: 1}, {id: "c"}]
        expect(ids(orderedBy(twoMissing, {rank: "asc"}))).toEqual(["b", "a", "c"])
    })

    test("a later term breaks the ties of an earlier one", () => {
        const tied = [
            {id: "a", group: 1, rank: 2},
            {id: "b", group: 2, rank: 1},
            {id: "c", group: 1, rank: 1},
            {id: "d", group: 1, rank: 1},
        ]
        expect(ids(orderedBy(tied, [{group: "asc"}, {rank: "asc"}]))).toEqual(["c", "d", "a", "b"])
        expect(ids(orderedBy(tied, {group: "desc", rank: "desc"}))).toEqual(["b", "a", "c", "d"])
    })
})

describe("memoryDataProvider", () => {
    const provider = memoryDataProvider({sequent_backend_area: rows})
    const list = (filter: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
        provider
            .getList("sequent_backend_area", {filter, ...extra} as never)
            .then(({data, total}) => ({ids: ids(data as Row[]), total}))

    test("without pagination, every matching row is one page", async () => {
        expect(await list({})).toEqual({ids: ["r1", "r2", "r3"], total: 3})
        expect(await list({id: "none"})).toEqual({ids: [], total: 0})
    })

    test("pages through the sorted rows and reports the total", async () => {
        const page = {sort: {field: "seats", order: "ASC"}, pagination: {page: 2, perPage: 2}}
        expect(await list({}, page)).toEqual({ids: ["r2"], total: 3})
        // A sort without a field keeps the rows' order.
        expect(await list({}, {sort: {field: "", order: "ASC"}})).toEqual({
            ids: ["r1", "r2", "r3"],
            total: 3,
        })
    })

    test("reads filters as ra-data-hasura sends them", async () => {
        // The search box and unset filters do not narrow the list.
        expect((await list({q: "North", status: undefined})).total).toBe(3)
        // A list is `_in`; an object is a comparison.
        expect((await list({id: ["r1", "r3"]})).ids).toEqual(["r1", "r3"])
        expect((await list({seats: {_gte: 3}})).ids).toEqual(["r1", "r2"])
        // `column@operator`, and comma-joined columns that any may match.
        expect((await list({"name@_ilike": "ward"})).ids).toEqual(["r1", "r2"])
        expect((await list({"id,name@_ilike": "east"})).ids).toEqual(["r3"])
        expect((await list({"id,name@_ilike": "r2"})).ids).toEqual(["r2"])
        // Boolean expressions, raw or as `_and`/`_or`/`_not`.
        expect((await list({_or: [{id: {_eq: "r1"}}, {seats: {_eq: 2}}]})).ids).toEqual([
            "r1",
            "r3",
        ])
        expect((await list({_not: {id: {_eq: "r1"}}})).ids).toEqual(["r2", "r3"])
        expect((await list({_and: [{seats: {_gt: 2}}]})).ids).toEqual(["r1", "r2"])
        expect((await list({status: {format: "hasura-raw-query"}})).ids).toEqual(["r1", "r2", "r3"])
    })

    test("a resource the document has no rows for is empty", async () => {
        const users = await provider.getList("sequent_backend_user", {} as never)
        expect(users).toEqual({data: [], total: 0})
        await expect(provider.getOne("sequent_backend_user", {id: "u1"})).rejects.toThrow(
            "The test's data has no sequent_backend_user u1"
        )
    })

    test("getOne, getMany and getManyReference read the rows", async () => {
        expect((await provider.getOne("sequent_backend_area", {id: "r2"})).data).toBe(rows[1])
        await expect(provider.getOne("sequent_backend_area", {id: "r9"})).rejects.toThrow(
            "The test's data has no sequent_backend_area r9"
        )
        const many = await provider.getMany("sequent_backend_area", {ids: ["r3", "r1", "r9"]})
        expect(ids(many.data as Row[])).toEqual(["r1", "r3"])
        const referenced = await provider.getManyReference("sequent_backend_area", {
            target: "status",
            id: "open",
            filter: {},
            sort: {field: "id", order: "ASC"},
            pagination: {page: 1, perPage: 10},
        })
        expect(referenced).toEqual({data: [rows[1]], total: 1})
    })

    test.each(["create", "update", "updateMany", "delete", "deleteMany"] as const)(
        "refuses %s with a read-only error that names it",
        async (method) => {
            const call = (provider[method] as (resource: string, params: unknown) => unknown)(
                "sequent_backend_area",
                {}
            )
            await expect(call).rejects.toBeInstanceOf(ReadOnlyError)
            await expect(call).rejects.toMatchObject({
                name: "ReadOnlyError",
                message: `This is a read-only view of a test's data: ${method} sequent_backend_area is not possible`,
            })
        }
    )
})
