// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The tally's results database the embed builds in the browser: the SQLite file the tally
// screen queries in production, with the same tables, made from the document's rows.
import {readFileSync} from "fs"
import {join} from "path"
import type {Database} from "sql.js"
import {adminSchema} from "./localApollo"
import {tallyDatabase} from "./tallyDatabase"
import type {Tables} from "./tables"

const schema = adminSchema(readFileSync(join(__dirname, "../../graphql.schema.json"), "utf8"))
const wasmPath = require.resolve("sql.js/dist/sql-wasm.wasm")
const wasmDataUrl = `data:application/wasm;base64,${readFileSync(wasmPath).toString("base64")}`

const scope = {tenant_id: "tenant", election_event_id: "event"}
const tables: Tables = {
    sequent_backend_contest: [
        {
            ...scope,
            id: "c1",
            election_id: "e1",
            max_votes: 2,
            is_acclaimed: true,
            presentation: {i18n: {en: {name: "Council"}}},
            alias: undefined,
            // A key the schema does not have still becomes a column.
            test_only: "kept",
        },
        {...scope, id: "c2", election_id: "e1", is_acclaimed: false, presentation: null},
    ],
    sequent_backend_results_contest_candidate: [
        {...scope, id: "rk", candidate_id: "k1", cast_votes: 7},
    ],
    // Not a results table: the file does not hold it.
    sequent_backend_tally_session: [{...scope, id: "t1"}],
}

const rowsOf = (database: Database, sql: string) => {
    const [result] = database.exec(sql)
    if (!result) return []
    return result.values.map((values) =>
        Object.fromEntries(result.columns.map((column, index) => [column, values[index]]))
    )
}

const tableNames = (database: Database) =>
    rowsOf(database, "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").map(
        ({name}) => name
    )

const columnsOf = (database: Database, table: string) =>
    rowsOf(database, `PRAGMA table_info("${table}")`).map(({name}) => name)

describe.each([
    ["a file the page fetches", wasmPath],
    ["the data: URL of the single-file build", wasmDataUrl],
])("from %s", (_name, wasmUrl) => {
    let database: Database
    beforeAll(async () => {
        database = await tallyDatabase(tables, schema, wasmUrl)
    })
    afterAll(() => database.close())

    test("holds every results table, named without the prefix, and only those", () => {
        expect(tableNames(database)).toEqual(
            [
                "area",
                "area_contest",
                "candidate",
                "contest",
                "election",
                "election_event",
                "results_area_contest",
                "results_area_contest_candidate",
                "results_contest",
                "results_contest_candidate",
                "results_election",
                "results_election_area",
                "results_event",
            ].sort()
        )
    })

    test("a table's columns are the schema's scalar fields and the rows' keys", () => {
        const columns = columnsOf(database, "contest")
        expect(columns).toEqual(
            expect.arrayContaining(["id", "election_id", "max_votes", "test_only"])
        )
        // Relationships are not columns.
        expect(columns).not.toContain("candidates")
        expect(columns).not.toContain("election")
        // A table without rows still has the schema's columns, for the screen's queries.
        expect(columnsOf(database, "results_event")).toEqual(
            expect.arrayContaining(["id", "name", "documents"])
        )
        expect(rowsOf(database, "SELECT * FROM results_event")).toEqual([])
    })

    test("values are stored as the real file has them", () => {
        expect(
            rowsOf(
                database,
                "SELECT id, max_votes, is_acclaimed, presentation, alias, test_only, voting_type FROM contest ORDER BY id"
            )
        ).toEqual([
            {
                id: "c1",
                max_votes: 2,
                is_acclaimed: 1,
                presentation: JSON.stringify({i18n: {en: {name: "Council"}}}),
                alias: null,
                test_only: "kept",
                voting_type: null,
            },
            {
                id: "c2",
                max_votes: null,
                is_acclaimed: 0,
                presentation: null,
                alias: null,
                test_only: null,
                voting_type: null,
            },
        ])
        expect(
            rowsOf(database, "SELECT candidate_id, cast_votes FROM results_contest_candidate")
        ).toEqual([{candidate_id: "k1", cast_votes: 7}])
    })
})

test("a quote in a column name does not break the table", async () => {
    const database = await tallyDatabase(
        {sequent_backend_area: [{"id": "a1", 'odd"name': "x"}]},
        schema,
        wasmPath
    )
    try {
        expect(rowsOf(database, `SELECT id, "odd""name" AS odd FROM area`)).toEqual([
            {id: "a1", odd: "x"},
        ])
    } finally {
        database.close()
    }
})
