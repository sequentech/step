// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The embed's Apollo link answers the portal's queries from a test's rows, in the shape the
// portal's schema gives them, and never reaches a network.
import {readFileSync} from "fs"
import {join} from "path"
// parse, not the gql tag: codegen collects tagged documents into src/gql.
import {buildSchema, introspectionFromSchema, parse} from "graphql"
import {adminSchema, localApolloClient} from "./localApollo"
import {ReadOnlyError} from "./memoryData"
import type {Tables} from "./tables"

const introspection = readFileSync(join(__dirname, "../../graphql.schema.json"), "utf8")

// A schema small enough to have a field of each kind the portal's leaves are.
const widgets = () =>
    buildSchema(`
        scalar jsonb
        scalar uuid
        enum Status {
            draft
            open
        }
        type sequent_backend_widget {
            id: uuid!
            status: Status!
            phase: Status
            ratio: Float!
            weight: Int!
            tags: jsonb!
            owner: uuid!
        }
        type query_root {
            sequent_backend_widget: [sequent_backend_widget!]!
        }
        schema {
            query: query_root
        }
    `)

const scope = {tenant_id: "tenant", election_event_id: "event"}
const tables: Tables = {
    sequent_backend_election_event: [{...scope, id: "event", tenant_id: "tenant"}],
    sequent_backend_election: [
        {...scope, id: "e1", name: "Council"},
        {...scope, id: "e2", name: "Board"},
    ],
    sequent_backend_contest: [
        {...scope, id: "c1", election_id: "e1"},
        {...scope, id: "c2", election_id: "e1"},
        {...scope, id: "c3", election_id: "e2"},
    ],
    sequent_backend_candidate: [
        {...scope, id: "k1", contest_id: "c1", name: "Ada"},
        {...scope, id: "k2", contest_id: "c1", name: "Grace"},
        {...scope, id: "k3", contest_id: "c1", name: "Hedy"},
    ],
    sequent_backend_area: [{...scope, id: "a1", name: "North"}],
    sequent_backend_area_contest: [{...scope, id: "ac1", area_id: "a1", contest_id: "c3"}],
}

const query = async (text: string, rows: Tables = tables, variables = {}) => {
    const {data} = await localApolloClient(rows, introspection).query({
        query: parse(text),
        variables,
    })
    return data
}

test("lists honour where, order_by, offset and limit", async () => {
    const data = await query(`
        query Page {
            sequent_backend_candidate(
                where: {contest_id: {_eq: "c1"}}
                order_by: {name: desc}
                offset: 1
                limit: 1
            ) {
                id
            }
            sequent_backend_election(offset: 1) {
                id
            }
        }
    `)
    expect(data.sequent_backend_candidate).toEqual([
        {__typename: "sequent_backend_candidate", id: "k2"},
    ])
    expect(data.sequent_backend_election).toEqual([
        {__typename: "sequent_backend_election", id: "e2"},
    ])
})

test("relationships follow foreign keys both ways, as lists, aggregates and objects", async () => {
    const data = await query(`
        query Relations {
            sequent_backend_election_event {
                elections_aggregate(where: {id: {_eq: "e2"}}) {
                    aggregate {
                        count
                    }
                }
            }
            sequent_backend_election(order_by: {id: asc}) {
                id
                contests_aggregate {
                    aggregate {
                        count
                    }
                    nodes {
                        id
                    }
                }
            }
            sequent_backend_area_contest {
                area {
                    name
                }
                contest {
                    election {
                        id
                    }
                }
            }
        }
    `)
    expect(data.sequent_backend_election_event[0].elections_aggregate.aggregate.count).toBe(1)
    expect(
        data.sequent_backend_election.map(
            ({id, contests_aggregate}: {id: string; contests_aggregate: any}) => [
                id,
                contests_aggregate.aggregate.count,
                contests_aggregate.nodes.map((node: {id: string}) => node.id),
            ]
        )
    ).toEqual([
        ["e1", 2, ["c1", "c2"]],
        ["e2", 1, ["c3"]],
    ])
    // `area` through `area_id`, `contest.election` through `election_id`.
    expect(data.sequent_backend_area_contest[0].area.name).toBe("North")
    expect(data.sequent_backend_area_contest[0].contest.election.id).toBe("e2")
})

