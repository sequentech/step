/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {act, cleanup, render, screen} from "@testing-library/react"
import "@testing-library/jest-dom"
import {CoreAdminContext, testDataProvider} from "react-admin"
import {Provider, createStore} from "jotai"
import cssInputLookAndFeel from "@/atoms/css-input-look-and-feel"
import {TenantContext} from "@/providers/TenantContextProvider"
import {TENANT_STYLE_TIMEOUT_MS, TenantStyleGate} from "./TenantStyleGate"

jest.mock("react-admin", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("ra-core")
})
jest.mock("@/providers/TenantContextProvider", () => ({
    TenantContext: jest.requireActual("react").createContext({tenantId: "tenant"}),
}))
jest.mock("@sequentech/ui-core", () => ({applyConfigurationLanguagePolicy: jest.fn()}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))

const TENANT_CSS = ".styled-app-atom { color: rebeccapurple; }"

/** Mirrors StyledAppAtom: what the gate's children would be styled with. */
const AppContent: React.FC<{store: ReturnType<typeof createStore>}> = ({store}) => (
    <div>App content with css: {store.get(cssInputLookAndFeel) || "none"}</div>
)

const renderGate = (getOne: jest.Mock) => {
    const store = createStore()
    render(
        <Provider store={store}>
            <CoreAdminContext dataProvider={testDataProvider({getOne})}>
                <TenantContext.Provider value={{tenantId: "tenant"} as any}>
                    <TenantStyleGate>
                        <AppContent store={store} />
                    </TenantStyleGate>
                </TenantContext.Provider>
            </CoreAdminContext>
        </Provider>
    )
    return store
}

afterEach(() => {
    cleanup()
    jest.useRealTimers()
})

it("shows only the loader until the tenant's custom CSS is applied", async () => {
    let resolve: (value: unknown) => void = () => {}
    const getOne = jest.fn(() => new Promise((r) => (resolve = r)))
    const store = renderGate(getOne)

    expect(screen.getByRole("status")).toHaveTextContent("loadingTenantLook")
    expect(screen.queryByText(/App content/)).not.toBeInTheDocument()

    await act(async () => resolve({data: {id: "tenant", annotations: {css: TENANT_CSS}}}))

    expect(await screen.findByText(`App content with css: ${TENANT_CSS}`)).toBeInTheDocument()
    expect(store.get(cssInputLookAndFeel)).toBe(TENANT_CSS)
    expect(screen.queryByRole("status")).not.toBeInTheDocument()
})

it("shows the app right after the fetch when the tenant has no custom CSS", async () => {
    renderGate(jest.fn().mockResolvedValue({data: {id: "tenant", annotations: {}}}))
    expect(await screen.findByText("App content with css: none")).toBeInTheDocument()
})

it("falls back to the default style when the tenant config never arrives", () => {
    jest.useFakeTimers()
    renderGate(jest.fn(() => new Promise(() => {})))
    expect(screen.queryByText(/App content/)).not.toBeInTheDocument()

    act(() => {
        jest.advanceTimersByTime(TENANT_STYLE_TIMEOUT_MS)
    })

    expect(screen.getByText("App content with css: none")).toBeInTheDocument()
    expect(screen.queryByRole("status")).not.toBeInTheDocument()
})
