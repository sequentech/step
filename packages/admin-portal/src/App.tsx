// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {
    Admin,
    CustomRoutes,
    DataProvider,
    GetListParams,
    GetListResult,
    Resource,
} from "react-admin"
import React, {useContext, useEffect, useState} from "react"
import {ElectionEventBaseTabs} from "./resources/ElectionEvent/ElectionEventBaseTabs"

import {CreateAreaContest} from "./resources/AreaContest/CreateAreaContest"
import {CreateCandidate} from "./resources/Candidate/CreateCandidate"
import {CreateContest} from "./resources/Contest/CreateContest"
import {CreateDocument} from "./resources/Document/CreateDocument"
import {ElectionEventList} from "./resources/ElectionEvent/ElectionEventList"
import {ListArea} from "./resources/Area/ListArea"
import {ListAreaContest} from "./resources/AreaContest/ListAreaContest"
import {ListBallotStyle} from "./resources/BallotStyle/ListBallotStyle"
import {ListCandidate} from "./resources/Candidate/ListCandidate"
import {ListContest} from "./resources/Contest/ListContest"
import {ListDocument} from "./resources/Document/ListDocument"
import {ListElection} from "./resources/Election/ListElection"
import {ListTenant} from "./resources/Tenant/ListTenant"
import {Messages} from "./screens/Messages"
import {Navigate, Route} from "react-router-dom"
import {ShowDocument} from "./resources/Document/ShowDocument"
import {UserAndRoles} from "./screens/UserAndRoles"
import {IntrospectionSchema} from "graphql"
import buildHasuraProvider from "ra-data-hasura"
import {customBuildQuery} from "./queries/customBuildQuery"
import {fullAdminTheme} from "./services/AdminTheme"
import {SettingsScreen} from "./screens/SettingsScreen"
import {ElectoralLogConsole} from "./screens/ElectoralLogConsole"
import {TaskQueues} from "./screens/TaskQueues"
import {ListUsers} from "./resources/User/ListUsers"
import {CustomLayout} from "./components/CustomLayout"
import {PluginRoute} from "./plugins/PluginRoutes"
import {EditAreaContest} from "./resources/AreaContest/EditAreaContest"
import {EditTenant} from "./resources/Tenant/EditTenant"
import {CreateTenant} from "./resources/Tenant/CreateTenant"
import {CreateElection} from "./resources/Election/CreateElection"
import {ElectionBaseTabs} from "./resources/ElectionEvent/ElectionBaseTabs"
import {CandidateBaseTabs} from "./resources/Candidate/CandidateBaseTabs"
import {ContestBaseTabs} from "./resources/Contest/ContestBaseTabs"
import {SettingsElectionsTypesCreate} from "./resources/Settings/SettingsElectionsTypesCreate"
import {adminI18nProvider} from "./services/AdminTranslation"
import {useTranslation} from "react-i18next"
import {ApolloContext} from "./providers/ApolloContextProvider"
import {StyledAppAtom} from "@/components/StyledAppAtom"
import ListScheduledEvents from "./resources/ScheduledEvents/ListScheduledEvent"
import Notifications from "./resources/Notifications/Notifications"
import {TemplateEdit} from "./resources/Template/TemplateEdit"
import {TemplateList} from "./resources/Template/TemplateList"
import {TemplateCreate} from "./resources/Template/TemplateCreate"
import ListReports from "./resources/Reports/ListReports"
import {SelectTenant} from "./screens/SelectTenant"
import {AuthContext} from "./providers/AuthContextProvider"
import {fetchHeldRolesSchema} from "./services/heldRolesSchema"
import {getSchemaRoles} from "./services/Permissions"
import {customSortData} from "./lib/helpers"
import {UpsertArea} from "./resources/Area/UpsertArea"
import {TrusteeDashboard} from "./screens/TrusteeDashboard"
import {rethrowTrustedWriteError} from "./services/trustedWriteError"

interface AppProps {}

// This function builds and wraps your Hasura data provider.
export const buildWrappedHasuraProvider = async (
    apolloClient: any,
    schema?: IntrospectionSchema
): Promise<DataProvider> => {
    const options = {
        client: apolloClient,
        buildQuery: customBuildQuery,
        ...(schema && {introspection: {schema}}),
    }
    const buildGqlQueryOverrides = {}
    const dataProviderHasura: DataProvider = await buildHasuraProvider(
        options,
        buildGqlQueryOverrides
    )

    // Override the getList method to apply custom sort logic.
    const wrappedDataProvider: DataProvider = {
        ...dataProviderHasura,
        create: (resource, params) =>
            dataProviderHasura.create(resource, params).catch(rethrowTrustedWriteError),
        update: (resource, params) =>
            dataProviderHasura.update(resource, params).catch(rethrowTrustedWriteError),
        updateMany: (resource, params) =>
            dataProviderHasura.updateMany(resource, params).catch(rethrowTrustedWriteError),
        getList: (resource: string, params: GetListParams): Promise<GetListResult> =>
            dataProviderHasura.getList(resource, params).then((response: GetListResult) => {
                // Create a new sort object ensuring proper literal types for order.
                let sortedData = response.data

                // params.sort is undefined for non well defined list column fields (ex: FunctionFields )
                if (params.sort) {
                    const sort: {field: string; order: "ASC" | "DESC"} = {
                        field: params.sort.field,
                        order: params.sort.order === "DESC" ? "DESC" : "ASC",
                    }
                    sortedData = customSortData(response.data, sort)
                }

                return {data: sortedData, total: response.total}
            }),
    }

    return wrappedDataProvider
}

