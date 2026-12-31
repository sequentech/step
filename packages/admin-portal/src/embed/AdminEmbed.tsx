// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useEffect, useMemo, useState, type PropsWithChildren} from "react"
import {useTranslation} from "react-i18next"
import {Admin, Resource, memoryStore} from "react-admin"
import {ApolloProvider} from "@apollo/client"
import {ThemeProvider} from "@mui/material"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import type {Database} from "sql.js"
import {fullAdminTheme} from "@/services/AdminTheme"
import {adminI18nProvider} from "@/services/AdminTranslation"
import {AuthContext, type AuthContextValues} from "@/providers/AuthContextProvider"
import {SettingsContext, type GlobalSettings} from "@/providers/SettingsContextProvider"
import {TenantContext} from "@/providers/TenantContextProvider"
import NewResourceContextProvider from "@/providers/NewResourceProvider"
import {ElectionEventContextProvider} from "@/providers/ElectionEventContextProvider"
import {ElectionContextProvider} from "@/providers/ElectionContextProvider"
import {ContestContextProvider} from "@/providers/ContestContextProvider"
import {CandidateContextProvider} from "@/providers/CandidateContextProvider"
import {
    ElectionEventTallyContextProvider,
    useElectionEventTallyStore,
} from "@/providers/ElectionEventTallyProvider"
import {PublishContextProvider} from "@/providers/PublishContextProvider"
import {ApolloContext} from "@/providers/ApolloContextProvider"
import {DatabaseProvider} from "@/providers/DatabaseProvider"
import {WidgetsContextProvider} from "@/providers/WidgetsContextProvider"
import {useDatabaseContext} from "@/hooks/useSQLiteDatabase"
import {StyledAppAtom} from "@/App"
import {CustomLayout} from "@/components/CustomLayout"
import {ElectionEventBaseTabs} from "@/resources/ElectionEvent/ElectionEventBaseTabs"
import {ElectionBaseTabs} from "@/resources/ElectionEvent/ElectionBaseTabs"
import {ContestBaseTabs} from "@/resources/Contest/ContestBaseTabs"
import {CandidateBaseTabs} from "@/resources/Candidate/CandidateBaseTabs"
import {ListArea} from "@/resources/Area/ListArea"
import {UpsertArea} from "@/resources/Area/UpsertArea"
import {IPermissions} from "@/types/keycloak"
import {EAdminPreviewKind, type AdminPreviewRequest} from "./protocol"
import {EMBED_RESULTS_DATABASE, eventIdOf, tenantOf, type Tables} from "./tables"
import {memoryDataProvider} from "./memoryData"
import {localApolloClient} from "./localApollo"

/**
 * What the viewer may do: read the event, its contents and its tally. The portal's screens
 * hide or disable what needs any other permission, so they are read-only as for an
 * auditor with these roles; the data provider and Apollo client refuse writes besides.
 */
export const READ_ONLY_ROLES: string[] = [
    IPermissions.TENANT_READ,
    IPermissions.ELECTION_EVENT_READ,
    IPermissions.ELECTION_READ,
    IPermissions.CONTEST_READ,
    IPermissions.CANDIDATE_READ,
    IPermissions.AREA_READ,
    IPermissions.TALLY_READ,
    IPermissions.TALLY_RESULTS_READ,
    IPermissions.KEYS_READ,
    IPermissions.ADMIN_DASHBOARD_VIEW,
    IPermissions.ELECTION_EVENT_DATA_TAB,
    IPermissions.ELECTION_EVENT_AREAS_TAB,
    IPermissions.ELECTION_EVENT_TALLY_TAB,
    IPermissions.ELECTION_DATA_TAB,
]

