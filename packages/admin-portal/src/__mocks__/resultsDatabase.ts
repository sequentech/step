// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import fs from "fs"
import initSqlJs, {Database, SqlValue} from "sql.js"

// The tables of a tally's results file that the results page reads, with the
// columns that its tests need. sequent-core/src/sqlite creates the real ones.
const TABLES = {
    area: "id, tenant_id, election_event_id, annotations, name, description, parent_id",
    area_contest: "id, tenant_id, election_event_id, contest_id, area_id",
    candidate: "id, tenant_id, election_event_id, contest_id, presentation",
    contest: "id, tenant_id, election_event_id, election_id, presentation",
    election: "id, tenant_id, election_event_id, presentation",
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

export type ResultsRows = Partial<Record<Table, Array<Record<string, SqlValue>>>>

/** An in-memory results file. Every row belongs to the same tenant and election event. */
export async function createResultsDatabase(rows: ResultsRows): Promise<Database> {
    const wasmBinary = new Uint8Array(fs.readFileSync(require.resolve("sql.js/dist/sql-wasm.wasm")))
        .buffer
    const sql = await initSqlJs({wasmBinary})
    const database = new sql.Database()

    for (const [table, columns] of Object.entries(TABLES)) {
        database.run(`CREATE TABLE ${table} (${columns})`)
        for (const row of rows[table as Table] ?? []) {
            const values = {tenant_id: "tenant", election_event_id: "event", ...row}
            const names = Object.keys(values)
            database.run(
                `INSERT INTO ${table} (${names.join()}) VALUES (${names.map(() => "?").join()})`,
                Object.values(values)
            )
        }
    }
    return database
}
