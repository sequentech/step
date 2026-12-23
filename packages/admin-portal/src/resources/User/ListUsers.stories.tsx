// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext} from "react"
import type {StoryObj} from "@storybook/react"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {expect, spyOn, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider, type RaRecord} from "react-admin"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import {dataBoundary} from "@/__stories__/dataBoundary"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {ListUsers} from "./ListUsers"

const USER_ID = "33333333-3333-4333-8333-333333333333"
const DOCUMENT_ID = "44444444-4444-4444-8444-444444444444"
const UPLOAD_URL = "https://admin-story.invalid/upload/users"
const CHECKSUM = "ab".repeat(32)
const event = {id: EVENT_ID, tenant_id: TENANT_ID, name: "Council", presentation: {}}
const user = {
    id: USER_ID,
    username: "alice",
    enabled: true,
    email_verified: false,
    attributes: {},
    votes_info: [],
}
const AREA_ID = "55555555-5555-4555-8555-555555555555"
const AREA_ELECTIONS = {
    sequent_backend_area_contest: ["mayor", "council"].map((election) => ({
        id: `${election}-area-contest`,
        area_id: AREA_ID,
        contest: {id: `${election}-contest`, election_id: `${election}-election`},
    })),
    sequent_backend_election: ["mayor", "council"].map((election) => ({
        id: `${election}-election`,
        external_id: election,
    })),
}
const area = {id: AREA_ID, name: "North"}
// Alice and Carol aren't restricted, Bob is restricted to one Election.
const electionVoters = [
    {...user, area},
    {
        ...user,
        id: "listed-user",
        username: "bob",
        area,
        attributes: {"authorized-election-ids": ["council", null]},
    },
    {...user, id: "no-area-user", username: "carol"},
]
interface Scenario {
    permissions: string[]
    eventScope: boolean
    messagingRecords: "none" | "channels"
    areaElections?: "loads" | "fails" | "pending"
}
let boundary: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof dataBoundary>
function Fixture({permissions, eventScope}: Scenario) {
    const auth = useContext(AuthContext)
    const settings = useContext(SettingsContext)
    return (
        <AdminStoryProvider boundary={boundary} dataProvider={data.provider}>
            <AuthContext.Provider
                value={{
                    ...auth,
                    isAuthorized: (_super, _tenant, permission) =>
                        permissions.includes(String(permission)),
                }}
            >
                <SettingsContext.Provider
                    value={{
                        ...settings,
                        globalSettings: {
                            ...settings.globalSettings,
                            QUERY_POLL_INTERVAL_MS: 3600000,
                        },
                    }}
                >
                    <RecordContextProvider value={eventScope ? event : undefined}>
                        <ListUsers electionEventId={eventScope ? EVENT_ID : undefined} />
                    </RecordContextProvider>
                </SettingsContext.Provider>
            </AuthContext.Provider>
        </AdminStoryProvider>
    )
}
const meta = {
    title: "Admin/User/ListUsers",
    component: ListUsers,
    args: {
        permissions: [
            "voter-create",
            "voter-write",
            "voter-delete",
            "voter-import",
            "voter-export",
        ],
        eventScope: true,
        messagingRecords: "none",
    },
    beforeEach: ({args}) => {
        boundary = graphqlBoundary({
            GetAreaElections: () => {
                if (args.areaElections === "pending") return new Promise<never>(() => {})
                if (args.areaElections === "fails") throw new Error("Lookup failed")
                return {data: AREA_ELECTIONS}
            },
            GetUserProfileConfiguration: () => ({
                data: {
                    get_user_profile_configuration: {
                        attributes: [
                            ...(args.areaElections
                                ? [
                                      {
                                          name: "authorized-election-ids",
                                          display_name: "Elections",
                                          multivalued: true,
                                          annotations: {},
                                          validations: {},
                                          group: null,
                                          required: null,
                                          permissions: null,
                                          selector: null,
                                      },
                                  ]
                                : []),
                            {
                                name: "username",
                                display_name: "Username",
                                multivalued: false,
                                annotations: {},
                                validations: {},
                                group: null,
                                required: null,
                                permissions: null,
                                selector: null,
                            },
                        ],
                        groups: [],
                    },
                },
            }),
            GetUploadUrl: () => ({
                data: {get_upload_url: {url: UPLOAD_URL, document_id: DOCUMENT_ID}},
            }),
            ImportUsers: () => ({
                data: {
                    import_users: {
                        task_execution: {
                            id: "task-import",
                            name: "import users",
                            execution_status: "IN_PROGRESS",
                            created_at: null,
                            start_at: null,
                            end_at: null,
                            logs: null,
                            annotations: null,
                            labels: null,
                            executed_by_user: null,
                            tenant_id: TENANT_ID,
                            election_event_id: EVENT_ID,
                            type: "IMPORT_USERS",
                        },
                    },
                },
            }),
        })
        data = dataBoundary({
            getList: async <RecordType extends RaRecord>(resource: string) => {
                if (resource === "user" && args.areaElections) {
                    return {
                        data: electionVoters as unknown as RecordType[],
                        total: electionVoters.length,
                    }
                }
                if (resource === "user") {
                    const users =
                        args.messagingRecords === "channels"
                            ? [
                                  {
                                      ...user,
                                      attributes: {
                                          "sequent.read-only.message-channel": ["WHATSAPP"],
                                          "sequent.read-only.message-number": ["+15550100001"],
                                      },
                                  },
                                  {
                                      ...user,
                                      id: "sms-user",
                                      username: "bob",
                                      attributes: {
                                          "sequent.read-only.message-channel": ["SMS"],
                                          "sequent.read-only.message-number": ["+15550100002"],
                                      },
                                  },
                                  {
                                      ...user,
                                      id: "email-user",
                                      username: "carol",
                                      email: "carol@example.org",
                                  },
                                  {
                                      ...user,
                                      id: "viber-user",
                                      username: "dave",
                                      attributes: {
                                          "sequent.read-only.message-channel": ["VIBER"],
                                          "sequent.read-only.message-number": ["+15550100003"],
                                      },
                                  },
                                  {
                                      ...user,
                                      id: "messenger-user",
                                      username: "erin",
                                      attributes: {
                                          "sequent.read-only.message-channel": ["MESSENGER"],
                                          "sequent.read-only.messenger-id": ["demo-psid"],
                                          "sequent.read-only.messenger-page": ["demo-page"],
                                      },
                                  },
                                  {...user, id: "no-channel-user", username: "frank"},
                              ]
                            : [user]
                    return {data: users as unknown as RecordType[], total: users.length}
                }
                if (resource === "role") return {data: [] as RecordType[], total: 0}
                data.unexpected.push(resource)
                throw new Error("Unexpected list resource")
            },
            getMany: async <RecordType extends RaRecord>(
                resource: string,
                {ids}: {ids: readonly (string | number)[]}
            ) => {
                if (resource !== "sequent_backend_election_by_external_id") {
                    data.unexpected.push(resource)
                    throw new Error("Unexpected related read")
                }
                const elections = ids.map((id) => ({
                    id,
                    name: id === "mayor" ? "Mayor" : "Council",
                }))
                return {data: elections as unknown as RecordType[]}
            },
            getOne: async <RecordType extends RaRecord>(
                resource: string,
                {id}: {id: string | number}
            ) => {
                if (resource !== "sequent_backend_election_event" || id !== EVENT_ID) {
                    data.unexpected.push(`${resource}/${id}`)
                    throw new Error("Unexpected event read")
                }
                return {data: event as unknown as RecordType}
            },
        })
        const uploads: string[] = []
        const fetch = spyOn(window, "fetch").mockImplementation(async (url, init) => {
            if (url !== UPLOAD_URL || init?.method !== "PUT") {
                uploads.push(`${init?.method} ${url}`)
                throw new Error("Unexpected upload")
            }
            return new Response(null, {status: 200})
        })
        const services = boundary
        const records = data
        return () => {
            try {
                expect(services.unexpected).toEqual([])
                expect(records.unexpected).toEqual([])
                expect(uploads).toEqual([])
            } finally {
                fetch.mockRestore()
            }
        }
    },
    render: (args) => <Fixture {...args} />,
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>
async function loaded(canvasElement: HTMLElement) {
    const canvas = within(canvasElement)
    await canvas.findByText("alice")
    expect(data.calls.find((call) => call.args[0] === "user")?.args[1]).toMatchObject({
        filter: {tenant_id: TENANT_ID},
    })
    return canvas
}
export const PermittedActionsAreVisible: Story = {
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        for (const name of ["Add", "Import", "Export"])
            expect(canvas.getByRole("button", {name})).toBeVisible()
        await userEvent.click(canvas.getByRole("button", {name: "Actions"}))
        const menu = within(await within(document.body).findByRole("menu"))
        await waitFor(() => expect(menu.getByRole("menuitem", {name: "Edit"})).toBeVisible())
        expect(menu.getByRole("menuitem", {name: "Delete"})).toBeVisible()
        expect(menu.queryByRole("menuitem", {name: "Send Communication"})).not.toBeInTheDocument()
        await userEvent.keyboard("{Escape}")
        await waitFor(() =>
            expect(within(document.body).queryByRole("menu")).not.toBeInTheDocument()
        )
    },
}
export const RestrictedActionsAreHidden: Story = {
    args: {permissions: []},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        for (const name of ["Add", "Import", "Export"])
            expect(canvas.queryByRole("button", {name})).not.toBeInTheDocument()
        expect(canvas.queryByRole("button", {name: "Actions"})).not.toBeInTheDocument()
        expect(boundary.calls.map((call) => call.name)).toEqual(["GetUserProfileConfiguration"])
    },
}
export const UserImportDoesNotGrantVoterImport: Story = {
    args: {permissions: ["user-import"]},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        expect(canvas.queryByRole("button", {name: "Import"})).not.toBeInTheDocument()
    },
}
export const VoterImportDoesNotGrantTenantImport: Story = {
    args: {permissions: ["voter-import"], eventScope: false},
    parameters: {router: {initialEntries: ["/user-roles"]}},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        expect(canvas.queryByRole("button", {name: "Import"})).not.toBeInTheDocument()
    },
}
async function importFile(canvasElement: HTMLElement, eventScope: boolean) {
    const canvas = await loaded(canvasElement)
    await userEvent.click(canvas.getByRole("button", {name: "Import"}))
    const body = within(document.body)
    await userEvent.type(
        await body.findByRole("textbox", {name: "Integrity Check (SHA-256)"}),
        CHECKSUM
    )
    const input = document.querySelector<HTMLInputElement>('input[type="file"]')
    if (!input) throw new Error("Import drawer file picker is missing")
    await userEvent.upload(
        input,
        new File(['[{"username":"alice"}]'], "users.json", {type: "application/json"})
    )
    await waitFor(() => expect(body.getByRole("button", {name: "Import"})).toBeEnabled())
    await userEvent.click(body.getByRole("button", {name: "Import"}))
    await waitFor(() =>
        expect(boundary.calls.filter((call) => call.name === "ImportUsers")).toHaveLength(1)
    )
    expect(boundary.calls.find((call) => call.name === "ImportUsers")?.variables).toEqual({
        tenantId: TENANT_ID,
        documentId: DOCUMENT_ID,
        electionEventId: eventScope ? EVENT_ID : undefined,
        sha256: CHECKSUM,
    })
    await waitFor(() =>
        expect(
            body.queryByRole("textbox", {name: "Integrity Check (SHA-256)"})
        ).not.toBeInTheDocument()
    )
}
export const VoterImportIncludesEventScope: Story = {
    args: {permissions: ["voter-import"]},
    play: ({canvasElement}) => importFile(canvasElement, true),
}
export const TenantUserImportHasNoEventScope: Story = {
    args: {permissions: ["user-import"], eventScope: false},
    parameters: {router: {initialEntries: ["/user-roles"]}},
    play: ({canvasElement}) => importFile(canvasElement, false),
}

