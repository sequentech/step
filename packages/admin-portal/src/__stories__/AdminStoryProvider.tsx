// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React, {useContext, useState, type PropsWithChildren} from "react"
import {
    ApolloClient,
    ApolloLink,
    ApolloProvider,
    InMemoryCache,
    Observable,
    type FetchResult,
    type Operation,
} from "@apollo/client"
import {CssBaseline} from "@mui/material"
import {AdminContext, memoryStore, testDataProvider, type DataProvider} from "react-admin"
import {fullAdminTheme} from "@/services/AdminTheme"
import {adminI18nProvider} from "@/services/AdminTranslation"
import {AuthContext} from "@/providers/AuthContextProvider"
import {SettingsContext} from "@/providers/SettingsContextProvider"
import {TenantContext} from "@/providers/TenantContextProvider"

export const TENANT_ID = "11111111-1111-4111-8111-111111111111"
export const EVENT_ID = "22222222-2222-4222-8222-222222222222"

/** What the server answers to each GraphQL operation, by name. */
export type TStoryOperations = Record<string, (operation: Operation) => FetchResult["data"]>

const createStoryClient = (operations: TStoryOperations) =>
    new ApolloClient({
        cache: new InMemoryCache({addTypename: false}),
        link: new ApolloLink(
            (operation) =>
                new Observable((observer) => {
                    const answer = operations[operation.operationName]
                    if (!answer) {
                        observer.error(new Error(`Unexpected operation ${operation.operationName}`))
                        return
                    }
                    observer.next({data: answer(operation)})
                    observer.complete()
                })
        ),
    })

interface AdminStoryProviderProps {
    dataProvider?: Partial<DataProvider>
    operations?: TStoryOperations
}

/** The parts of the Admin Portal that its screens need, for a user who may do everything. */
export const AdminStoryProvider: React.FC<PropsWithChildren<AdminStoryProviderProps>> = ({
    dataProvider = {},
    operations = {},
    children,
}) => {
    const auth = useContext(AuthContext)
    const settings = useContext(SettingsContext)
    const [client] = useState(() => createStoryClient(operations))
    const [store] = useState(() => memoryStore())

    return (
        <AdminContext
            dataProvider={testDataProvider(dataProvider)}
            store={store}
            theme={fullAdminTheme}
            i18nProvider={adminI18nProvider}
        >
            {/* As the portal's layout does */}
            <CssBaseline />
            <ApolloProvider client={client}>
                <SettingsContext.Provider value={settings}>
                    <TenantContext.Provider
                        value={{
                            tenantId: TENANT_ID,
                            setTenantId: () => undefined,
                            setTenant: () => undefined,
                        }}
                    >
                        <AuthContext.Provider
                            value={{
                                ...auth,
                                hasRole: () => true,
                                isAuthorized: () => true,
                                isGoldUser: () => true,
                            }}
                        >
                            {children}
                        </AuthContext.Provider>
                    </TenantContext.Provider>
                </SettingsContext.Provider>
            </ApolloProvider>
        </AdminContext>
    )
}
