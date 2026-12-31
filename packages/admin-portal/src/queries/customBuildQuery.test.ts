// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

const mockBuildQuery = jest.fn()

jest.mock("ra-data-hasura", () => ({
    buildQuery: () => mockBuildQuery,
    buildVariables: () => jest.fn(),
}))

import {parse, print} from "graphql"
import {customBuildQuery} from "./customBuildQuery"
import {Order_By} from "@/gql/graphql"

const RESOURCE = "sequent_backend_tally_session_execution"

const QUERY = parse(`{
    items: ${RESOURCE} {id annotations documents}
}`)

const buildParams = (meta?: Record<string, unknown>) => ({
    pagination: {page: 1, perPage: 10},
    sort: {field: "created_at", order: "DESC"},
    filter: {
        tally_session_id: {format: "hasura-raw-query", value: {_in: ["session-1"]}},
        tenant_id: "tenant-1",
    },
    meta,
})

describe("customBuildQuery: latest tally session execution per session", () => {
    beforeEach(() => {
        mockBuildQuery.mockReset()
        mockBuildQuery.mockImplementation(() => ({
            query: QUERY,
            variables: {where: {_and: []}, order_by: [{created_at: "desc"}]},
        }))
    })

    it("orders by tally_session_id first so distinct_on is valid in Postgres", () => {
        const params = buildParams({latestPerTallySession: true})

        const ret = customBuildQuery({})("GET_LIST", RESOURCE, params)

        expect(params.filter).toMatchObject({distinct_on: ["tally_session_id"]})
        expect(ret.variables.order_by[0]).toEqual({tally_session_id: "asc"})
    })

    it("orders nullable created_at with nulls last so a null-dated execution never wins", () => {
        const ret = customBuildQuery({})(
            "GET_LIST",
            RESOURCE,
            buildParams({latestPerTallySession: true})
        )

        expect(ret.variables.order_by).toEqual([
            {tally_session_id: "asc"},
            {created_at: "desc_nulls_last"},
            {id: "desc"},
        ])
    })

    it("uses an ordering direction the Hasura schema actually accepts", () => {
        const ret = customBuildQuery({})(
            "GET_LIST",
            RESOURCE,
            buildParams({latestPerTallySession: true})
        )

        const directions = Object.values(Order_By) as string[]
        ret.variables.order_by.forEach((entry: Record<string, string>) =>
            Object.values(entry).forEach((direction) => expect(directions).toContain(direction))
        )
    })

    it("does not order created_at with a nulls-first direction", () => {
        const ret = customBuildQuery({})(
            "GET_LIST",
            RESOURCE,
            buildParams({latestPerTallySession: true})
        )

        const createdAtOrder = ret.variables.order_by.find(
            (entry: Record<string, string>) => "created_at" in entry
        )?.created_at

        expect(["desc", "desc_nulls_first"]).not.toContain(createdAtOrder)
    })

    it("leaves the query untouched when the latestPerTallySession flag is absent", () => {
        const params = buildParams()

        const ret = customBuildQuery({})("GET_LIST", RESOURCE, params)

        expect(params.filter).not.toHaveProperty("distinct_on")
        expect(ret.variables.order_by).toEqual([{created_at: "desc"}])
    })

    it("keeps the default order_by when the delegate returns none", () => {
        mockBuildQuery.mockImplementation(() => ({query: QUERY, variables: {where: {_and: []}}}))

        const ret = customBuildQuery({})(
            "GET_LIST",
            RESOURCE,
            buildParams({latestPerTallySession: true})
        )

        expect(ret.variables).not.toHaveProperty("order_by")
    })
})

describe("customBuildQuery: what the executions carry", () => {
    const listExecutions = (executions: unknown[]) => {
        mockBuildQuery.mockReturnValue({
            query: QUERY,
            variables: {},
            parseResponse: ({data}: {data: {items: unknown[]}}) => ({data: data.items, total: 1}),
        })
        const {query, parseResponse} = customBuildQuery({})("GET_LIST", RESOURCE, buildParams())
        return {query: print(query), list: parseResponse({data: {items: executions}})}
    }

    it("only asks for the elections that are complete, not for each of their areas", () => {
        const {query} = listExecutions([])

        expect(query).toContain('annotations(path: "result_readiness.complete_election_ids")')
        expect(query).toMatch(/id\s+annotations.*\s+documents/)
    })

    it("keeps them where the annotations have them", () => {
        const {list} = listExecutions([
            {id: "certified", annotations: ["election"]},
            {id: "earlier-release", annotations: null},
        ])

        expect(list).toEqual({
            total: 1,
            data: [
                {
                    id: "certified",
                    annotations: {result_readiness: {complete_election_ids: ["election"]}},
                },
                {
                    id: "earlier-release",
                    annotations: {result_readiness: {complete_election_ids: null}},
                },
            ],
        })
    })
})

describe("customBuildQuery: what the publications of the results carry", () => {
    const PUBLICATION = "sequent_backend_tally_results_publication"

    it("doesn't ask for what they have for each contest and area", () => {
        mockBuildQuery.mockReturnValue({
            query: parse(`{
                items: ${PUBLICATION} {
                    id version contest_publication_state documents manifest published_contest_ids
                }
                total: ${PUBLICATION}_aggregate {aggregate {count}}
            }`),
            variables: {limit: 50},
        })

        const {query, variables} = customBuildQuery({})("GET_LIST", PUBLICATION, buildParams())

        expect(print(query)).toBe(
            print(
                parse(`{
                    items: ${PUBLICATION} {id version published_contest_ids}
                    total: ${PUBLICATION}_aggregate {aggregate {count}}
                }`)
            )
        )
        expect(variables).toEqual({limit: 50})
    })
})