export const MessagingChannelColumn: Story = {
    args: {permissions: ["ee-voters-columns"], messagingRecords: "channels"},
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        expect(canvas.queryByRole("columnheader", {name: "Messaging channel"})).toBeNull()
        await userEvent.click(canvas.getByRole("button", {name: "Columns"}))
        const picker = within(canvasElement.ownerDocument.body)
        await userEvent.click(await picker.findByLabelText("Messaging channel"))
        await userEvent.keyboard("{Escape}")
        const header = canvas.getByRole("columnheader", {name: "Messaging channel"})
        await expect(header).toBeVisible()
        const columnIndex = (header as HTMLTableCellElement).cellIndex
        for (const [name, channel] of [
            ["alice", "WhatsApp"],
            ["bob", "SMS"],
            ["carol", "Email"],
            ["dave", "Viber"],
            ["erin", "Facebook Messenger"],
            ["frank", "-"],
        ]) {
            const row = canvas.getByText(name).closest("tr")
            if (!row) throw new Error(`Missing voter row ${name}`)
            await expect(
                within(row.children[columnIndex] as HTMLElement).getByText(channel, {exact: true})
            ).toBeVisible()
        }
        expect(canvas.queryByText("+15550100001")).toBeNull()
        expect(canvas.queryByText("demo-psid")).toBeNull()
    },
}

