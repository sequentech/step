// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen, waitFor} from "@testing-library/react"
import userEvent from "@testing-library/user-event"
import {ThemeProvider} from "@mui/material/styles"
import {
    ELanguageDetectionPolicy,
    EPlatformBrandingPolicy,
    EPublicBallotLookupPolicy,
    i18n,
    IElectionEventPresentation,
} from "@sequentech/ui-core"
import {routerlessTheme} from "@sequentech/ui-essentials"
import "./services/publicBallotLocatorI18n"
import PublicBallotLocatorApp from "./PublicBallotLocatorApp"

jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("@sequentech/ui-core"),
    ...jest.requireActual("../../ui-core/src/types/LanguageConf"),
    ...jest.requireActual("../../ui-core/src/services/translationScopes"),
    ...jest.requireActual("../../ui-core/src/utils/cookies"),
    ...jest.requireActual("../../ui-core/src/services/i18n"),
    i18n: jest.requireActual("../../ui-core/src/services/i18n").default,
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Footer: jest.requireActual("../../ui-essentials/src/components/Footer/Footer").default,
        Header: jest.requireActual("../../ui-essentials/src/components/Header/Header").default,
        PageBanner: jest.requireActual("../../ui-essentials/src/components/PageBanner/PageBanner")
            .default,
        PageLimit: jest.requireActual("../../ui-essentials/src/components/PageLimit/PageLimit")
            .default,
        PresentationStyles: jest.requireActual(
            "../../ui-essentials/src/components/PresentationStyles/PresentationStyles"
        ).default,
        routerlessTheme: jest.requireActual("../../ui-essentials/src/services/theme").default,
    }),
    {virtual: true}
)
jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "platform.svg", {
    virtual: true,
})
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "blank.svg", {virtual: true})
jest.mock("./providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {
            APP_VERSION: "1.2.3",
            APP_HASH: "abcdef",
            HASURA_URL: "http://hasura.example/v1/graphql",
            PUBLIC_BUCKET_URL: "http://bucket.example/public/",
        },
    }),
}))

const BALLOT_ID = "0123456789abcdef".repeat(4)
const CONFIG_URL =
    "http://bucket.example/public/tenant-tenant-1/event-event-1/election_event_config.json"
const PRESENTATION: Partial<IElectionEventPresentation> = {
    public_ballot_lookup_policy: EPublicBallotLookupPolicy.ENABLED,
    css: "color: rgb(1, 2, 3);",
    i18n: {
        en: {"name": "Board election", "votingPortal:publicBallotLocator.check": "Look it up"},
        es: {name: "Elección de la junta"},
    },
    language_conf: {enabled_language_codes: ["en", "es"], default_language_code: "en"},
}

const fetchMock = jest.fn()
const originalFetch = global.fetch

const reply = (body: unknown) => ({ok: true, status: 200, json: () => Promise.resolve(body)})

const serve = (presentation: Partial<IElectionEventPresentation>) =>
    fetchMock.mockImplementation(async (url: string) =>
        reply(
            url === CONFIG_URL
                ? {election_event_presentation: presentation}
                : {data: {public_locate_ballot: {status: "found"}}}
        )
    )

const renderApp = () => {
    window.history.replaceState(null, "", `/public-ballot-locator#${BALLOT_ID}`)
    return render(
        <ThemeProvider theme={routerlessTheme}>
            <PublicBallotLocatorApp tenantId="tenant-1" eventId="event-1" electionId="election-1" />
        </ThemeProvider>
    )
}

const FOUND_IN_ENGLISH = `Your ballot is recorded in the ballot box. Ballot ID: ${BALLOT_ID}`

beforeEach(async () => {
    fetchMock.mockReset()
    global.fetch = fetchMock
    jest.spyOn(console, "log").mockImplementation(() => {})
    jest.spyOn(console, "error").mockImplementation(() => {})
    await i18n.changeLanguage("en")
})

afterEach(() => {
    jest.restoreAllMocks()
    document.cookie = "USER_LANGUAGE=; Path=/; Max-Age=0"
})

afterAll(() => {
    global.fetch = originalFetch
})

describe("PublicBallotLocatorApp", () => {
    it("checks the ballot of the link with the event's branding and texts", async () => {
        serve(PRESENTATION)
        const {container} = renderApp()

        expect(await screen.findByText(FOUND_IN_ENGLISH)).toBeInTheDocument()
        expect(fetchMock).toHaveBeenCalledTimes(2)
        expect(screen.getByText("Board election")).toBeInTheDocument()
        expect(screen.getByRole("button", {name: "Look it up"})).toBeInTheDocument()
        expect(screen.getByRole("link", {name: "Skip to main content"})).toBeInTheDocument()
        expect(container.querySelector(".voting-portal-wrapper")).toHaveStyle({
            color: "rgb(1, 2, 3)",
        })
        expect(screen.getByRole("link", {name: "Sequent Tech Inc"})).toHaveAttribute(
            "href",
            "//sequentech.io"
        )
        expect(container.querySelector(".profile-menu, .logout-button")).toBeNull()
    })

    it("has a text for everything it shows", async () => {
        serve(PRESENTATION)
        renderApp()
        await screen.findByText(FOUND_IN_ENGLISH)

        const missing = jest
            .mocked(console.log)
            .mock.calls.filter(([message]) => String(message).includes("missingKey"))
        expect(missing).toEqual([])
    })

    it("stays neutral until the event is known", async () => {
        fetchMock.mockReturnValue(new Promise(() => {}))
        const {container} = renderApp()

        expect(container.querySelector(".neutral-loader")).not.toBeNull()
        expect(screen.queryByRole("banner")).toBeNull()
        expect(screen.queryByRole("contentinfo")).toBeNull()
    })

    it("leaves out the platform's footer when the event hides the platform's branding", async () => {
        serve({...PRESENTATION, platform_branding_policy: EPlatformBrandingPolicy.HIDE})
        renderApp()

        expect(await screen.findByRole("banner")).toBeInTheDocument()
        expect(screen.queryByRole("contentinfo")).toBeNull()
    })

    it("loads the event again on request", async () => {
        const user = userEvent.setup()
        fetchMock.mockRejectedValue(new TypeError("offline"))
        renderApp()

        const retry = await screen.findByRole("button", {name: "Try again"})
        expect(fetchMock).toHaveBeenCalledTimes(1)
        expect(screen.queryByRole("contentinfo")).toBeNull()

        serve(PRESENTATION)
        await user.click(retry)

        expect(await screen.findByText(FOUND_IN_ENGLISH)).toBeInTheDocument()
    })

    it("opens in the language that the event forces", async () => {
        serve({
            ...PRESENTATION,
            language_conf: {
                ...PRESENTATION.language_conf,
                default_language_code: "es",
                language_detection_policy: ELanguageDetectionPolicy.FORCE_DEFAULT,
            },
        })
        renderApp()

        expect(await screen.findByText("Elección de la junta")).toBeInTheDocument()
        expect(document.documentElement).toHaveAttribute("lang", "es")
    })

    it("offers the event's languages and remembers the chosen one", async () => {
        const user = userEvent.setup()
        serve(PRESENTATION)
        renderApp()
        await screen.findByText(FOUND_IN_ENGLISH)

        await user.click(screen.getByTestId("lang-button-test"))
        const options = screen.getAllByRole("menuitem")
        expect(options.map((option) => option.textContent)).toEqual(["English", "Español"])
        await user.click(options[1])

        expect(await screen.findByText("Elección de la junta")).toBeInTheDocument()
        await waitFor(() => expect(document.cookie).toContain("USER_LANGUAGE=es"))
    })
})
