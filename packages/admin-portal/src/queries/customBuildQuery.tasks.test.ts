// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import {buildClientSchema, IntrospectionQuery, print, validate} from "graphql"
import {introspectSchema} from "ra-data-graphql"
import schemaJson from "../../graphql.schema.json"
import {customBuildQuery} from "./customBuildQuery"

const introspection = schemaJson as unknown as IntrospectionQuery

it("lists tasks without the details that grow with the work they did", async () => {
    const introspectionResults = await introspectSchema(undefined as never, {
        schema: introspection.__schema,
        operationNames: {GET_LIST: (resource: {name: string}) => resource.name},
        exclude: undefined,
        include: undefined,
    })

    const {query, variables} = customBuildQuery(introspectionResults)(
        "GET_LIST",
        "sequent_backend_tasks_execution",
        {
            pagination: {page: 1, perPage: 10},
            sort: {field: "start_at", order: "DESC"},
            filter: {election_event_id: "event", type: "import", execution_status: "SUCCESS"},
        }
    )
    const fields = print(query).match(/\w+/g)

    // What the list shows
    expect(fields).toEqual(
        expect.arrayContaining(["id", "name", "start_at", "execution_status", "progress", "total"])
    )
    for (const field of ["annotations", "labels", "logs"]) {
        expect(fields).not.toContain(field)
    }
    expect(validate(buildClientSchema(introspection), query)).toEqual([])
    expect(variables.where._and).toHaveLength(3)
})
