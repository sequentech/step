/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// meta#15617: the tally's results snapshot never carries the signed PDF of a
// held election return. The Results menu reads its signing request live:
// while waiting it opens the request with its progress, and once the
// request ran it downloads the released PDF, without running the tally again.
import React from "react"
import "@testing-library/jest-dom"
import {fireEvent, render, screen, waitFor} from "@testing-library/react"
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
import {heldReportTitle} from "@/resources/Reports/ReportSigning"
import englishTranslation from "@/translations/en"
import spanishTranslation from "@/translations/es"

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
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options
                ? `${key}(${Object.entries(options)
                      .map(([name, value]) => `${name}=${value}`)
                      .join(",")})`
                : key,
        i18n: {language: "en"},
    }),
}))
const mockDownload = jest.fn((_props: {documentId: string}) => null)
jest.mock("@/resources/User/DownloadDocument", () => ({
    DownloadDocument: (props: {documentId: string}) => mockDownload(props),
}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        isAuthorized: (_self: boolean, _tenant: string, permission: string) =>
            permission === require("@/types/keycloak").IPermissions.SIGN_GENERATE_ELECTION_RETURNS,
    }),
}))
const mockOpenRequest = jest.fn()
jest.mock("@/hooks/useSignedAction", () => ({
    useOptionalSigningRequest: () => ({open: mockOpenRequest, close: jest.fn()}),
}))
jest.mock("@/resources/ElectionEvent/Signatures/useSigningSettings", () => ({
    useScopeNames: () => ({
        postName: (id: string) => (id === "post" ? "BANGKOK PCG" : id),
        countryName: (id: string) => (id === "country" ? "BANGKOK PE" : id),
    }),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_POLL_INTERVAL_MS: 0, ACTIVATE_MIRU_EXPORT: false},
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
jest.mock("./GenerateReport", () => ({GenerateReport: () => null}))
jest.mock("./GeneratePdf", () => ({GeneratePDF: () => null}))
jest.mock("./GenerateResultsXlsx", () => ({GenerateResultsXlsx: () => null}))

const EVENT_ID = "2a33fce6-73bb-444b-9112-13d1d3a45fbb"

type Held = Record<string, unknown>
let held: Held[]

const waiting = (signatures: number): Held => ({
    request_id: "held-post",
    code: "ER-1",
    report_type: "ELECTORAL_RESULTS",
    election_id: "post",
    area_id: null,
    report_id: null,
    results_event_id: "results",
    tally_session_id: "tally",
    results_document_id: "post-results.json",
    status: signatures >= 3 ? "completed" : "waiting",
    signatures,
    required: 3,
    released_document_id: null,
    released_name: null,
    released_at: null,
})

const released: Held = {
    ...waiting(3),
    status: "executed",
    released_document_id: "signed-pdf",
    released_name: "report.pdf",
    released_at: "2026-12-03T10:00:00Z",
}

const newClient = (): ApolloClient<NormalizedCacheObject> =>
    new ApolloClient({
        cache: new InMemoryCache({addTypename: false}),
        link: new ApolloLink(
            (operation) =>
                new Observable((observer) => {
                    if (operation.operationName === "GetHeldReportRequests") {
                        observer.next({data: {signingHeldReportRequests: {requests: held}}})
                    } else {
                        observer.next({data: {}})
                    }
                    observer.complete()
                })
        ),
    })

// The snapshot's row of a held return: its results, never a rendering.
const snapshotDocuments = [
    {
        documents: {json: "post-results.json"},
        name: "BANGKOK PCG",
        class_type: "election",
    },
]

const openMenu = () => {
    render(
        <ApolloProvider client={newClient()}>
            <ExportElectionMenu
                documentsList={snapshotDocuments as never}
                electionEventId={EVENT_ID}
                tallySessionId="tally"
                itemName="BANGKOK PCG"
                tallyType={ETallyType.ELECTORAL_RESULTS}
                electionId="post"
                resultsEventId="results"
            />
        </ApolloProvider>
    )
    fireEvent.click(screen.getByLabelText("export election data"))
}

beforeEach(() => {
    mockDownload.mockClear()
    mockOpenRequest.mockClear()
})

describe("held election returns in the Results menu", () => {
    it("links the waiting request with its progress instead of a dead line", async () => {
        held = [waiting(2)]
        openMenu()
        const item = await screen.findByRole("menuitem", {
            name: /signing\.results\.awaitingProgress\(item=signing\.results\.reportTitle\.post.*signatures=2,required=3\)/,
        })
        expect(item).not.toHaveAttribute("aria-disabled", "true")
        expect(screen.queryByText(/signing\.results\.awaiting\(/)).toBeNull()
        fireEvent.click(item)
        expect(mockOpenRequest).toHaveBeenCalledWith("held-post", {eventId: EVENT_ID})
    })

    it("offers the released PDF once 3/3 signed, without running the tally again", async () => {
        // The same snapshot (its pdf still null): the release is read live.
        held = [released]
        openMenu()
        const item = await screen.findByRole("menuitem", {
            name: /signing\.results\.downloadSignedItem/,
        })
        expect(screen.queryByText(/awaiting/)).toBeNull()
        fireEvent.click(item)
        await waitFor(() =>
            expect(mockDownload).toHaveBeenCalledWith(
                expect.objectContaining({documentId: "signed-pdf"})
            )
        )
        expect(mockOpenRequest).not.toHaveBeenCalled()
    })

    it("keeps the greyed line when no request can be read", async () => {
        held = []
        openMenu()
        await waitFor(() =>
            expect(
                screen.getByText("signing.results.awaiting(item=BANGKOK PCG)")
            ).toBeInTheDocument()
        )
    })
})

describe("held report names", () => {
    const translator =
        (translation: {translations: unknown}) =>
        (key: string, options?: Record<string, unknown>): string => {
            const found = key
                .split(".")
                .reduce<unknown>(
                    (node, part) =>
                        node && typeof node === "object"
                            ? (node as Record<string, unknown>)[part]
                            : undefined,
                    translation.translations
                )
            if (typeof found !== "string") return key
            return found.replace(/{{(\w+)}}/g, (_, name) => String(options?.[name] ?? ""))
        }

    it.each([
        [
            englishTranslation,
            "Election Results (Election Return) – BANGKOK PCG",
            "Election Results – Area BANGKOK PE",
            "Election Results (Election Return) – BANGKOK PCG: awaiting signatures (2/3)",
        ],
        [
            spanishTranslation,
            "Resultados electorales (Acta electoral) – BANGKOK PCG",
            "Resultados electorales – Área BANGKOK PE",
            "Resultados electorales (Acta electoral) – BANGKOK PCG: esperando firmas (2/3)",
        ],
    ])("names the Post's and the country's return", (translation, post, area, progress) => {
        const t = translator(translation)
        expect(heldReportTitle(t, "ELECTORAL_RESULTS", "BANGKOK PCG", null)).toBe(post)
        expect(heldReportTitle(t, "ELECTORAL_RESULTS", "BANGKOK PCG", "BANGKOK PE")).toBe(area)
        expect(
            t("signing.results.awaitingProgress", {item: post, signatures: 2, required: 3})
        ).toBe(progress)
    })
})
