// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import initSqlJs, {type Database} from "sql.js"
import {getNamedType, isObjectType, type GraphQLSchema} from "graphql"
import type {Row} from "./protocol"
import type {Tables} from "./tables"

/** What the tally's SQLite results file holds: these tables, named without the prefix. */
const RESULTS_TABLES = [
    "election_event",
    "election",
    "contest",
    "candidate",
    "area",
    "area_contest",
    "results_event",
    "results_election",
    "results_contest",
    "results_contest_candidate",
    "results_area_contest",
    "results_area_contest_candidate",
    "results_election_area",
]

/** The table's columns: its scalar fields in the schema, and any other key the rows have. */
function columnsOf(schema: GraphQLSchema, table: string, rows: Row[]): string[] {
    const type = schema.getType(`sequent_backend_${table}`)
    const columns = new Set<string>()
    if (isObjectType(type))
        for (const [name, field] of Object.entries(type.getFields())) {
            const named = getNamedType(field.type)
            if (!isObjectType(named)) columns.add(name)
        }
    for (const row of rows) for (const key of Object.keys(row)) columns.add(key)
    return Array.from(columns)
}

/** A value as sql.js stores it: JSON columns as text, as the real file has them. */
function sqlValue(value: unknown): string | number | null {
    if (value === undefined || value === null) return null
    if (typeof value === "number") return value
    if (typeof value === "boolean") return value ? 1 : 0
    if (typeof value === "string") return value
    return JSON.stringify(value)
}

const quoted = (name: string) => `"${name.replaceAll('"', '""')}"`

/** Decodes a `data:` URL's base64 bytes, the WebAssembly the single-file build carries. */
function dataUrlBytes(url: string): Uint8Array {
    const base64 = url.slice(url.indexOf(",") + 1)
    const text = atob(base64)
    const bytes = new Uint8Array(text.length)
    for (let index = 0; index < text.length; index++) bytes[index] = text.charCodeAt(index)
    return bytes
}

/**
 * The tally's results database, made in the browser from the document's rows: the file
 * `ResultsDataLoader` downloads and queries in production, with the same tables.
 */
export async function tallyDatabase(
    tables: Tables,
    schema: GraphQLSchema,
    wasmUrl: string
): Promise<Database> {
    const SQL = await initSqlJs(
        wasmUrl.startsWith("data:")
            ? {wasmBinary: dataUrlBytes(wasmUrl) as unknown as ArrayBuffer}
            : {locateFile: () => wasmUrl}
    )
    const database = new SQL.Database()
    for (const table of RESULTS_TABLES) {
        const rows = tables[`sequent_backend_${table}`] ?? []
        const columns = columnsOf(schema, table, rows)
        database.run(`CREATE TABLE ${quoted(table)} (${columns.map(quoted).join(", ")})`)
        const insert = database.prepare(
            `INSERT INTO ${quoted(table)} (${columns.map(quoted).join(", ")}) VALUES (${columns
                .map(() => "?")
                .join(", ")})`
        )
        for (const row of rows) insert.run(columns.map((column) => sqlValue(row[column])))
        insert.free()
    }
    return database
}
