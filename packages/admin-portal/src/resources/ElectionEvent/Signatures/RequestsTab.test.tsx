/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import "@testing-library/jest-dom"
import {act, fireEvent, render, screen, waitFor} from "@testing-library/react"
import {
    ApolloClient,
    ApolloLink,
    ApolloProvider,
    InMemoryCache,
    NormalizedCacheObject,
    Observable,
} from "@apollo/client"
import {downloadUrl} from "@sequentech/ui-core"
import {IPermissions} from "@/types/keycloak"
import {RequestsTab} from "./RequestsTab"
import {signaturesAccess} from "./signingSettings"
import {REQUESTS_REFRESH_MS} from "./useBoundedRefresh"

jest.mock("@sequentech/ui-core", () => ({
    ...jest.requireActual("../../../../../ui-core/src/utils/typechecks"),
    // The request times are labelled through the timezone service.
    ...jest.requireActual("../../../../../ui-core/src/services/timeZones"),
    ...jest.requireActual("../../../../../ui-core/src/services/eventTimeZones"),
    downloadUrl: jest.fn(() => Promise.resolve()),
}))
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null}), {virtual: true})
jest.mock("@/components/election-event/export-data/PasswordDialog", () => ({
    PasswordDialog: () => null,
    DecryptHelp: () => null,
}))
jest.mock("react-admin", () => ({useGetList: () => ({data: []}), useNotify: () => jest.fn()}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({t: (key: string) => key, i18n: {language: "en"}}),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({useAliasRenderer: () => () => ""}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthorized: () => true}),
}))
jest.mock("@/providers/SettingsContextProvider", () => ({
    SettingsContext: require("react").createContext({
        globalSettings: {QUERY_FAST_POLL_INTERVAL_MS: 60000},
    }),
}))
jest.mock("@/components/signing/SigningProvider", () => ({
    useSigningRequest: () => ({open: jest.fn()}),
}))

const EXPORT_URL = "https://storage.invalid/signing-requests.csv?signature=short-lived"
const DOCUMENT_URL = "https://storage.invalid/document-route"

/** What an OFOV or Auditor holds: the requests, but not the documents. */
const access = signaturesAccess((permission) =>
    [IPermissions.SIGNING_REQUESTS_READ, IPermissions.SIGNING_REQUESTS_EXPORT].includes(permission)
)

let operations: string[]
let client: ApolloClient<NormalizedCacheObject>

const clientExporting = (url: string | null, requests: object[] = []) =>
    new ApolloClient({
        cache: new InMemoryCache({addTypename: false}),
        link: new ApolloLink(
            (operation) =>
                new Observable((observer) => {
                    operations.push(operation.operationName)
                    const responses: Record<string, object> = {
                        GetSigningRequests: {sequent_backend_signing_request: requests},
                        SigningEventInfo: {signingEventInfo: {time_zone: null, titles: {}}},
                        SigningExportRequests: {
                            signingExportRequests: {
                                document_id: "document",
                                sha256: "a".repeat(64),
                                rows: 0,
                                url,
                            },
                        },
                        GetDocument: {sequent_backend_document: [{name: "export.csv"}]},
                        FetchDocument: {fetchDocument: {url: DOCUMENT_URL}},
                    }
                    const data = responses[operation.operationName]
                    if (!data) {
                        observer.error(
                            new Error(`Unexpected operation: ${operation.operationName}`)
                        )
                        return
                    }
                    observer.next({data})
                    observer.complete()
                })
        ),
    })

const exportRequests = async (url: string | null) => {
    client = clientExporting(url)
    render(
        <ApolloProvider client={client}>
            <RequestsTab electionEventId="event" access={access} />
        </ApolloProvider>
    )
    fireEvent.click(await screen.findByText("signing.requests.exportCsv"))
}

beforeEach(() => {
    jest.clearAllMocks()
    operations = []
})

afterEach(() => client.stop())

it("downloads the export from its link, without the document routes", async () => {
    await exportRequests(EXPORT_URL)
    await waitFor(() =>
        expect(downloadUrl).toHaveBeenCalledWith(EXPORT_URL, "signing.requests.exportFileName")
    )
    // The export can be run again once the download started.
    await waitFor(() =>
        expect(screen.getByText("signing.requests.exportCsv").closest("button")).toBeEnabled()
    )
    // Beside the event's zone, which the times are shown in.
    // Beside the held reports' names, which title the report requests.
    expect(
        operations.filter((name) => !["SigningEventInfo", "GetHeldReportRequests"].includes(name))
    ).toEqual(["GetSigningRequests", "SigningExportRequests"])
})

it("downloads through the document routes when the export has no link", async () => {
    await exportRequests(null)
    await waitFor(() =>
        expect(downloadUrl).toHaveBeenCalledWith(DOCUMENT_URL, "signing.requests.exportFileName")
    )
    expect(operations).toEqual(expect.arrayContaining(["GetDocument", "FetchDocument"]))
})

