/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// What the embed gives the portal's screens: a viewer who may only read the document's
// tenant, settings that reach no service, the document's rows behind the data provider and
// Apollo, the event's page (on its Tally tab for a tally), and the tally's results database
// registered before any screen can query it. react-admin's Admin is replaced by a probe that
// reads what a screen would.
import React, {useContext} from "react"
import {act, render, screen, waitFor} from "@testing-library/react"
import {useLocation} from "react-router-dom"
import type {Database} from "sql.js"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {TenantContext} from "@/providers/TenantContextProvider"
import {ApolloContext} from "@/providers/ApolloContextProvider"
import {useElectionEventTallyStore} from "@/providers/ElectionEventTallyProvider"
import {useDatabaseContext} from "@/hooks/useSQLiteDatabase"
import {IPermissions} from "@/types/keycloak"
import {TALLY_TAB_ID} from "@/services/trusteeKeysStepUp"
import {EAdminPreviewKind, type AdminEventDocument, type AdminTallyDocument} from "./protocol"
import {EMBED_RESULTS_DATABASE, tablesOf} from "./tables"
import {ReadOnlyError} from "./memoryData"

const mockAdminProps = jest.fn()
const mockResources: string[] = []
const mockLocalApolloClient = jest.fn()

// React Router needs the encoders that jsdom lacks.
jest.mock("react-router-dom", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-router-dom")
})
jest.mock("react-admin", () => {
    const React = require("react")
    return {
        memoryStore: () => ({kind: "memory store"}),
        Resource: ({name}: {name: string}) => {
            mockResources.push(name)
            return null
        },
        Admin: ({children, ...props}: {children: React.ReactNode}) => {
            mockAdminProps(props)
            // Reads what the portal's screens would, where react-admin's Admin is.
            const Probe = () =>
                React.createElement(
                    "pre",
                    {"data-testid": "probe"},
                    JSON.stringify((global as any).mockReadScreenContext())
                )
            return React.createElement(React.Fragment, null, children, React.createElement(Probe))
        },
    }
})
jest.mock("./localApollo", () => ({
    localApolloClient: (...args: unknown[]) => mockLocalApolloClient(...args),
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthenticated: false,
        tokenParsed: {from: "the portal"},
    }),
}))
jest.mock("@/providers/TenantContextProvider", () => ({
    TenantContext: require("react").createContext({tenantId: null}),
}))
jest.mock("@/providers/ApolloContextProvider", () => ({
    ApolloContext: require("react").createContext({apolloClient: null, role: null}),
}))
jest.mock("@/services/AdminTheme", () => ({fullAdminTheme: require("@mui/material").createTheme()}))
jest.mock("@/services/AdminTranslation", () => ({adminI18nProvider: {kind: "i18n"}}))
const passThrough =
    () =>
    ({children}: {children: React.ReactNode}) =>
        children
jest.mock("@/providers/NewResourceProvider", () => ({
    __esModule: true,
    default: ({children}: {children: unknown}) => children,
}))
for (const [module, name] of [
    ["@/providers/ElectionEventContextProvider", "ElectionEventContextProvider"],
    ["@/providers/ElectionContextProvider", "ElectionContextProvider"],
    ["@/providers/ContestContextProvider", "ContestContextProvider"],
    ["@/providers/CandidateContextProvider", "CandidateContextProvider"],
    ["@/providers/PublishContextProvider", "PublishContextProvider"],
    ["@/providers/WidgetsContextProvider", "WidgetsContextProvider"],
    ["@/components/StyledAppAtom", "StyledAppAtom"],
] as const)
    jest.doMock(module, () => ({[name]: passThrough()}))
for (const [module, name] of [
    ["@/components/CustomLayout", "CustomLayout"],
    ["@/resources/ElectionEvent/ElectionEventBaseTabs", "ElectionEventBaseTabs"],
    ["@/resources/ElectionEvent/ElectionBaseTabs", "ElectionBaseTabs"],
    ["@/resources/Contest/ContestBaseTabs", "ContestBaseTabs"],
    ["@/resources/Candidate/CandidateBaseTabs", "CandidateBaseTabs"],
    ["@/resources/Area/ListArea", "ListArea"],
    ["@/resources/Area/UpsertArea", "UpsertArea"],
] as const)
    jest.doMock(module, () => ({[name]: () => null}))
// Resolve after the scoped mocks above.
const {AdminEmbed, READ_ONLY_ROLES} = require("./AdminEmbed") as typeof import("./AdminEmbed")

