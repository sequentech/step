/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render} from "@testing-library/react"
import {SettingsContext, displayedAppVersion} from "@/providers/SettingsContextProvider"
import settingsFile from "../../public/global-settings.json"

const headerProps: any[] = []
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Header: (props: any) => {
            headerProps.push(props)
            return null
        },
        adminTheme: {palette: {lightBackground: "#fff"}},
    }),
    {virtual: true}
)
jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "logo", {virtual: true})
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "blank", {virtual: true})
jest.mock("react-admin", () => ({
    AppBar: ({children}: any) => <div>{children}</div>,
    useGetOne: () => ({data: undefined}),
}))
jest.mock("react-router-dom", () => ({useMatch: () => null}))
jest.mock("@/resources/ElectionEvent/Signatures/WaitingForMySignature", () => ({
    WaitingForMySignature: () => null,
}))
jest.mock("@sequentech/ui-core", () => ({
    getValueFromCookie: () => undefined,
    setCookie: () => {},
    USER_LANGUAGE_COOKIE_NAME: "lang",
}))
jest.mock("@/providers/TenantContextProvider", () => ({
    TenantContext: require("react").createContext({
        tenantId: "t",
        tenant: undefined,
        setTenant: () => {},
    }),
}))
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthenticated: false}),
}))

import {CustomAppBar} from "./CustomAppBar"

describe("installed release in the signed-in header", () => {
    it.each([
        [
            {APP_VERSION: "v11.0.0", APP_RELEASE: "v11.0.0-rc.33", APP_HASH: "abc1234"},
            "v11.0.0-rc.33",
        ],
        [
            {APP_VERSION: "v11.0.0", APP_RELEASE: "v11.0.0-rc.34", APP_HASH: "def5678"},
            "v11.0.0-rc.34",
        ],
        [{APP_VERSION: "v11.0.0", APP_RELEASE: "", APP_HASH: "dev"}, "v11.0.0"],
        [{APP_VERSION: "v11.0.0", APP_HASH: "dev"}, "v11.0.0"],
    ])("%p shows %p and keeps the hash separate", (globalSettings, shown) => {
        headerProps.length = 0
        render(
            <SettingsContext.Provider value={{loaded: true, globalSettings: globalSettings as any}}>
                <CustomAppBar />
            </SettingsContext.Provider>
        )
        const last = headerProps[headerProps.length - 1]
        expect(last.appVersion).toEqual({main: shown})
        expect(last.appHash).toEqual({main: globalSettings.APP_HASH})
        expect(displayedAppVersion(globalSettings)).toBe(shown)
    })
    it("ships APP_RELEASE in global-settings.json so the image entrypoint can fill it", () => {
        expect(settingsFile).toHaveProperty("APP_RELEASE", "")
    })
})