const App: React.FC<AppProps> = () => {
    const {apolloClient} = useContext(ApolloContext)
    const [dataProvider, setDataProvider] = useState<DataProvider | null>(null)
    const {i18n, t} = useTranslation()
    adminI18nProvider.changeLocale(i18n.language)
    i18n.on("languageChanged", (lng: string) => adminI18nProvider.changeLocale(lng))
    const {isAuthenticated, hasRole} = useContext(AuthContext)

    useEffect(() => {
        const buildDataProvider = async (): Promise<void> => {
            const schema = apolloClient
                ? await fetchHeldRolesSchema(apolloClient, getSchemaRoles(hasRole))
                : undefined
            const wrappedProvider = await buildWrappedHasuraProvider(apolloClient, schema)
            setDataProvider(wrappedProvider)
        }
        buildDataProvider()
    }, [])

    if (!dataProvider) return <p>{t("loadingDataProvider")}</p>

    return (
        <StyledAppAtom>
            <Admin
                dataProvider={dataProvider || undefined}
                layout={CustomLayout}
                theme={fullAdminTheme as any}
                i18nProvider={adminI18nProvider}
                // No call home: the telemetry image is cross-origin, so the
                // portal's COEP blocks it and logs an error (meta#15612).
                disableTelemetry
            >
                <CustomRoutes>
                    {/* Default route - redirect to election events */}
                    <Route
                        path="/"
                        element={<Navigate to="/sequent_backend_election_event" replace />}
                        index
                    />
                    <Route path="/tenant" element={<SelectTenant />} />
                    <Route path="/user-roles" element={<UserAndRoles />} />
                    <Route path="/trustee" element={<TrusteeDashboard />} />
                    <Route path="/messages" element={<Messages />} />
                    <Route path="/electoral-log-console" element={<ElectoralLogConsole />} />
                    <Route path="/task-queues" element={<TaskQueues />} />
                    <Route path="/settings/*" element={<SettingsScreen />} />
                    <Route path="/plugins/:id/*" element={<PluginRoute />} />
                </CustomRoutes>

                <Resource
                    name="sequent_backend_election_event"
                    list={ElectionEventList}
                    edit={ElectionEventBaseTabs}
                    show={ElectionEventBaseTabs}
                    options={{label: "Election Events", isMenuParent: true}}
                />

                <Resource
                    name="sequent_backend_election_type"
                    create={SettingsElectionsTypesCreate}
                    edit={SettingsScreen}
                    show={SettingsScreen}
                    options={{label: "Election Type", isMenuParent: true}}
                />

                <Resource
                    name="sequent_backend_election"
                    list={ListElection}
                    create={CreateElection}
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
                    list={ListContest}
                    create={CreateContest}
                    edit={ContestBaseTabs}
                    show={ContestBaseTabs}
                    options={{
                        label: "Contests",
                        menuParent: "sequent_backend_election",
                        foreignKeyFrom: "election_id",
                    }}
                />
                <Resource
                    name="sequent_backend_candidate"
                    list={ListCandidate}
                    create={CreateCandidate}
                    edit={CandidateBaseTabs}
                    show={CandidateBaseTabs}
                    options={{
                        label: "Candidates",
                        menuParent: "sequent_backend_contest",
                        foreignKeyFrom: "contest_id",
                    }}
                />
                <Resource
                    name="sequent_backend_ballot_style"
                    list={ListBallotStyle}
                    options={{label: "Ballot Styles"}}
                />
                <Resource name="sequent_backend_certificate_authority" />
                <Resource
                    name="sequent_backend_area"
                    edit={UpsertArea}
                    list={ListArea}
                    create={UpsertArea}
                    options={{label: "Area"}}
                />
                <Resource
                    name="sequent_backend_area_contest"
                    edit={EditAreaContest}
                    list={ListAreaContest}
                    create={CreateAreaContest}
                    options={{label: "Area Contest"}}
                />
                <Resource
                    name="sequent_backend_tenant"
                    edit={EditTenant}
                    list={ListTenant}
                    create={CreateTenant}
                    options={{label: "Customer"}}
                />
                <Resource
                    name="sequent_backend_document"
                    show={ShowDocument}
                    list={ListDocument}
                    create={CreateDocument}
                    options={{label: "Document"}}
                />
                <Resource
                    name="sequent_backend_notification"
                    edit={Notifications}
                    list={Notifications}
                    options={{label: "Notifications"}}
                />
                <Resource
                    name="sequent_backend_template"
                    edit={TemplateEdit}
                    list={TemplateList}
                    create={TemplateCreate}
                    options={{label: "Templates"}}
                />
                <Resource
                    name="sequent_backend_scheduled_event"
                    edit={ListScheduledEvents}
                    list={ListScheduledEvents}
                    options={{label: "Scheduled Events"}}
                />

                <Resource
                    name="sequent_backend_report"
                    list={ListReports}
                    create={ListReports}
                    edit={ListReports}
                    options={{label: "Reports"}}
                />

                <Resource
                    name="user"
                    edit={ListUsers}
                    list={ListUsers}
                    options={{label: "Users"}}
                />
            </Admin>
        </StyledAppAtom>
    )
}

export default App