test("rows and tables the document lacks resolve to empty values of the field's type", async () => {
    const data = await query(
        `
            query Missing {
                sequent_backend_contest_by_pk(
                    id: "nowhere"
                    tenant_id: "tenant"
                    election_event_id: "event"
                ) {
                    id
                }
                sequent_backend_tenant {
                    id
                }
                sequent_backend_tenant_aggregate {
                    aggregate {
                        count
                    }
                    nodes {
                        id
                    }
                }
                sequent_backend_tenant_by_pk(id: "tenant") {
                    id
                }
                sequent_backend_election_event {
                    id
                    is_archived
                    encryption_protocol
                    presentation
                    elections {
                        id
                    }
                }
                sequent_backend_contest {
                    election {
                        id
                    }
                }
                count_users(body: {tenant_id: "tenant"}) {
                    count
                }
            }
        `,
        {
            // No elections: an event's list and a contest's object relationship are empty.
            sequent_backend_election_event: [{...scope, id: "event"}],
            sequent_backend_contest: [{...scope, id: "c1", election_id: "e1"}],
        }
    )
    expect(data.sequent_backend_contest_by_pk).toBeNull()
    expect(data.sequent_backend_tenant).toEqual([])
    expect(data.sequent_backend_tenant_aggregate).toEqual({
        __typename: "sequent_backend_tenant_aggregate",
        aggregate: {__typename: "sequent_backend_tenant_aggregate_fields", count: 0},
        nodes: [],
    })
    expect(data.sequent_backend_tenant_by_pk).toBeNull()
    // Non-null columns the row lacks read as their type's zero; nullable ones as null.
    expect(data.sequent_backend_election_event).toEqual([
        {
            __typename: "sequent_backend_election_event",
            id: "event",
            is_archived: false,
            encryption_protocol: "",
            presentation: null,
            elections: [],
        },
    ])
    expect(data.sequent_backend_contest).toEqual([
        {__typename: "sequent_backend_contest", election: null},
    ])
    // A root field that names no table, e.g. an action, is empty too.
    expect(data.count_users).toEqual({__typename: "CountUsersOutput", count: 0})
})

test("a field the rows break is null and warned about; the rest of the reply still arrives", async () => {
    const warn = jest.spyOn(console, "warn").mockImplementation(() => undefined)
    try {
        const data = await query(
            `
                query Broken {
                    sequent_backend_election_by_pk(
                        id: "e1"
                        tenant_id: "tenant"
                        election_event_id: "event"
                    ) {
                        id
                        tenant_id
                    }
                    sequent_backend_area {
                        name
                    }
                }
            `,
            {
                sequent_backend_election: [{...scope, id: "e1", tenant_id: null}],
                sequent_backend_area: tables.sequent_backend_area,
            }
        )
        expect(data.sequent_backend_election_by_pk).toBeNull()
        expect(data.sequent_backend_area).toEqual([
            {__typename: "sequent_backend_area", name: "North"},
        ])
        expect(warn).toHaveBeenCalledWith(
            "admin preview: Broken:",
            expect.stringContaining("sequent_backend_election.tenant_id")
        )
    } finally {
        warn.mockRestore()
    }
})

test("refuses every mutation and names it", async () => {
    const client = localApolloClient(tables, introspection)
    const mutation = client.mutate({
        mutation: parse(`
            mutation RenameArea {
                update_sequent_backend_area(where: {}, _set: {name: "South"}) {
                    affected_rows
                }
            }
        `),
    })
    await expect(mutation).rejects.toThrow(new ReadOnlyError("mutation", "RenameArea").message)
    // Nothing changed.
    expect(
        (await query(`query Areas { sequent_backend_area { name } }`)).sequent_backend_area[0].name
    ).toBe("North")
})

test("adminSchema reads the introspection once, with or without its data wrapper", () => {
    jest.isolateModules(() => {
        const isolated = require("./localApollo") as typeof import("./localApollo")
        const schema = widgets()
        const wrapped = JSON.stringify({data: introspectionFromSchema(schema)})
        const built = isolated.adminSchema(wrapped)
        expect(Object.keys(built.getQueryType()!.getFields())).toEqual(["sequent_backend_widget"])
        // The page has one schema: a second introspection is not read again.
        expect(isolated.adminSchema(introspection)).toBe(built)
    })
    // The bare introspection the code generator writes, as the embed loads it.
    expect(adminSchema(introspection).getQueryType()!.name).toBe("query_root")
})

test("missing non-null enums, floats, ints, uuids and jsonb read as their first or zero value", async () => {
    let isolated!: typeof import("./localApollo")
    jest.isolateModules(() => {
        isolated = require("./localApollo")
    })
    const schema = widgets()
    const client = isolated.localApolloClient(
        {sequent_backend_widget: [{id: "w1"}]},
        JSON.stringify(introspectionFromSchema(schema))
    )
    const {data} = await client.query({
        query: parse(`
            query Widgets {
                sequent_backend_widget {
                    id
                    status
                    phase
                    ratio
                    weight
                    tags
                    owner
                }
            }
        `),
    })
    expect(data.sequent_backend_widget).toEqual([
        {
            __typename: "sequent_backend_widget",
            id: "w1",
            status: "draft",
            phase: null,
            ratio: 0,
            weight: 0,
            tags: [],
            owner: "",
        },
    ])
})
