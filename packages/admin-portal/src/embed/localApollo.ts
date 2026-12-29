// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {ApolloClient, ApolloLink, InMemoryCache, Observable} from "@apollo/client"
import {
    buildClientSchema,
    execute,
    getNamedType,
    getNullableType,
    isListType,
    isNonNullType,
    isObjectType,
    isScalarType,
    isEnumType,
    type GraphQLFieldResolver,
    type GraphQLOutputType,
    type GraphQLSchema,
    type IntrospectionQuery,
} from "graphql"
import {orderedBy, ReadOnlyError, satisfies} from "./memoryData"
import type {Row} from "./protocol"
import type {Tables} from "./tables"

const TABLE = /^sequent_backend_[a-z_]+$/
const AGGREGATE = /_aggregate$/
const BY_PK = /_by_pk$/

let schema: GraphQLSchema | undefined

/** The portal's GraphQL schema, from the introspection the code generator uses. */
export function adminSchema(introspection: string): GraphQLSchema {
    if (!schema) {
        const parsed = JSON.parse(introspection) as IntrospectionQuery | {data: IntrospectionQuery}
        schema = buildClientSchema("data" in parsed ? parsed.data : parsed)
    }
    return schema
}

/** Hasura's list arguments over rows: `where`, `order_by`, `offset` and `limit`. */
function selected(rows: Row[], args: Record<string, unknown>): Row[] {
    const filtered = orderedBy(
        rows.filter((row) => satisfies(row, args.where)),
        args.order_by
    )
    const offset = typeof args.offset === "number" ? args.offset : 0
    const limit = typeof args.limit === "number" ? args.limit : undefined
    return filtered.slice(offset, limit === undefined ? undefined : offset + limit)
}

const aggregate = (rows: Row[]) => ({aggregate: {count: rows.length}, nodes: rows})

/**
 * What a field the document cannot answer resolves to: nothing, or for a field that may
 * not be null, an empty list or object, so the rest of the reply still arrives.
 */
function empty(type: GraphQLOutputType): unknown {
    const inner = getNullableType(type)
    if (isListType(inner)) return []
    if (!isNonNullType(type)) return null
    if (isObjectType(inner)) return {}
    if (isEnumType(inner)) return inner.getValues()[0]?.value ?? null
    // A jsonb the screens read is a list as often as an object; an empty list reads as both.
    if (isScalarType(inner))
        return (
            ({Int: 0, Float: 0, Boolean: false, String: ""} as Record<string, unknown>)[
                inner.name
            ] ?? (inner.name === "jsonb" ? [] : "")
        )
    return null
}

/** `sequent_backend_contest` -> `contest_id`, the column a child row points at it with. */
const foreignKey = (table: string) => `${table.replace(/^sequent_backend_/, "")}_id`

/**
 * Resolves every field from the tables: root fields name tables (`<table>`,
 * `<table>_by_pk`, `<table>_aggregate`); a row's relationship to another table follows
 * its foreign keys either way; any other field is the row's column, or empty.
 */
const resolver =
    (tables: Tables): GraphQLFieldResolver<unknown, unknown> =>
    (source, args, _context, info) => {
        const name = info.fieldName
        const record = source as Row | null
        if (record && typeof record === "object" && name in record) return record[name]

        const type = getNamedType(info.returnType)
        const atRoot = info.parentType === info.schema.getQueryType()
        const table = name.replace(AGGREGATE, "").replace(BY_PK, "")
        if (atRoot && TABLE.test(table) && tables[table] !== undefined) {
            if (BY_PK.test(name)) return tables[table].find((row) => row.id === args.id) ?? null
            const rows = selected(tables[table], args)
            return AGGREGATE.test(name) ? aggregate(rows) : rows
        }
        if (atRoot && TABLE.test(table))
            return AGGREGATE.test(name) ? aggregate([]) : empty(info.returnType)

        // A relationship of a row: the target table is the field's type.
        const target = type.name.replace(AGGREGATE, "")
        if (record && TABLE.test(target) && tables[target] !== undefined) {
            const parentTable = info.parentType.name
            const many = isListType(getNullableType(info.returnType)) || AGGREGATE.test(type.name)
            if (many) {
                const key = foreignKey(parentTable)
                const rows = selected(
                    tables[target].filter((row) => row[key] === record.id),
                    args
                )
                return AGGREGATE.test(type.name) ? aggregate(rows) : rows
            }
            const id = record[`${name}_id`] ?? record[foreignKey(target)]
            return tables[target].find((row) => row.id === id) ?? null
        }
        return empty(info.returnType)
    }

/**
 * An Apollo client that answers every query from the document's rows, through the
 * portal's own schema: the reply has the shape, types and `__typename`s the server's
 * would. Mutations are refused, since the view is read-only; nothing reaches a network.
 */
export function localApolloClient(tables: Tables, introspection: string) {
    const types = adminSchema(introspection)
    const fieldResolver = resolver(tables)
    return new ApolloClient({
        cache: new InMemoryCache(),
        defaultOptions: {
            watchQuery: {fetchPolicy: "cache-first", errorPolicy: "all"},
            query: {fetchPolicy: "cache-first", errorPolicy: "all"},
        },
        link: new ApolloLink(
            (operation) =>
                new Observable((observer) => {
                    const definition = operation.query.definitions.find(
                        (node) => node.kind === "OperationDefinition"
                    )
                    if (
                        definition &&
                        "operation" in definition &&
                        definition.operation !== "query"
                    ) {
                        observer.error(
                            new ReadOnlyError(definition.operation, operation.operationName)
                        )
                        return
                    }
                    Promise.resolve(
                        execute({
                            schema: types,
                            document: operation.query,
                            operationName: operation.operationName || undefined,
                            variableValues: operation.variables,
                            fieldResolver,
                        })
                    ).then(
                        (result) => {
                            if (result.errors?.length)
                                console.warn(
                                    `admin preview: ${operation.operationName}:`,
                                    result.errors.map(({message}) => message).join("; ")
                                )
                            // A field the rows cannot fill is null; the rest still shows.
                            observer.next({data: result.data ?? null})
                            observer.complete()
                        },
                        (error: unknown) => observer.error(error)
                    )
                })
        ),
    })
}