const signedRequest = (memberKeyId: string | null) => ({
    id: "request",
    action: "close-voting",
    election_id: null,
    area_id: null,
    code: "ABCD-1234",
    required: 2,
    status: "waiting",
    cancel_reason: null,
    requested_by_username: "requester",
    requested_by_name: null,
    created_at: "2026-05-11T08:00:00Z",
    expires_at: null,
    approvals: [
        {
            id: "approval",
            username: "maria",
            display_name: "Maria L. Santos",
            signed_at: "2026-05-11T08:05:00Z",
            member_key_id: memberKeyId,
        },
    ],
})

it.each([
    ["a server-held key", "key", true],
    ["a certificate", null, false],
])("tells a signature made with %s", async (_label, memberKeyId, serverHeld) => {
    client = clientExporting(null, [signedRequest(memberKeyId)])
    render(
        <ApolloProvider client={client}>
            <RequestsTab electionEventId="event" access={access} />
        </ApolloProvider>
    )
    await screen.findByText("signing.requests.lastSignatureBy")
    expect(screen.queryAllByText("signing.requests.serverHeldKey")).toHaveLength(serverHeld ? 1 : 0)
})

describe("refreshing the list", () => {
    const LABEL = "signing.actions.close-voting.label"
    const NEW_LABEL = "signing.actions.open-voting.label"
    const later = {
        ...signedRequest(null),
        id: "later",
        action: "open-voting",
        code: "EFGH-5678",
        approvals: [],
    }
    let reads: Array<object[] | Error>

    // Every read of the list answers with the next of `reads` (the last one
    // repeats); anything but a read is recorded and refused.
    const refreshingClient = () =>
        new ApolloClient({
            cache: new InMemoryCache({addTypename: false}),
            link: new ApolloLink(
                (operation) =>
                    new Observable((observer) => {
                        operations.push(operation.operationName)
                        if (operation.operationName === "SigningEventInfo") {
                            observer.next({
                                data: {signingEventInfo: {time_zone: null, titles: {}}},
                            })
                            observer.complete()
                            return
                        }
                        if (operation.operationName !== "GetSigningRequests") {
                            observer.error(new Error(`Unexpected: ${operation.operationName}`))
                            return
                        }
                        const next = (reads.length > 1 ? reads.shift() : reads[0]) as
                            | object[]
                            | Error
                        if (next instanceof Error) {
                            observer.error(next)
                            return
                        }
                        observer.next({data: {sequent_backend_signing_request: next}})
                        observer.complete()
                    })
            ),
        })

    const listReads = () => operations.filter((name) => name === "GetSigningRequests").length
    const advance = async (ms: number) => {
        await act(async () => {
            await jest.advanceTimersByTimeAsync(ms)
        })
    }
    const renderTab = () => {
        client = refreshingClient()
        return render(
            <ApolloProvider client={client}>
                <RequestsTab electionEventId="event" access={access} />
            </ApolloProvider>
        )
    }

    beforeEach(() => {
        jest.useFakeTimers({doNotFake: ["queueMicrotask", "nextTick", "setImmediate"]})
        Object.defineProperty(document, "visibilityState", {
            configurable: true,
            get: () => "visible",
        })
    })
    afterEach(() => {
        jest.useRealTimers()
    })

    it("shows a request started elsewhere and keeps the signatures as they were", async () => {
        reads = [[signedRequest(null)], [later, signedRequest(null)]]
        renderTab()
        await screen.findByText(LABEL)
        expect(listReads()).toBe(1)

        await advance(REQUESTS_REFRESH_MS)
        await screen.findByText(NEW_LABEL)
        expect(listReads()).toBe(2)
        // The earlier request still shows its signature: a refresh only reads.
        expect(screen.getByText(LABEL)).toBeInTheDocument()
        expect(screen.getAllByText("signing.requests.lastSignatureBy")).toHaveLength(1)
        expect(
            operations.every((name) =>
                ["GetSigningRequests", "SigningEventInfo", "GetHeldReportRequests"].includes(name)
            )
        ).toBe(true)
    })

    it("reads at most once per interval", async () => {
        reads = [[signedRequest(null)]]
        renderTab()
        await screen.findByText(LABEL)
        // findByText moves the fake clock a little, so the checks stay clear
        // of the interval's edges.
        await advance(REQUESTS_REFRESH_MS / 2)
        expect(listReads()).toBe(1)
        await advance(REQUESTS_REFRESH_MS * 3)
        expect(listReads()).toBe(4)
    })

    it("keeps the list when a refresh fails", async () => {
        reads = [[signedRequest(null)], new Error("offline"), [signedRequest(null)]]
        renderTab()
        await screen.findByText(LABEL)
        await advance(REQUESTS_REFRESH_MS)
        expect(listReads()).toBe(2)
        expect(screen.getByText(LABEL)).toBeInTheDocument()
        expect(screen.queryByText("signing.loadError")).not.toBeInTheDocument()
    })

    it("stops reading once the tab is gone", async () => {
        reads = [[signedRequest(null)]]
        const {unmount} = renderTab()
        await screen.findByText(LABEL)
        unmount()
        await advance(REQUESTS_REFRESH_MS * 5)
        await act(async () => {
            window.dispatchEvent(new Event("focus"))
        })
        expect(listReads()).toBe(1)
    })
})