/** What a screen reads from the embed's contexts. */
function readScreenContext() {
    const auth = useContext(AuthContext) as any
    const settings = useContext(SettingsContext)
    const tenant = useContext(TenantContext) as any
    const apollo = useContext(ApolloContext) as any
    const {tallyId} = useElectionEventTallyStore()
    const {databases} = useDatabaseContext()
    const location = useLocation()
    return {
        auth: {
            isAuthenticated: auth.isAuthenticated,
            tenantId: auth.tenantId,
            username: auth.username,
            tokenParsed: auth.tokenParsed,
            readsElections: auth.isAuthorized(false, "tenant", IPermissions.ELECTION_READ),
            readsOtherTenant: auth.isAuthorized(false, "other", IPermissions.ELECTION_READ),
            writesElections: auth.isAuthorized(false, "tenant", IPermissions.ELECTION_WRITE),
            anyOf: auth.isAuthorized(false, "tenant", [
                IPermissions.ELECTION_WRITE,
                IPermissions.TALLY_READ,
            ]),
            hasTallyRead: auth.hasRole(IPermissions.TALLY_READ),
            hasTallyWrite: auth.hasRole(IPermissions.TALLY_WRITE),
            token: auth.getAccessToken() ?? null,
            gold: auth.isGoldUser(),
            logout: auth.logout() ?? null,
        },
        settings: {
            loaded: settings.loaded,
            poll: settings.globalSettings.QUERY_POLL_INTERVAL_MS,
            hasura: settings.globalSettings.HASURA_URL,
            keycloak: settings.globalSettings.KEYCLOAK_URL,
            version: settings.globalSettings.APP_VERSION,
            kept: (settings.globalSettings as any).OUTER_ONLY,
        },
        tenant: {
            tenantId: tenant.tenantId,
            tenant: tenant.tenant ?? null,
            setTenantId: tenant.setTenantId("other") ?? null,
            setTenant: tenant.setTenant(null) ?? null,
        },
        apollo: {client: apollo.apolloClient?.name ?? null, role: apollo.role},
        tallyId,
        databases: Array.from(databases.keys()),
        location: `${location.pathname}${location.search}`,
    }
}
;(global as any).mockReadScreenContext = readScreenContext

const scope = {tenant_id: "tenant", election_event_id: "event"}
const event: AdminEventDocument = {
    version: 1,
    tenantId: "tenant",
    electionEvent: {...scope, id: "event"},
    elections: [{...scope, id: "e1"}],
    contests: [],
    candidates: [],
    areas: [{...scope, id: "a1", name: "North"}],
    areaContests: [],
}
const tally: AdminTallyDocument = {
    version: 1,
    tenantId: "tenant",
    electionEventId: "event",
    tallySession: {...scope, id: "t1"},
    executions: [],
    results: {
        elections: [],
        contests: [],
        candidates: [],
        areas: [],
        areaContests: [],
        areaCandidates: [],
    },
    event,
}

const probe = () => JSON.parse(screen.getByTestId("probe").textContent ?? "{}")

beforeEach(() => {
    mockAdminProps.mockClear()
    mockResources.length = 0
    mockLocalApolloClient.mockReset().mockReturnValue({name: "local client"})
})

test("a viewer may read the document's tenant and nothing else", () => {
    const writes = Object.values(IPermissions).filter((role) => /write|create|delete/.test(role))
    expect(writes.length).toBeGreaterThan(0)
    expect(READ_ONLY_ROLES.filter((role) => writes.includes(role as IPermissions))).toEqual([])

    const request = {kind: EAdminPreviewKind.EVENT, data: event} as const
    render(
        <SettingsContext.Provider
            value={{
                loaded: false,
                globalSettings: {OUTER_ONLY: "kept", HASURA_URL: "https://real"} as never,
            }}
        >
            <AdminEmbed request={request} tables={tablesOf(request)} introspection="SCHEMA" />
        </SettingsContext.Provider>
    )
    const seen = probe()
    expect(seen.auth).toEqual({
        isAuthenticated: true,
        tenantId: "tenant",
        username: "test viewer",
        // The rest of the portal's auth context is kept.
        tokenParsed: {from: "the portal"},
        readsElections: true,
        readsOtherTenant: false,
        writesElections: false,
        anyOf: true,
        hasTallyRead: true,
        hasTallyWrite: false,
        token: null,
        gold: false,
        logout: null,
    })
    // Nothing polls and no service is reachable; other settings are the portal's.
    expect(seen.settings).toEqual({
        loaded: true,
        poll: 24 * 3_600_000,
        hasura: "https://hasura.admin-preview.invalid/v1/graphql",
        keycloak: "https://keycloak.admin-preview.invalid/",
        version: "preview",
        kept: "kept",
    })
    // The document has no tenant row; the tenant cannot be switched.
    expect(seen.tenant).toEqual({
        tenantId: "tenant",
        tenant: null,
        setTenantId: null,
        setTenant: null,
    })
})

