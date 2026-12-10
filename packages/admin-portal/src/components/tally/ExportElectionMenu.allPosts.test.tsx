/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// TOR 6.6.3: the event's Results menu generates the ballot images and the
// VVPAT of All Posts; each Post's menu, those of its Post.
import React from "react"
import "@testing-library/jest-dom"
import {fireEvent, render, screen} from "@testing-library/react"
import {
    ApolloClient,
    ApolloLink,
    ApolloProvider,
    InMemoryCache,
    NormalizedCacheObject,
    Observable,
} from "@apollo/client"
import {ETallyType} from "@/types/ceremonies"
import {ExportElectionMenu} from "./ExportElectionMenu"

jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        theme: {palette: {primary: {dark: "#000"}, white: "#fff"}},
        Dialog: () => null,
    }),
    {virtual: true}
)
jest.mock("@sequentech/ui-core", () => ({
    ...require("../../../../ui-core/src/types/CoreTypes"),
    downloadUrl: jest.fn(() => Promise.resolve()),
    isString: (value: unknown) => typeof value === "string",
}))
jest.mock("react-admin", () => ({useNotify: () => jest.fn()}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@/resources/User/DownloadDocument", () => ({DownloadDocument: () => null}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthorized: () => false}),
}))
jest.mock("@/hooks/useSignedAction", () => ({
    useOptionalSigningRequest: () => ({open: jest.fn(), close: jest.fn()}),
}))
jest.mock("@/resources/ElectionEvent/Signatures/useSigningSettings", () => ({
    useScopeNames: () => ({postName: (id: string) => id, countryName: (id: string) => id}),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_POLL_INTERVAL_MS: 0, ACTIVATE_MIRU_EXPORT: true},
    }),
}))
jest.mock("@/providers/WidgetsContextProvider", () => ({useWidgetStore: () => []}))
jest.mock("@/providers/ElectionEventTallyProvider", () => ({
    useElectionEventTallyStore: () => ({}),
}))
jest.mock("react-router-dom", () => ({useNavigate: () => jest.fn()}))
jest.mock("@/components/StyledAppAtom", () => ({
    StyledAppAtom: ({children}: {children: React.ReactNode}) => <>{children}</>,
}))
jest.mock("../MiruExport", () => ({MiruExport: () => null}))
jest.mock("./GenerateReport", () => ({
    GenerateReport: ({reportType, electionId}: {reportType: string; electionId: string | null}) => (
        <li data-testid="generate-report">{`${reportType}:${electionId}`}</li>
    ),
}))
jest.mock("./GeneratePdf", () => ({GeneratePDF: () => null}))
jest.mock("./GenerateResultsXlsx", () => ({GenerateResultsXlsx: () => null}))

const EVENT_ID = "2a33fce6-73bb-444b-9112-13d1d3a45fbb"

const newClient = (): ApolloClient<NormalizedCacheObject> =>
    new ApolloClient({
        cache: new InMemoryCache({addTypename: false}),
        link: new ApolloLink(
            () =>
                new Observable((observer) => {
                    observer.next({data: {}})
                    observer.complete()
                })
        ),
    })

const generated = (): string[] =>
    screen.queryAllByTestId("generate-report").map((item) => item.textContent ?? "")

const openEventMenu = (allPostsTallyType: string) => {
    render(
        <ApolloProvider client={newClient()}>
            <ExportElectionMenu
                documentsList={[
                    {documents: {json: "event.json"}, name: "Event", class_type: "event"},
                ]}
                electionEventId={EVENT_ID}
                tallySessionId="tally"
                itemName="Event"
                tenantId="tenant"
                resultsEventId="results"
                allPostsTallyType={allPostsTallyType}
            />
        </ApolloProvider>
    )
    fireEvent.click(screen.getByLabelText("export election data"))
}

describe("ballot images and VVPAT in the Results menus", () => {
    it("offers All Posts in the event's menu", () => {
        openEventMenu(ETallyType.ELECTORAL_RESULTS)
        expect(generated()).toEqual(["BALLOT_IMAGES:", "VVPAT:"])
    })

    it("offers none for an initialization report", () => {
        openEventMenu(ETallyType.INITIALIZATION_REPORT)
        expect(generated()).toEqual([])
    })

    it("offers its own Post in a Post's menu", () => {
        render(
            <ApolloProvider client={newClient()}>
                <ExportElectionMenu
                    documentsList={[
                        {
                            documents: {json: "post.json", html: "post.html"},
                            name: "Post",
                            class_type: "election",
                        },
                    ]}
                    electionEventId={EVENT_ID}
                    tallySessionId="tally"
                    itemName="Post"
                    tallyType={ETallyType.ELECTORAL_RESULTS}
                    electionId="post"
                />
            </ApolloProvider>
        )
        fireEvent.click(screen.getByLabelText("export election data"))
        expect(generated()).toEqual(["BALLOT_IMAGES:post", "VVPAT:post"])
    })
})
