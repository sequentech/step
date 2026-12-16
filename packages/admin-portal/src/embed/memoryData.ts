// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import type {DataProvider, GetListParams, RaRecord, SortPayload} from "react-admin"
import type {Row} from "./protocol"
import type {Tables} from "./tables"

type Where = Record<string, unknown>

const isObject = (value: unknown): value is Where =>
    value !== null && typeof value === "object" && !Array.isArray(value)

/** Whether a jsonb value contains `expected`, as Postgres `@>` does. */
function contains(value: unknown, expected: unknown): boolean {
    if (Array.isArray(expected))
        return (
            Array.isArray(value) &&
            expected.every((item) => value.some((entry) => contains(entry, item)))
        )
    if (isObject(expected))
        return (
            isObject(value) &&
            Object.entries(expected).every(([key, item]) => contains(value[key], item))
        )
    return Array.isArray(value) ? value.includes(expected) : value === expected
}

const likePattern = (pattern: unknown) => String(pattern).replaceAll("%", "").toLowerCase()

const order = (a: unknown, b: unknown) =>
    typeof a === "number" && typeof b === "number"
        ? a - b
        : String(a).localeCompare(String(b), "en", {numeric: true})

/** A Hasura comparison expression on one column; an operator it does not model matches. */
function compares(value: unknown, comparison: Where): boolean {
    return Object.entries(comparison).every(([operator, operand]) => {
        switch (operator) {
            case "_eq":
                return value === operand
            case "_neq":
                return value !== operand
            case "_in":
                return Array.isArray(operand) && operand.includes(value)
            case "_nin":
                return Array.isArray(operand) && !operand.includes(value)
            case "_is_null":
                return (value == null) === operand
            case "_gt":
                return value != null && order(value, operand) > 0
            case "_gte":
                return value != null && order(value, operand) >= 0
            case "_lt":
                return value != null && order(value, operand) < 0
            case "_lte":
                return value != null && order(value, operand) <= 0
            case "_ilike":
            case "_like":
                return value != null && String(value).toLowerCase().includes(likePattern(operand))
            case "_contains":
                return contains(value, operand)
            case "_has_key":
                return isObject(value) && String(operand) in value
            case "_cast":
                return (
                    !isObject(operand) ||
                    !isObject(operand.String) ||
                    compares(value == null ? null : JSON.stringify(value), operand.String)
                )
            default:
                return true
        }
    })
}

const OPERATOR = /^_[a-z_]+$/

/**
 * A Hasura boolean expression over a row. A relationship's expression (an object whose
 * keys are columns, not operators) is not followed: it matches.
 */
export function satisfies(row: Row, where: unknown): boolean {
    if (!isObject(where)) return true
    return Object.entries(where).every(([key, expression]) => {
        if (key === "_and" || key === "_or") {
            const parts = (Array.isArray(expression) ? expression : [expression]).filter(isObject)
            return key === "_and"
                ? parts.every((part) => satisfies(row, part))
                : parts.some((part) => satisfies(row, part))
        }
        if (key === "_not") return !isObject(expression) || !satisfies(row, expression)
        if (!isObject(expression)) return true
        if (!Object.keys(expression).every((operator) => OPERATOR.test(operator))) return true
        return compares(row[key], expression)
    })
}

/** Rows in a Hasura `order_by`: an object or a list of them, `asc`/`desc` per column. */
export function orderedBy(rows: Row[], orderBy: unknown): Row[] {
    const terms = (Array.isArray(orderBy) ? orderBy : [orderBy])
        .filter(isObject)
        .flatMap((term) => Object.entries(term))
        .filter(([, direction]) => typeof direction === "string")
    if (!terms.length) return rows
    return [...rows].sort((left, right) => {
        for (const [column, direction] of terms) {
            const a = left[column]
            const b = right[column]
            if (a === b) continue
            const sign = String(direction).startsWith("desc") ? -1 : 1
            if (a == null) return sign
            if (b == null) return -sign
            return order(a, b) * sign
        }
        return 0
    })
}

const isRawQuery = (value: unknown): value is {format: "hasura-raw-query"; value?: unknown} =>
    isObject(value) && value.format === "hasura-raw-query"

/**
 * react-admin list filters as ra-data-hasura reads them: plain values compare equal,
 * arrays are `_in`, `column@_operator` keys and comma-joined `@_ilike` keys compare, and
 * `hasura-raw-query` values are boolean expressions.
 */
function matches(row: Row, filter: Record<string, unknown> = {}) {
    return Object.entries(filter).every(([key, expected]) => {
        if (expected === undefined || key === "q") return true
        if (isRawQuery(expected)) return satisfies(row, {[key]: expected.value ?? {}})
        if (key === "_and" || key === "_or" || key === "_not")
            return satisfies(row, {[key]: expected})
        if (key.includes("@")) {
            return key.split(",").some((part) => {
                const [column, operator = "_eq"] = part.split("@")
                return compares(row[column], {[operator]: expected})
            })
        }
        const value = row[key]
        if (Array.isArray(expected)) return expected.includes(value)
        if (isObject(expected)) return satisfies(row, {[key]: expected})
        return value === expected
    })
}

function sorted(rows: Row[], sort?: SortPayload) {
    if (!sort?.field) return rows
    return orderedBy(rows, {[sort.field]: sort.order === "DESC" ? "desc" : "asc"})
}

export class ReadOnlyError extends Error {
    constructor(method: string, resource: string) {
        super(`This is a read-only view of a test's data: ${method} ${resource} is not possible`)
        this.name = "ReadOnlyError"
    }
}

/**
 * A react-admin data provider over the document's rows: reads filter, sort and paginate
 * them; a resource the document has no rows for is empty; every write is refused.
 */
export function memoryDataProvider(tables: Tables): DataProvider {
    const rows = (resource: string): Row[] => tables[resource] ?? []
    const list = (resource: string, params: Partial<GetListParams>) => {
        const filtered = sorted(
            rows(resource).filter((row) => matches(row, params.filter)),
            params.sort
        )
        const {page = 1, perPage = filtered.length || 1} = params.pagination ?? {}
        return {
            data: filtered.slice((page - 1) * perPage, page * perPage) as RaRecord[],
            total: filtered.length,
        }
    }
    const refuse = (method: string) => async (resource: string) => {
        throw new ReadOnlyError(method, resource)
    }
    return {
        getList: async (resource, params) => list(resource, params) as never,
        getOne: async (resource, {id}) => {
            const record = rows(resource).find((row) => row.id === id)
            if (!record) throw new Error(`The test's data has no ${resource} ${String(id)}`)
            return {data: record} as never
        },
        getMany: async (resource, {ids}) =>
            ({data: rows(resource).filter((row) => ids.includes(row.id as string))}) as never,
        getManyReference: async (resource, params) =>
            list(resource, {
                ...params,
                filter: {...params.filter, [params.target]: params.id},
            }) as never,
        create: refuse("create"),
        update: refuse("update"),
        updateMany: refuse("updateMany"),
        delete: refuse("delete"),
        deleteMany: refuse("deleteMany"),
    }
}
