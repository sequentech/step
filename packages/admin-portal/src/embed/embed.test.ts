// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from "fs"
import {join} from "path"
// parse, not the gql tag: codegen collects tagged documents into src/gql, and these are
// the test's own queries, not the portal's.
import {parse} from "graphql"
import {
    ADMIN_PREVIEW_PROTOCOL,
    AdminPreviewError,
    EAdminPreviewKind,
    readAdminPreviewMessage,
    replyTarget,
    type AdminEventDocument,
    type AdminTallyDocument,
} from "./protocol"
import {memoryDataProvider, ReadOnlyError} from "./memoryData"
import {EMBED_RESULTS_DATABASE, tablesOf} from "./tables"
import {localApolloClient} from "./localApollo"

const TENANT = "tenant"
const scope = {tenant_id: TENANT, election_event_id: "event"}
const event: AdminEventDocument = {
    version: 1,
    tenantId: TENANT,
    electionEvent: {id: "event", tenant_id: TENANT, presentation: {i18n: {en: {name: "E"}}}},
    elections: [{...scope, id: "e1", presentation: {i18n: {en: {name: "Council"}}}}],
    contests: [
        {...scope, id: "c1", election_id: "e1", max_votes: 2},
        {...scope, id: "c2", election_id: "e1", max_votes: 1},
    ],
    candidates: [
        {...scope, id: "k1", contest_id: "c1"},
        {...scope, id: "k2", contest_id: "c1"},
        {...scope, id: "k3", contest_id: "c2"},
    ],
    areas: [{...scope, id: "a1", name: "North"}],
    areaContests: [{...scope, id: "ac1", area_id: "a1", contest_id: "c1"}],
}

const message = (kind: string, data: unknown, version: unknown = 1) => ({
    protocol: ADMIN_PREVIEW_PROTOCOL,
    version,
    kind,
    data,
})

test("reads an event and ignores other messages", () => {
    expect(readAdminPreviewMessage(message("event", event))).toEqual({
        kind: EAdminPreviewKind.EVENT,
        data: event,
    })
    expect(readAdminPreviewMessage({protocol: "sequent.voter-preview", type: "show"})).toBe(
        undefined
    )
    // Its own replies, seen when the embed is not framed.
    expect(readAdminPreviewMessage({protocol: ADMIN_PREVIEW_PROTOCOL, type: "ready"})).toBe(
        undefined
    )
})

test("names every problem of a malformed message", () => {
    expect(() => readAdminPreviewMessage(message("event", event, 2))).toThrow(
        "version: expected 1, found 2"
    )
    expect(() => readAdminPreviewMessage(message("results", event))).toThrow("kind:")
    try {
        readAdminPreviewMessage(message("event", {...event, elections: [{}], tenantId: ""}))
        throw new Error("expected an error")
    } catch (error) {
        expect((error as AdminPreviewError).issues).toEqual([
            "data.tenantId: expected a non-empty string",
            "data.elections[0]: expected a row with an id",
        ])
    }
})

test("replies to an opaque origin with any target", () => {
    expect(replyTarget("null")).toBe("*")
    expect(replyTarget("")).toBe("*")
    expect(replyTarget("http://127.0.0.1:8000")).toBe("http://127.0.0.1:8000")
})

test("the data provider filters, sorts and pages, and refuses writes", async () => {
    const provider = memoryDataProvider(tablesOf({kind: EAdminPreviewKind.EVENT, data: event}))
    const list = await provider.getList("sequent_backend_candidate", {
        filter: {"contest_id": "c1", "id@_neq": "k2"},
        sort: {field: "id", order: "DESC"},
        pagination: {page: 1, perPage: 10},
    })
    expect(list).toEqual({data: [event.candidates[0]], total: 1})
    const raw = await provider.getList("sequent_backend_contest", {
        filter: {election_id: {format: "hasura-raw-query", value: {_in: ["e1"]}}},
        sort: {field: "max_votes", order: "ASC"},
        pagination: {page: 1, perPage: 1},
    })
    expect(raw).toEqual({data: [event.contests[1]], total: 2})
    expect((await provider.getList("sequent_backend_user", {} as never)).total).toBe(0)
    expect((await provider.getOne("sequent_backend_area", {id: "a1"})).data).toBe(event.areas[0])
    await expect(
        provider.update("sequent_backend_area", {id: "a1", data: {}, previousData: {}} as never)
    ).rejects.toBeInstanceOf(ReadOnlyError)
})

