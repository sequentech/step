// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import {readFileSync} from "fs"
import {resolve} from "path"
import {
    Kind,
    buildASTSchema,
    execute,
    parse,
    print,
    validate,
    visit,
    type DefinitionNode,
    type DocumentNode,
    type FieldNode,
    type GraphQLSchema,
    type OperationDefinitionNode,
} from "graphql"
import {IMPORT_PROJECT_SCHEDULE, PREVIEW_PROJECT_SCHEDULE_IMPORT} from "./PluginPlatform"

const BUILT_IN = new Set(["String", "Int", "Float", "Boolean", "ID"])

// The actions Hasura forwards to Harvest. The file repeats `type Query` and
// `type Mutation` blocks and leaves Hasura's own scalars undeclared, so later
// blocks become extensions and every undeclared name becomes a scalar.
const actionSchema = (): GraphQLSchema => {
    const sdl = readFileSync(
        resolve(__dirname, "../../../../hasura/metadata/actions.graphql"),
        "utf8"
    )
    const document = parse(sdl)
    const defined = new Set<string>()
    const definitions = document.definitions.map((definition) => {
        if (!("name" in definition) || !definition.name) return definition
        const name = definition.name.value
        if (!defined.has(name)) {
            defined.add(name)
            return definition
        }
        switch (definition.kind) {
            case Kind.OBJECT_TYPE_DEFINITION:
                return {...definition, kind: Kind.OBJECT_TYPE_EXTENSION}
            case Kind.INPUT_OBJECT_TYPE_DEFINITION:
                return {...definition, kind: Kind.INPUT_OBJECT_TYPE_EXTENSION}
            case Kind.ENUM_TYPE_DEFINITION:
                return {...definition, kind: Kind.ENUM_TYPE_EXTENSION}
            default:
                return definition
        }
    }) as unknown as DefinitionNode[]
    const referenced = new Set<string>()
    visit(document, {
        NamedType(node) {
            referenced.add(node.name.value)
        },
    })
    const scalars = Array.from(referenced)
        .filter((name) => !defined.has(name) && !BUILT_IN.has(name))
        .map((name) => `scalar ${name}`)
        .join("\n")
    const extra = scalars ? parse(scalars).definitions : []
    return buildASTSchema({kind: Kind.DOCUMENT, definitions: [...extra, ...definitions]})
}

const operation = (document: DocumentNode) =>
    document.definitions.find(
        (definition): definition is OperationDefinitionNode =>
            definition.kind === "OperationDefinition"
    )!

const rootField = (document: DocumentNode) =>
    operation(document).selectionSet.selections[0] as FieldNode

const variables = (document: DocumentNode) =>
    operation(document).variableDefinitions?.map((variable) => [
        variable.variable.name.value,
        print(variable.type),
    ])

const argumentsOf = (document: DocumentNode) =>
    rootField(document).arguments?.map((argument) => [
        argument.name.value,
        argument.value.kind === Kind.VARIABLE ? argument.value.name.value : print(argument.value),
    ])

const PREVIEW = "preview_project_schedule_import"
const IMPORT = "import_project_schedule"
const DOCUMENTS: Array<[string, DocumentNode, string]> = [
    ["preview", PREVIEW_PROJECT_SCHEDULE_IMPORT, PREVIEW],
    ["import", IMPORT_PROJECT_SCHEDULE, IMPORT],
]

// The two package sources, shaped exactly as PluginProvider's packageSchedule
// sends them: one source id set, the other null.
const SOURCES: Array<[string, Record<string, string | null>]> = [
    [
        "an uploaded package",
        {document_id: "doc-1", applied_task_id: null, name: "Schedule", timezone: "UTC"},
    ],
    [
        "the applied package",
        {document_id: null, applied_task_id: "apply-task-1", name: "Schedule", timezone: null},
    ],
]

describe("project schedule package mutations", () => {
    it("import names its package source exactly as preview does", () => {
        expect(variables(IMPORT_PROJECT_SCHEDULE)).toEqual(
            variables(PREVIEW_PROJECT_SCHEDULE_IMPORT)
        )
        expect(argumentsOf(IMPORT_PROJECT_SCHEDULE)).toEqual(
            argumentsOf(PREVIEW_PROJECT_SCHEDULE_IMPORT)
        )
        expect(argumentsOf(IMPORT_PROJECT_SCHEDULE)).toEqual([
            ["document_id", "document_id"],
            ["applied_task_id", "applied_task_id"],
            ["name", "name"],
            ["timezone", "timezone"],
        ])
        // Neither source is required by the client: Harvest decides whether
        // exactly one was named and refuses anything else.
        expect(variables(IMPORT_PROJECT_SCHEDULE)).toEqual([
            ["document_id", "String"],
            ["applied_task_id", "String"],
            ["name", "String!"],
            ["timezone", "String"],
        ])
    })

    describe("against Hasura's action schema", () => {
        let schema: GraphQLSchema
        beforeAll(() => {
            schema = actionSchema()
        })

        it.each(DOCUMENTS)("%s validates", (_, document) => {
            expect(validate(schema, document).map(({message}) => message)).toEqual([])
        })

        describe.each(SOURCES)("from %s", (_, input) => {
            it.each(DOCUMENTS)(
                "%s forwards the source to the action",
                async (__, document, field) => {
                    const received: Record<string, unknown> = {}
                    const result = await execute({
                        schema,
                        document,
                        variableValues: input,
                        rootValue: {
                            [field]: (args: Record<string, unknown>) => {
                                received[field] = args
                                return {data: {ok: true}}
                            },
                        },
                    })
                    expect(result.errors).toBeUndefined()
                    expect(result.data).toEqual({[field]: {data: {ok: true}}})
                    expect(received[field]).toEqual(input)
                }
            )

            it("import sends what preview sent", async () => {
                const sent: Record<string, unknown> = {}
                const record = (field: string) => (args: unknown) => {
                    sent[field] = args
                    return {data: null}
                }
                const rootValue = {[PREVIEW]: record(PREVIEW), [IMPORT]: record(IMPORT)}
                for (const [, document] of DOCUMENTS) {
                    const result = await execute({
                        schema,
                        document,
                        variableValues: input,
                        rootValue,
                    })
                    expect(result.errors).toBeUndefined()
                }
                expect(sent[IMPORT]).toEqual(sent[PREVIEW])
            })
        })
    })
})