export const MessagingChannelColumnOnPhone: Story = {
    ...MessagingChannelColumn,
    globals: {viewport: {value: "mobile1", isRotated: false}},
}

export const SelectionReplacesTopActions: Story = {
    parameters: {widgets: ["SelectionAwareListActions"]},
    args: {
        permissions: [
            "voter-create",
            "voter-write",
            "voter-delete",
            "voter-import",
            "voter-export",
            "ee-voters-columns",
        ],
        messagingRecords: "channels",
    },
    play: async ({canvasElement}) => {
        const canvas = await loaded(canvasElement)
        const actions = ["Columns", "Add", "Import", "Export"].map((name) =>
            canvas.getByRole("button", {name})
        )
        for (const action of actions) await expect(action).toBeVisible()
        const alice = canvas.getByText("alice").closest("tr")
        if (!alice) throw new Error("Missing voter row")
        const checkbox = within(alice).getByRole("checkbox")
        await userEvent.click(checkbox)
        await expect(checkbox).toBeChecked()
        for (const action of actions) await expect(action).not.toBeVisible()
        await expect(canvas.getByRole("button", {name: "Delete"})).toBeVisible()
        await userEvent.click(checkbox)
        for (const action of actions) await expect(action).toBeVisible()
        const selectPage = within(canvas.getAllByRole("row")[0]).getByRole("checkbox")
        await userEvent.click(selectPage)
        for (const action of actions) await expect(action).not.toBeVisible()
        await expect(canvas.getByRole("button", {name: "Delete"})).toBeVisible()
        await userEvent.click(selectPage)
        for (const action of actions) await expect(action).toBeVisible()
    },
}