const tally: AdminTallyDocument = {
    version: 1,
    tenantId: TENANT,
    electionEventId: "event",
    tallySession: {...scope, id: "t1", election_ids: ["e1"]},
    executions: [
        {...scope, id: "x1", created_at: "2026-01-01", results_event_id: null},
        {...scope, id: "x2", created_at: "2026-01-02", results_event_id: "r1", documents: null},
    ],
    results: {
        elections: [],
        contests: [
            {...scope, id: "rc", results_event_id: "r1", contest_id: "c1", election_id: "e1"},
        ],
        candidates: [
            {...scope, id: "rk", results_event_id: "r1", contest_id: "c1", candidate_id: "k1"},
        ],
        areas: [],
        areaContests: [],
        areaCandidates: [],
    },
}

test("a tally names its results database on its newest execution", () => {
    const tables = tablesOf({kind: EAdminPreviewKind.TALLY, data: {...tally, event}})
    expect(tables.sequent_backend_tally_session_execution.map(({id}) => id)).toEqual(["x2", "x1"])
    expect(tables.sequent_backend_tally_session_execution[0].documents).toEqual({
        sqlite: EMBED_RESULTS_DATABASE,
    })
    expect(tables.sequent_backend_results_event).toEqual([
        {...scope, id: "r1", name: null, documents: null},
    ])
    expect(tables.sequent_backend_candidate).toBe(event.candidates)
})

test("without the event's rows, a tally shows what its results name", () => {
    const tables = tablesOf({kind: EAdminPreviewKind.TALLY, data: tally})
    expect(tables.sequent_backend_election.map(({id}) => id)).toEqual(["e1"])
    expect(tables.sequent_backend_contest).toEqual([
        {
            ...scope,
            id: "c1",
            election_id: "e1",
            counting_algorithm: undefined,
            voting_type: undefined,
        },
    ])
    expect(tables.sequent_backend_candidate).toEqual([{...scope, id: "k1", contest_id: "c1"}])
})

test("queries are answered from the rows through the portal's schema", async () => {
    const introspection = readFileSync(join(__dirname, "../../graphql.schema.json"), "utf8")
    const client = localApolloClient(
        tablesOf({kind: EAdminPreviewKind.EVENT, data: event}),
        introspection
    )
    const {data} = await client.query({
        query: parse(`
            query Tree($tenantId: uuid!) {
                sequent_backend_election(where: {tenant_id: {_eq: $tenantId}}) {
                    id
                    contests(order_by: {max_votes: asc}) {
                        id
                        candidates {
                            id
                        }
                    }
                }
                sequent_backend_area_aggregate {
                    aggregate {
                        count
                    }
                }
                sequent_backend_contest_by_pk(
                    id: "c2"
                    tenant_id: $tenantId
                    election_event_id: "event"
                ) {
                    election {
                        id
                    }
                }
            }
        `),
        variables: {tenantId: TENANT},
    })
    expect(data.sequent_backend_election).toEqual([
        {
            __typename: "sequent_backend_election",
            id: "e1",
            contests: [
                {
                    __typename: "sequent_backend_contest",
                    id: "c2",
                    candidates: [{__typename: "sequent_backend_candidate", id: "k3"}],
                },
                {
                    __typename: "sequent_backend_contest",
                    id: "c1",
                    candidates: [
                        {__typename: "sequent_backend_candidate", id: "k1"},
                        {__typename: "sequent_backend_candidate", id: "k2"},
                    ],
                },
            ],
        },
    ])
    expect(data.sequent_backend_area_aggregate.aggregate.count).toBe(1)
    expect(data.sequent_backend_contest_by_pk.election.id).toBe("e1")
    await expect(
        client.mutate({
            mutation: parse(`
                mutation Delete {
                    delete_sequent_backend_area(where: {}) {
                        affected_rows
                    }
                }
            `),
        })
    ).rejects.toThrow("read-only")
})
