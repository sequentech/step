// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {TextDecoder, TextEncoder} from "util"
import {createStore, Provider} from "jotai"
import sqlite3InitModule from "@sqlite.org/sqlite-wasm"
import {tallyQueryData, TallyDataSnapshot} from "@/atoms/tally-candidates"
import {DatabaseContext} from "@/hooks/useSQLiteDatabase"
import type {ResultsDatabase, SqlParam} from "@/services/resultsDatabase/resultsDatabase"

type Query = ResultsDatabase["query"]

// SQLite needs them, and the tests with jsdom don't have them.
Object.assign(globalThis, {TextDecoder, TextEncoder})

// The tables of a tally's results file that the results page reads, with the
// columns that its tests need. sequent-core/src/sqlite creates the real ones.
const TABLES = {
    area: "id, tenant_id, election_event_id, annotations, name, description, parent_id",
    area_contest: "id, tenant_id, election_event_id, contest_id, area_id",
    candidate: "id, tenant_id, election_event_id, contest_id, presentation",
    contest: "id, tenant_id, election_event_id, election_id, presentation",
    election: "id, tenant_id, election_event_id, presentation",
    election_event: "id, tenant_id, election_event_id, presentation",
    results_event: "id, tenant_id, election_event_id, documents",
    results_election: "id, tenant_id, election_event_id, results_event_id, election_id, documents",
    results_election_area:
        "id, tenant_id, election_event_id, results_event_id, election_id, area_id, name, documents",
    results_contest:
        "id, tenant_id, election_event_id, results_event_id, election_id, contest_id, documents",
    results_contest_candidate:
        "id, tenant_id, election_event_id, results_event_id, election_id, contest_id, candidate_id",
    results_area_contest:
        "id, tenant_id, election_event_id, results_event_id, election_id, contest_id, area_id, " +
        "elegible_census, total_votes, annotations, documents",
    results_area_contest_candidate:
        "id, tenant_id, election_event_id, results_event_id, election_id, contest_id, area_id, " +
        "candidate_id, cast_votes, cast_votes_percent, winning_position",
}

type Table = keyof typeof TABLES

export type ResultsRows = Partial<Record<Table, Array<Record<string, SqlParam>>>>

/** The bytes of a database file with what the SQL creates. */
export async function createDatabaseFile(sql: string): Promise<Uint8Array> {
    const sqlite3 = await sqlite3InitModule()
    const database = new sqlite3.oo1.DB()
    database.exec(sql)
    return sqlite3.capi.sqlite3_js_db_export(database)
}

/** An open results database. Every row belongs to the same tenant and election event. */
export async function createResultsDatabase(
    rows: ResultsRows,
    missingTables: Table[] = []
): Promise<jest.Mocked<ResultsDatabase>> {
    const sqlite3 = await sqlite3InitModule()
    const database = new sqlite3.oo1.DB()

    for (const [table, columns] of Object.entries(TABLES)) {
        if (missingTables.includes(table as Table)) continue
        database.exec(`CREATE TABLE ${table} (${columns})`)
        for (const row of rows[table as Table] ?? []) {
            const values = {tenant_id: "tenant", election_event_id: "event", ...row}
            const names = Object.keys(values)
            database.exec({
                sql: `INSERT INTO ${table} (${names.join()}) VALUES (${names.map(() => "?").join()})`,
                bind: Object.values(values),
            })
        }
    }

    return {
        query: jest.fn<ReturnType<Query>, Parameters<Query>>(async (sql, params) =>
            database.selectObjects(sql, params)
        ),
        close: jest.fn(),
    }
}

/** The provider of an open database, and of the results that were loaded from it. */
export function withResults(
    database: ResultsDatabase,
    loaded: Partial<TallyDataSnapshot> | null,
    children: React.ReactNode,
    store = createStore()
) {
    const sqliteDocumentId = "document"
    if (loaded) store.set(tallyQueryData, {...loaded, sqliteDocumentId} as TallyDataSnapshot)

    return React.createElement(
        DatabaseContext.Provider,
        {
            value: {
                databases: new Map([[sqliteDocumentId, database]]),
                addDatabase: jest.fn(),
            },
        },
        React.createElement(Provider, {store}, children)
    )
}