export const SelectionReplacesTopActionsOnPhone: Story = {
    ...SelectionReplacesTopActions,
    globals: {viewport: {value: "mobile1", isRotated: false}},
}

/** The text of each voter's cell in the Elections column. */
async function electionCells(canvasElement: HTMLElement) {
    const canvas = await loaded(canvasElement)
    const header = canvas.getByRole("columnheader", {name: "Elections"})
    const column = (header as HTMLTableCellElement).cellIndex
    const cell = (name: string) => {
        const row = canvas.getByText(name).closest("tr")
        if (!row) throw new Error(`Missing voter row ${name}`)
        return row.children[column] as HTMLElement
    }
    return {canvas, header, cell}
}

export const ElectionsColumn: Story = {
    args: {areaElections: "loads"},
    play: async ({canvasElement}) => {
        const {header, cell} = await electionCells(canvasElement)
        await waitFor(() => expect(cell("alice")).toHaveTextContent("MayorCouncil"))
        await waitFor(() => expect(cell("bob")).toHaveTextContent(/^Council$/))
        expect(cell("carol")).toHaveTextContent(/^$/)
        // Sorting by a multi-valued attribute fails on the server.
        expect(within(header).queryByRole("button")).not.toBeInTheDocument()
    },
}

export const ElectionsColumnWhileTheAreasLoad: Story = {
    args: {areaElections: "pending"},
    play: async ({canvasElement}) => {
        const {cell} = await electionCells(canvasElement)
        await waitFor(() => expect(cell("alice")).toHaveTextContent("Loading data ..."))
        await waitFor(() => expect(cell("bob")).toHaveTextContent(/^Council$/))
        expect(cell("carol")).toHaveTextContent(/^$/)
    },
}

export const ElectionsColumnWhenTheAreasFail: Story = {
    args: {areaElections: "fails"},
    play: async ({canvasElement}) => {
        const {canvas, cell} = await electionCells(canvasElement)
        await waitFor(() => expect(cell("alice")).toHaveTextContent("A client error occurred"))
        await waitFor(() => expect(cell("bob")).toHaveTextContent(/^Council$/))
        expect(cell("carol")).toHaveTextContent(/^$/)
        // One message per voter must not be announced once per row.
        expect(canvas.queryByRole("alert")).not.toBeInTheDocument()
    },
}