/** Nothing polls (the rows never change) and no service address is reachable. */
const EMBED_SETTINGS: Partial<GlobalSettings> = {
    QUERY_POLL_INTERVAL_MS: 24 * 3_600_000,
    QUERY_FAST_POLL_INTERVAL_MS: 24 * 3_600_000,
    KEYCLOAK_URL: "https://keycloak.admin-preview.invalid/",
    HASURA_URL: "https://hasura.admin-preview.invalid/v1/graphql",
    PUBLIC_BUCKET_URL: "https://public.admin-preview.invalid/",
    VOTING_PORTAL_URL: "https://voting.admin-preview.invalid",
    KIOSK_VOTING_PORTAL_URL: "",
    RESULTS_PORTAL_URL: "https://results.admin-preview.invalid",
    IVR_EMULATOR_BASE_URL: "",
    CUSTOM_URLS_DOMAIN_NAME: "admin-preview.invalid",
    APP_VERSION: "preview",
    APP_HASH: "preview",
    ACTIVATE_MIRU_EXPORT: false,
}

function viewerAuth(base: AuthContextValues, tenantId: string): AuthContextValues {
    const roles = new Set(READ_ONLY_ROLES)
    return {
        ...base,
        isAuthenticated: true,
        userId: "admin-preview",
        username: "test viewer",
        firstName: "Test viewer",
        email: "",
        tenantId,
        trustee: "",
        permissionLabels: [],
        hasRole: (role) => roles.has(role),
        isAuthorized: (_checkSuperAdmin, someTenantId, permission) =>
            someTenantId === tenantId && [permission].flat().some((role) => roles.has(role)),
        logout: () => undefined,
        getAccessToken: () => undefined,
        isGoldUser: () => false,
    }
}

/** Registers the tally's results database before the screens that query it mount. */
const ResultsDatabase: React.FC<PropsWithChildren<{database?: Database}>> = ({
    database,
    children,
}) => {
    const {databases, addDatabase} = useDatabaseContext()
    useEffect(() => {
        if (database) addDatabase(EMBED_RESULTS_DATABASE, database)
    }, [database, addDatabase])
    return database && !databases.has(EMBED_RESULTS_DATABASE) ? null : <>{children}</>
}

/**
 * Opens the tally session as an administrator does: the event's Tally tab, then the session
 * in its list. This release's event tabs open on the first tab and choosing the Tally tab
 * clears the open session, so the tab is chosen first and the session after.
 */
const OpenTally: React.FC<{tallyId?: string}> = ({tallyId}) => {
    const {setTallyId} = useElectionEventTallyStore()
    const {t} = useTranslation()
    useEffect(() => {
        if (!tallyId) return
        const label = t("electionEventScreen.tabs.tally")
        let opened: number | undefined
        const timer = window.setInterval(() => {
            const tab = Array.from(
                document.querySelectorAll<HTMLElement>(".MuiTabs-root [role=tab]")
            ).find((element) => element.textContent?.trim() === label)
            if (!tab) return
            window.clearInterval(timer)
            if (tab.getAttribute("aria-selected") !== "true") tab.click()
            opened = window.setTimeout(() => setTallyId(tallyId), 0)
        }, 100)
        return () => {
            window.clearInterval(timer)
            window.clearTimeout(opened)
        }
    }, [tallyId, setTallyId, t])
    return null
}

export interface AdminEmbedProps {
    request: AdminPreviewRequest
    tables: Tables
    introspection: string
    database?: Database
}

/**
 * The admin portal as an administrator sees an event or its tally: the portal's own
 * layout (its app bar and the event tree of elections, contests and candidates) and the
 * event's tabs, with the Tally tab open on the session for a tally. The rows come from
 * the document, through the same react-admin resources and GraphQL queries as in
 * production; nothing is fetched and nothing can be changed.
 */
