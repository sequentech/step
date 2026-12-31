// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, render, screen, waitFor} from "@testing-library/react"
import {Provider} from "react-redux"
import {ThemeProvider} from "@mui/material/styles"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import theme from "../../ui-essentials/src/services/theme"
import {AuthContext} from "./providers/AuthContextProvider"
import {clearVoterSession, store} from "./store/store"
import {setElectionEvent} from "./store/electionEvents/electionEventsSlice"
import App from "./App"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@sequentech/ui-essentials", () => ({
    Footer: () => null,
    Header: ({languagesList}: {languagesList: string[]}) => (
        <div data-testid="languages">{languagesList.join()}</div>
    ),
    PresentationStyles: jest.requireActual(
        "../../ui-essentials/src/components/PresentationStyles/PresentationStyles"
    ).default,
    PageBanner: ({children}: React.PropsWithChildren) => <main>{children}</main>,
}))
jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "logo")
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "logo")
jest.mock("keycloak-js", () => ({__esModule: true, default: jest.fn()}))
jest.mock("./providers/AuthContextProvider", () => ({
    ...jest.requireActual("./providers/AuthContextProvider"),
    AuthContext: require("react").createContext({}),
}))
jest.mock("./providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {
            DISABLE_AUTH: false,
            HASURA_URL: "http://localhost/graphql",
            PUBLIC_BUCKET_URL: "http://localhost/public/",
        },
    }),
}))
jest.mock("./components/WaterMark/Watermark", () => ({__esModule: true, default: () => null}))
jest.mock("./components/ScreenAudioInstructions/ScreenAudioInstructions", () => ({
    ScreenAudioInstructions: () => null,
}))
jest.mock("./components/BallotSelectionAdapter", () => ({
    BallotSelectionAdapter: ({children}: React.PropsWithChildren) => <>{children}</>,
}))
jest.mock("./hooks/useElectionClassName", () => ({useElectionClassName: () => []}))

const originalFetch = global.fetch
beforeEach(() => {
    jest.spyOn(window, "scrollTo").mockImplementation(() => {})
    store.dispatch(clearVoterSession())
})
afterEach(() => {
    jest.restoreAllMocks()
    global.fetch = originalFetch
})

const token = (voter: string) => `header.${btoa(JSON.stringify({sub: voter}))}.signature`

test("a voter without published ballots keeps the event's languages after the login", async () => {
    global.fetch = jest.fn().mockResolvedValue({
        ok: true,
        json: async () => ({
            id: "event",
            tenant_id: "tenant",
            election_event_id: "event",
            election_event_presentation: {
                language_conf: {default_language_code: "en", enabled_language_codes: ["en", "tl"]},
            },
        }),
    })
    const router = createMemoryRouter(
        [
            {
                path: "/tenant/:tenantId/event/:eventId",
                element: <App />,
                children: [{path: "election-chooser", element: <div>Chooser</div>}],
            },
        ],
        {initialEntries: ["/tenant/tenant/event/event/election-chooser"]}
    )
    const setTenantEvent = jest.fn()
    const tree = (keycloakAccessToken?: string) => {
        const authContext = {
            isAuthContextInitialized: true,
            isAuthenticated: Boolean(keycloakAccessToken),
            keycloakAccessToken,
            setTenantEvent,
            getExpiry: () => undefined,
        } as unknown as React.ContextType<typeof AuthContext>
        return (
            <Provider store={store}>
                <AuthContext.Provider value={authContext}>
                    <ThemeProvider theme={theme}>
                        <RouterProvider router={router} />
                    </ThemeProvider>
                </AuthContext.Provider>
            </Provider>
        )
    }
    const mounted = render(tree())
    await waitFor(() => expect(setTenantEvent).toHaveBeenCalled())

    // Each voter's session starts from an empty store.
    for (const voter of ["first-voter", "second-voter"]) {
        mounted.rerender(tree(token(voter)))
        expect(await screen.findByText("Chooser")).toBeVisible()
        await waitFor(() => expect(screen.getByTestId("languages")).toHaveTextContent("en,tl"))
        // The record of a voter without published ballots has no presentation.
        act(() => {
            store.dispatch(setElectionEvent({id: "event", presentation: null}))
        })
        expect(screen.getByTestId("languages")).toHaveTextContent("en,tl")
    }
    expect(global.fetch).toHaveBeenCalledTimes(1)
    mounted.unmount()
    router.dispose()
})
