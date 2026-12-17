// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    EAdminPreviewKind,
    type AdminEventDocument,
    type AdminPreviewRequest,
    type AdminTallyDocument,
    type Row,
} from "./protocol"

/** Rows of the portal's tables by table name, e.g. `sequent_backend_election`. */
export type Tables = Record<string, Row[]>

/** The document id under which the embed registers the tally's results database. */
export const EMBED_RESULTS_DATABASE = "admin-preview-results"

const T = (name: string) => `sequent_backend_${name}`

function eventTables(event: Partial<AdminEventDocument>): Tables {
    return {
        [T("election_event")]: event.electionEvent ? [event.electionEvent] : [],
        [T("election")]: event.elections ?? [],
        [T("contest")]: event.contests ?? [],
        [T("candidate")]: event.candidates ?? [],
        [T("area")]: event.areas ?? [],
        [T("area_contest")]: event.areaContests ?? [],
    }
}

const scopeOf = (tally: AdminTallyDocument) => ({
    tenant_id: tally.tenantId,
    election_event_id: tally.electionEventId,
})

/** The ids the results name, as rows: what is shown when the event's rows are missing. */
function namedByResults(tally: AdminTallyDocument): Tables {
    const scope = scopeOf(tally)
    const unique = <K extends string>(rows: Row[], key: K, extra: (row: Row) => Row = () => ({})) =>
        Array.from(
            new Map(rows.filter((row) => row[key]).map((row) => [row[key], row])).values()
        ).map((row) => ({...scope, id: row[key], ...extra(row)}))
    const {results} = tally
    const sessionElections = (tally.tallySession.election_ids as string[] | undefined) ?? []
    // An area's name, from the first of its rows that has one: the area-contest results
    // name no area, and would otherwise leave it without its name.
    const areaRows = [...results.areas, ...results.areaContests]
    const areaName = (areaId: unknown) =>
        areaRows.find((row) => row.area_id === areaId && row.name)?.name ?? null
    return {
        [T("election_event")]: [{...scope, id: tally.electionEventId}],
        [T("election")]: unique(
            [...sessionElections.map((election_id) => ({election_id})), ...results.contests],
            "election_id",
            () => ({})
        ),
        [T("contest")]: unique(results.contests, "contest_id", (row) => ({
            election_id: row.election_id,
            counting_algorithm: row.counting_algorithm,
            voting_type: row.voting_type,
        })),
        [T("candidate")]: unique(results.candidates, "candidate_id", (row) => ({
            contest_id: row.contest_id,
        })),
        [T("area")]: unique(areaRows, "area_id", (row) => ({
            name: areaName(row.area_id),
        })),
        [T("area_contest")]: Array.from(
            new Map(
                results.areaContests.map((row) => [
                    `${row.area_id}:${row.contest_id}`,
                    {
                        ...scope,
                        id: `${row.area_id}:${row.contest_id}`,
                        area_id: row.area_id,
                        contest_id: row.contest_id,
                    },
                ])
            ).values()
        ),
    }
}

/**
 * The tally's executions, newest first, each naming the results database the embed builds:
 * the tally screen reads its results from the SQLite file an execution's `documents.sqlite`
 * names, and here that file is made in the browser from the document's rows.
 */
function executions(tally: AdminTallyDocument): Row[] {
    const sorted = [...tally.executions].sort((a, b) =>
        String(b.created_at ?? "").localeCompare(String(a.created_at ?? ""))
    )
    return sorted.map((execution, index) => {
        const documents =
            execution.documents && typeof execution.documents === "object"
                ? (execution.documents as Row)
                : {}
        return index === 0
            ? {...execution, documents: {...documents, sqlite: EMBED_RESULTS_DATABASE}}
            : execution
    })
}

export function resultsEventId(tally: AdminTallyDocument): string | undefined {
    const fromExecution = executions(tally).find((execution) => execution.results_event_id)
    return (
        (fromExecution?.results_event_id as string | undefined) ??
        (tally.resultsEvent?.id as string | undefined) ??
        (tally.results.contests[0]?.results_event_id as string | undefined)
    )
}

function tallyTables(tally: AdminTallyDocument): Tables {
    const scope = scopeOf(tally)
    const resultsEvent = resultsEventId(tally)
    const event = tally.event ?? tally
    const named = namedByResults(tally)
    const own = eventTables(event)
    // Each table from the event's rows, or from what the results name when it has none.
    const structure = Object.fromEntries(
        Object.entries(named).map(([table, rows]) => [
            table,
            own[table]?.length ? own[table] : rows,
        ])
    )
    const {results} = tally
    return {
        ...structure,
        [T("tally_session")]: [tally.tallySession],
        [T("tally_session_execution")]: executions(tally),
        [T("results_event")]: tally.resultsEvent
            ? [tally.resultsEvent]
            : resultsEvent
              ? [{...scope, id: resultsEvent, name: null, documents: null}]
              : [],
        [T("results_election")]: results.elections,
        [T("results_contest")]: results.contests,
        [T("results_contest_candidate")]: results.candidates,
        [T("results_election_area")]: results.areas,
        [T("results_area_contest")]: results.areaContests,
        [T("results_area_contest_candidate")]: results.areaCandidates,
    }
}

export function tablesOf(request: AdminPreviewRequest): Tables {
    return request.kind === EAdminPreviewKind.EVENT
        ? eventTables(request.data)
        : tallyTables(request.data)
}

export const tenantOf = (request: AdminPreviewRequest) => request.data.tenantId

export const eventIdOf = (request: AdminPreviewRequest) =>
    request.kind === EAdminPreviewKind.EVENT
        ? String(request.data.electionEvent.id)
        : request.data.electionEventId