test("an event opens on its page, with the document's rows behind every query", async () => {
    const request = {kind: EAdminPreviewKind.EVENT, data: event} as const
    const tables = {...tablesOf(request), sequent_backend_tenant: [{id: "tenant", slug: "acme"}]}
    render(<AdminEmbed request={request} tables={tables} introspection="SCHEMA" />)
    const seen = probe()
    expect(seen.location).toBe("/sequent_backend_election_event/event")
    expect(seen.tallyId).toBeNull()
    expect(seen.databases).toEqual([])
    expect(seen.tenant.tenant).toEqual({id: "tenant", slug: "acme"})
    expect(seen.apollo).toEqual({client: "local client", role: "admin-preview"})
    expect(mockLocalApolloClient).toHaveBeenCalledWith(tables, "SCHEMA")

    expect(mockResources).toEqual([
        "sequent_backend_election_event",
        "sequent_backend_election",
        "sequent_backend_contest",
        "sequent_backend_candidate",
        "sequent_backend_area",
    ])
    const props = mockAdminProps.mock.calls[0][0]
    expect(props.disableTelemetry).toBe(true)
    expect(props.i18nProvider).toEqual({kind: "i18n"})
    expect(props.store).toEqual({kind: "memory store"})
    // react-admin reads the document's rows and cannot change them.
    const {data} = await props.dataProvider.getOne("sequent_backend_area", {id: "a1"})
    expect(data.name).toBe("North")
    await expect(
        props.dataProvider.delete("sequent_backend_area", {id: "a1"})
    ).rejects.toBeInstanceOf(ReadOnlyError)
})

test("a tally opens on the Tally tab with its session open and its results database registered", async () => {
    const request = {kind: EAdminPreviewKind.TALLY, data: tally} as const
    const database = {name: "results"} as unknown as Database
    render(
        <AdminEmbed
            request={request}
            tables={tablesOf(request)}
            introspection="SCHEMA"
            database={database}
        />
    )
    // The screens mount only once the database is registered and the session is open.
    await waitFor(() => screen.getByTestId("probe"))
    const seen = probe()
    expect(seen.location).toBe(`/sequent_backend_election_event/event?tabId=${TALLY_TAB_ID}`)
    expect(seen.tallyId).toBe("t1")
    expect(seen.databases).toEqual([EMBED_RESULTS_DATABASE])
})

test("the screens wait for the session to open before they mount", async () => {
    const request = {kind: EAdminPreviewKind.TALLY, data: tally} as const
    const reads: Array<{tallyId: string | null; databases: string[]}> = []
    ;(global as any).mockReadScreenContext = () => {
        const {tallyId} = useElectionEventTallyStore()
        const {databases} = useDatabaseContext()
        reads.push({tallyId, databases: Array.from(databases.keys())})
        return {}
    }
    try {
        await act(async () => {
            render(
                <AdminEmbed
                    request={request}
                    tables={tablesOf(request)}
                    introspection="SCHEMA"
                    database={{} as Database}
                />
            )
        })
        expect(reads.length).toBeGreaterThan(0)
        expect(reads).toEqual(
            reads.map(() => ({tallyId: "t1", databases: [EMBED_RESULTS_DATABASE]}))
        )
    } finally {
        ;(global as any).mockReadScreenContext = readScreenContext
    }
})

test("a results database is registered before any screen mounts", async () => {
    // An event opens no session, so only the database holds the screens back.
    const request = {kind: EAdminPreviewKind.EVENT, data: event} as const
    const reads: string[][] = []
    ;(global as any).mockReadScreenContext = () => {
        reads.push(Array.from(useDatabaseContext().databases.keys()))
        return {}
    }
    try {
        await act(async () => {
            render(
                <AdminEmbed
                    request={request}
                    tables={tablesOf(request)}
                    introspection="SCHEMA"
                    database={{} as Database}
                />
            )
        })
        expect(reads.length).toBeGreaterThan(0)
        expect(reads).toEqual(reads.map(() => [EMBED_RESULTS_DATABASE]))
    } finally {
        ;(global as any).mockReadScreenContext = readScreenContext
    }
})
