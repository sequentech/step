// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// How a document becomes the rows of the portal's tables that the embed's screens read.
import {EAdminPreviewKind, type AdminEventDocument, type AdminTallyDocument} from "./protocol"
import {EMBED_RESULTS_DATABASE, eventIdOf, resultsEventId, tablesOf, tenantOf} from "./tables"

const scope = {tenant_id: "tenant", election_event_id: "event"}

const noResults = {
    elections: [],
    contests: [],
    candidates: [],
    areas: [],
    areaContests: [],
    areaCandidates: [],
}

const tally = (extra: Partial<AdminTallyDocument> = {}): AdminTallyDocument => ({
    version: 1,
    tenantId: "tenant",
    electionEventId: "event",
    tallySession: {...scope, id: "t1"},
    executions: [],
    results: noResults,
    ...extra,
})

const event: AdminEventDocument = {
    version: 1,
    tenantId: "tenant",
    electionEvent: {...scope, id: "event"},
    elections: [{...scope, id: "e1"}],
    contests: [{...scope, id: "c1", election_id: "e1"}],
    candidates: [],
    areas: [{...scope, id: "a1", name: "North"}],
    areaContests: [],
}

test("the tenant and event of either kind of document", () => {
    expect(tenantOf({kind: EAdminPreviewKind.EVENT, data: event})).toBe("tenant")
    expect(eventIdOf({kind: EAdminPreviewKind.EVENT, data: event})).toBe("event")
    expect(tenantOf({kind: EAdminPreviewKind.TALLY, data: tally()})).toBe("tenant")
    expect(eventIdOf({kind: EAdminPreviewKind.TALLY, data: tally()})).toBe("event")
})

test("an event without an event row has an empty event table", () => {
    const tables = tablesOf({
        kind: EAdminPreviewKind.EVENT,
        data: {...event, electionEvent: undefined as never, areaContests: undefined as never},
    })
    expect(tables.sequent_backend_election_event).toEqual([])
    expect(tables.sequent_backend_area_contest).toEqual([])
    expect(tables.sequent_backend_area).toBe(event.areas)
})

test("the results event comes from the newest execution, then the document, then the results", () => {
    const executions = [
        {...scope, id: "old", created_at: "2026-01-01", results_event_id: "r-old"},
        {...scope, id: "new", created_at: "2026-01-02", results_event_id: "r-new"},
        {...scope, id: "pending", created_at: "2026-01-03", results_event_id: null},
    ]
    expect(resultsEventId(tally({executions}))).toBe("r-new")
    expect(
        resultsEventId(
            tally({executions: [{id: "x"}], resultsEvent: {id: "r-doc"}, results: noResults})
        )
    ).toBe("r-doc")
    expect(
        resultsEventId(
            tally({
                results: {...noResults, contests: [{id: "rc", results_event_id: "r-rows"}]},
            })
        )
    ).toBe("r-rows")
    expect(resultsEventId(tally())).toBeUndefined()
})

test("a tally names the results database on its newest execution only, keeping its documents", () => {
    const tables = tablesOf({
        kind: EAdminPreviewKind.TALLY,
        data: tally({
            executions: [
                {id: "undated"},
                {id: "newest", created_at: "2026-02-01", documents: {pdf: "doc-1"}},
                {id: "older", created_at: "2026-01-01", documents: "not an object"},
            ],
        }),
    })
    expect(tables.sequent_backend_tally_session_execution).toEqual([
        {
            id: "newest",
            created_at: "2026-02-01",
            documents: {pdf: "doc-1", sqlite: EMBED_RESULTS_DATABASE},
        },
        {id: "older", created_at: "2026-01-01", documents: "not an object"},
        {id: "undated"},
    ])
    expect(tables.sequent_backend_tally_session).toEqual([{...scope, id: "t1"}])
    // No results event anywhere: none is made up.
    expect(tables.sequent_backend_results_event).toEqual([])
    const nonObject = tablesOf({
        kind: EAdminPreviewKind.TALLY,
        data: tally({executions: [{id: "only", documents: "x"}]}),
    })
    expect(nonObject.sequent_backend_tally_session_execution[0].documents).toEqual({
        sqlite: EMBED_RESULTS_DATABASE,
    })
})

