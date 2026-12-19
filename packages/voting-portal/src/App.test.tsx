// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, render} from "@testing-library/react"
import {ThemeProvider} from "@mui/material/styles"
import {createMemoryRouter, RouterProvider} from "react-router-dom"
import theme from "../../ui-essentials/src/services/theme"
import {store} from "./store/store"
import {AuthContext} from "./providers/AuthContextProvider"
import App from "./App"

jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("@sequentech/ui-core"),
    sortElectionList: (elections: unknown[]) => elections,
}))
jest.mock("@sequentech/ui-essentials", () => ({
    Footer: () => null,
    Header: ({languagesList}: {languagesList: string[]}) => (
        <output aria-label="Languages">{languagesList.join(",")}</output>
    ),
    PageBanner: ({children}: any) => <main>{children}</main>,
}))
jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "logo")
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "logo")
jest.mock("keycloak-js", () => ({__esModule: true, default: jest.fn()}))
jest.mock("./providers/AuthContextProvider", () => ({
    ...jest.requireActual("./providers/AuthContextProvider"),
    AuthContext: require("react").createContext({
        isAuthenticated: true,
        getExpiry: () => undefined,
    }),
}))
jest.mock("./providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({globalSettings: {DISABLE_AUTH: false}}),
}))
jest.mock("./providers/ApolloContextProvider", () => ({
    ApolloWrapper: ({children}: any) => <>{children}</>,
}))
jest.mock("./components/WaterMark/Watermark", () => ({__esModule: true, default: () => null}))
jest.mock("./components/ScreenAudioInstructions/ScreenAudioInstructions", () => ({
    ScreenAudioInstructions: () => null,
}))
jest.mock("./components/BallotSelectionAdapter", () => ({
    BallotSelectionAdapter: ({children}: React.PropsWithChildren) => <>{children}</>,
}))
jest.mock("./hooks/useElectionClassName", () => ({useElectionClassName: () => []}))
jest.mock("./services/ElectionEventConfig", () => ({
    createElectionEventConfigLoader: () => mockLoadConfig,
}))
jest.mock("./store/hooks", () => ({
    useAppSelector: (selector: any) => selector(mockState),
    useAppDispatch: () => mockDispatch,
}))
const mockLoadConfig = jest.fn()
const mockDispatch = jest.fn()
let mockState: any
const eventCss = "color: rgb(1, 2, 3);"
const ballotCss = "color: rgb(4, 5, 6);"

beforeEach(() => {
    jest.spyOn(window, "scrollTo").mockImplementation(() => {})
})

afterEach(() => {
    jest.restoreAllMocks()
})

const cases = [
    {
        name: "before any ballot loads",
        loaded: "none",
        presentation: {css: ballotCss},
        expected: "rgb(1, 2, 3)",
    },
    {
        name: "when another election loads first",
        loaded: "other",
        presentation: {css: ballotCss},
        expected: "rgb(1, 2, 3)",
    },
    {
        name: "with the first ballot's frozen presentation",
        loaded: "first",
        presentation: {css: ballotCss},
        expected: "rgb(4, 5, 6)",
    },
    {
        name: "with explicitly empty frozen CSS",
        loaded: "first",
        presentation: {css: ""},
        expected: null,
    },
    {
        name: "with no CSS in the frozen presentation",
        loaded: "first",
        presentation: {},
        expected: null,
    },
]

describe.each(["election-chooser", "support-materials"])("event styling on %s", (route) => {
    test.each(cases)(
        "applies the appropriate presentation $name",
        async ({loaded, presentation, expected}) => {
            const first = {id: "first", presentation: {}}
            const other = {id: "other", presentation: {}}
            const style = (id: string) => ({
                id,
                election_id: id,
                ballot_eml: {election_event_presentation: presentation},
            })
            mockState = {
                ...store.getState(),
                elections: {first, other},
                electionEvent: {event: {id: "event", presentation: {css: eventCss}}},
                ballotStyles: loaded === "none" ? {} : {[loaded]: style(loaded)},
            }
            const router = createMemoryRouter(
                [
                    {
                        path: "/tenant/:tenantId/event/:eventId",
                        element: <App />,
                        children: [{path: route, element: <div>Route content</div>}],
                    },
                ],
                {initialEntries: [`/tenant/tenant/event/event/${route}`]}
            )
            const view = render(
                <ThemeProvider theme={theme}>
                    <RouterProvider router={router} />
                </ThemeProvider>
            )
            try {
                await view.findByText("Route content")
                const color = getComputedStyle(
                    view.container.querySelector(".voting-portal-wrapper")!
                ).color
                if (expected) {
                    expect(color).toBe(expected)
                } else {
                    expect(color).not.toBe("rgb(1, 2, 3)")
                    expect(color).not.toBe("rgb(4, 5, 6)")
                }
            } finally {
                view.unmount()
                router.dispose()
            }
        }
    )
})

it("keeps public languages after sign-in only for the matching tenant and event", async () => {
    // The session reset leaves an empty store. No eligible publication will fill it.
    mockState = store.getState()
    mockLoadConfig.mockResolvedValue({
        tenant_id: "tenant",
        election_event_id: "event",
        election_event_presentation: {
            language_conf: {enabled_language_codes: ["en", "tl"]},
        },
    })
    function SignIn() {
        const defaults = React.useContext(AuthContext)
        const [isAuthenticated, signIn] = React.useState(false)
        const setTenantEvent = React.useCallback(() => signIn(true), [])
        return (
            <AuthContext.Provider value={{...defaults, isAuthenticated, setTenantEvent}}>
                <App />
            </AuthContext.Provider>
        )
    }
    const router = createMemoryRouter(
        [{path: "/tenant/:tenantId/event/:eventId", element: <SignIn />}],
        {initialEntries: ["/tenant/tenant/event/event"]}
    )
    const view = render(
        <ThemeProvider theme={theme}>
            <RouterProvider router={router} />
        </ThemeProvider>
    )
    try {
        await view.findByText("en,tl")
        for (const path of ["/tenant/other/event/event", "/tenant/tenant/event/other"]) {
            await act(async () => {
                await router.navigate(path)
            })
            expect(view.getByLabelText("Languages")).toHaveTextContent(/^en$/)
        }
        expect(mockLoadConfig).toHaveBeenCalledTimes(1)
    } finally {
        view.unmount()
        router.dispose()
    }
})
