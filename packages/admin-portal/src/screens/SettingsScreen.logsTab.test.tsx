/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The Logs tab stays mounted while the settings screen re-renders (a token
// refresh renews the auth context), so an open Add filter menu, the filters
// and the loaded page survive it.
import React from "react"
import {render, screen} from "@testing-library/react"

const mockLogsMounts = jest.fn()

jest.mock("react-admin", () => ({Resource: () => null, useSidebarState: () => [true]}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["t1"]}))
jest.mock("@/providers/AuthContextProvider", () => {
    const React = require("react")
    return {AuthContext: React.createContext({isAuthorized: () => false})}
})
jest.mock("@/resources/Settings/SettingsLogs", () => {
    const React = require("react")
    return {
        SettingsLogs: () => {
            React.useEffect(() => mockLogsMounts(), [])
            return React.createElement("div", null, "tenant log")
        },
    }
})
jest.mock("@/components/HeaderTitle", () => ({HeaderTitle: () => null}))
for (const module of [
    "@/resources/Settings/SettingsLanguages",
    "@/resources/Settings/SettingsMessaging",
    "@/resources/Settings/SettingsVotingChannel",
    "@/resources/Settings/SettingsElectionsTypes",
    "@/resources/Settings/SettingsElectionsTypesCreate",
    "@/resources/Settings/SettingsTrustees",
    "@/resources/Settings/SettingsLookAndFeel",
    "@/resources/Settings/SettingsIntegrations",
    "@/resources/Settings/SettingsCountries",
    "@/resources/Settings/SettingsBackupRestore",
    "@/resources/Settings/SettingsConfigurationPackage",
    "@/resources/Settings/SettingsPreviews",
    "@/plugins/PluginSettings",
    "@/components/styles/ResourceListStyles",
]) {
    jest.doMock(module, () => new Proxy({}, {get: () => () => null}))
}
jest.mock("@/resources/Settings/SettingsLocalization", () => () => null)
jest.mock("@/resources/Settings/TenantResetCard", () => ({
    CONFIGURATION_PACKAGE_TAB_ID: "configuration-package",
}))

import {AuthContext} from "@/providers/AuthContextProvider"
import {IPermissions} from "@/types/keycloak"
// Resolve after the scoped tab mocks above.
const {SettingsScreen} = require("./SettingsScreen") as typeof import("./SettingsScreen")

// An auditor: Settings shows only the Logs tab.
const AUDITOR = [IPermissions.SETTINGS_MENU, IPermissions.TENANT_LOGS_READ] as string[]

// The provider hands out a new value on each of its renders.
type IAuth = React.ContextType<typeof AuthContext>
const auth = () =>
    ({
        isAuthorized: (_super: boolean, _tenant: string, permission: string) =>
            AUDITOR.includes(permission),
    }) as unknown as IAuth

const screenWith = (value: IAuth) => (
    <AuthContext.Provider value={value}>
        <SettingsScreen />
    </AuthContext.Provider>
)

it("keeps the Logs tab mounted when the auth context renews", () => {
    const {rerender} = render(screenWith(auth()))
    expect(screen.getByText("tenant log")).toBeTruthy()
    rerender(screenWith(auth()))
    rerender(screenWith(auth()))
    expect(screen.getByText("tenant log")).toBeTruthy()
    expect(mockLogsMounts).toHaveBeenCalledTimes(1)
})