test("the document's results event row is used as it is", () => {
    const resultsEvent = {...scope, id: "r1", name: "Final"}
    const tables = tablesOf({kind: EAdminPreviewKind.TALLY, data: tally({resultsEvent})})
    expect(tables.sequent_backend_results_event).toEqual([resultsEvent])
})

test("without the event's rows, areas and area contests are named by the results", () => {
    const results = {
        ...noResults,
        elections: [{...scope, id: "re", election_id: "e1"}],
        contests: [
            {
                ...scope,
                id: "rc1",
                contest_id: "c1",
                election_id: "e1",
                counting_algorithm: "plurality-at-large",
                voting_type: "online",
            },
        ],
        candidates: [{...scope, id: "rk", contest_id: "c1"}],
        areas: [{...scope, id: "ra", area_id: "a1", name: "North"}],
        areaContests: [
            {...scope, id: "rac1", area_id: "a1", contest_id: "c1"},
            {...scope, id: "rac2", area_id: "a1", contest_id: "c1"},
            {...scope, id: "rac3", area_id: "a2", contest_id: "c1"},
        ],
        areaCandidates: [{...scope, id: "rakc", area_id: "a1"}],
    }
    const tables = tablesOf({
        kind: EAdminPreviewKind.TALLY,
        data: tally({tallySession: {...scope, id: "t1"}, results}),
    })
    expect(tables.sequent_backend_election_event).toEqual([{...scope, id: "event"}])
    // A session without election ids names the elections its results count.
    expect(tables.sequent_backend_election).toEqual([{...scope, id: "e1"}])
    expect(tables.sequent_backend_contest).toEqual([
        {
            ...scope,
            id: "c1",
            election_id: "e1",
            counting_algorithm: "plurality-at-large",
            voting_type: "online",
        },
    ])
    // A results row without a candidate id names no candidate.
    expect(tables.sequent_backend_candidate).toEqual([])
    // Areas from the area results and the area contests, each once.
    expect(tables.sequent_backend_area.map(({id}) => id)).toEqual(["a1", "a2"])
    expect(tables.sequent_backend_area_contest).toEqual([
        {...scope, id: "a1:c1", area_id: "a1", contest_id: "c1"},
        {...scope, id: "a2:c1", area_id: "a2", contest_id: "c1"},
    ])
    expect(tables.sequent_backend_results_election).toBe(results.elections)
    expect(tables.sequent_backend_results_election_area).toBe(results.areas)
    expect(tables.sequent_backend_results_area_contest).toBe(results.areaContests)
    expect(tables.sequent_backend_results_area_contest_candidate).toBe(results.areaCandidates)
})

test("an area named only by its election-area results keeps that name", () => {
    const tables = tablesOf({
        kind: EAdminPreviewKind.TALLY,
        data: tally({
            results: {...noResults, areas: [{...scope, id: "ra", area_id: "a1", name: "North"}]},
        }),
    })
    expect(tables.sequent_backend_area).toEqual([{...scope, id: "a1", name: "North"}])
})

test("the event rows a tally document carries itself are used where it has them", () => {
    const tables = tablesOf({
        kind: EAdminPreviewKind.TALLY,
        data: tally({
            elections: [{...scope, id: "e9"}],
            results: {
                ...noResults,
                contests: [{...scope, id: "rc", contest_id: "c1", election_id: "e1"}],
            },
        }),
    })
    expect(tables.sequent_backend_election).toEqual([{...scope, id: "e9"}])
    // It has no contests of its own: those the results name are shown.
    expect(tables.sequent_backend_contest.map(({id}) => id)).toEqual(["c1"])
})