export const AdminEmbed: React.FC<AdminEmbedProps> = ({
    request,
    tables,
    introspection,
    database,
}) => {
    const base = useContext(AuthContext)
    const settings = useContext(SettingsContext)
    const tenantId = tenantOf(request)
    const eventId = eventIdOf(request)
    const tallyId =
        request.kind === EAdminPreviewKind.TALLY ? String(request.data.tallySession.id) : undefined
    const dataProvider = useMemo(() => memoryDataProvider(tables), [tables])
    const client = useMemo(() => localApolloClient(tables, introspection), [tables, introspection])
    const [store] = useState(() => memoryStore())
    const auth = useMemo(() => viewerAuth(base, tenantId), [base, tenantId])
    const tenant = tables.sequent_backend_tenant?.[0]

    const router = useMemo(
        () =>
            createMemoryRouter(
                [
                    {
                        path: "*",
                        element: (
                            <Admin
                                dataProvider={dataProvider}
                                store={store}
                                layout={CustomLayout}
                                theme={fullAdminTheme as never}
                                i18nProvider={adminI18nProvider}
                                disableTelemetry
                            >
                                <Resource
                                    name="sequent_backend_election_event"
                                    show={ElectionEventBaseTabs}
                                    edit={ElectionEventBaseTabs}
                                    options={{label: "Election Events", isMenuParent: true}}
                                />
                                <Resource
                                    name="sequent_backend_election"
                                    show={ElectionBaseTabs}
                                    edit={ElectionBaseTabs}
                                    options={{
                                        label: "Elections",
                                        menuParent: "sequent_backend_election_event",
                                        foreignKeyFrom: "election_event_id",
                                    }}
                                />
                                <Resource
                                    name="sequent_backend_contest"
                                    show={ContestBaseTabs}
                                    edit={ContestBaseTabs}
                                    options={{
                                        label: "Contests",
                                        menuParent: "sequent_backend_election",
                                        foreignKeyFrom: "election_id",
                                    }}
                                />
                                <Resource
                                    name="sequent_backend_candidate"
                                    show={CandidateBaseTabs}
                                    edit={CandidateBaseTabs}
                                    options={{
                                        label: "Candidates",
                                        menuParent: "sequent_backend_contest",
                                        foreignKeyFrom: "contest_id",
                                    }}
                                />
                                <Resource
                                    name="sequent_backend_area"
                                    list={ListArea}
                                    edit={UpsertArea}
                                    options={{label: "Area"}}
                                />
                            </Admin>
                        ),
                    },
                ],
                {
                    initialEntries: [`/sequent_backend_election_event/${eventId}`],
                }
            ),
        [dataProvider, store, eventId]
    )

    return (
        <SettingsContext.Provider
            value={{
                loaded: true,
                globalSettings: {...settings.globalSettings, ...EMBED_SETTINGS},
            }}
        >
            <ThemeProvider theme={fullAdminTheme}>
                <AuthContext.Provider value={auth}>
                    <TenantContext.Provider
                        value={{
                            tenantId,
                            tenant: tenant as never,
                            setTenantId: () => undefined,
                            setTenant: () => undefined,
                        }}
                    >
                        <NewResourceContextProvider>
                            <ElectionEventContextProvider>
                                <ElectionContextProvider>
                                    <ContestContextProvider>
                                        <CandidateContextProvider>
                                            <ElectionEventTallyContextProvider>
                                                <PublishContextProvider>
                                                    <ApolloContext.Provider
                                                        value={{
                                                            apolloClient: client,
                                                            role: "admin-preview",
                                                        }}
                                                    >
                                                        <ApolloProvider client={client}>
                                                            <DatabaseProvider>
                                                                <WidgetsContextProvider>
                                                                    <ResultsDatabase
                                                                        database={database}
                                                                    >
                                                                        <OpenTally
                                                                            tallyId={tallyId}
                                                                        />
                                                                        <StyledAppAtom>
                                                                            <RouterProvider
                                                                                router={router}
                                                                            />
                                                                        </StyledAppAtom>
                                                                    </ResultsDatabase>
                                                                </WidgetsContextProvider>
                                                            </DatabaseProvider>
                                                        </ApolloProvider>
                                                    </ApolloContext.Provider>
                                                </PublishContextProvider>
                                            </ElectionEventTallyContextProvider>
                                        </CandidateContextProvider>
                                    </ContestContextProvider>
                                </ElectionContextProvider>
                            </ElectionEventContextProvider>
                        </NewResourceContextProvider>
                    </TenantContext.Provider>
                </AuthContext.Provider>
            </ThemeProvider>
        </SettingsContext.Provider>
    )
}
