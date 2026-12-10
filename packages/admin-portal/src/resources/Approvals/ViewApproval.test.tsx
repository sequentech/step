/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen, waitFor, within} from "@testing-library/react"
import "@testing-library/jest-dom"
import {MemoryRouter} from "react-router-dom"
import {QueryClient, QueryClientProvider} from "@tanstack/react-query"
import i18next from "i18next"
import {I18nextProvider, initReactI18next} from "react-i18next"
import en from "@/translations/en"
import {ViewApproval} from "./ViewApproval"

const EVENT = "event-1"
const ELECTIONS = [
    {id: "election-a", external_id: "POST-A", permission_label: "post-a"},
    {id: "election-b", external_id: "POST-B", permission_label: "post-b"},
]
const JUAN = {
    id: "voter-1",
    username: "juan.delacruz",
    first_name: "Juan",
    last_name: "Dela Cruz",
    enabled: true,
    attributes: {},
}
const MARIA = {
    id: "voter-2",
    username: "maria.santos",
    first_name: "Maria",
    last_name: "Santos",
    enabled: true,
    attributes: {},
}
const mockTask = {
    id: "application-1",
    tenant_id: "tenant",
    election_event_id: EVENT,
    applicant_id: "null",
    permission_label: "post-a",
    status: "PENDING",
    verification_type: "MANUAL",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    applicant_data: {firstName: "Juan", lastName: "Dela Cruz"},
    annotations: {"search-attributes": "firstName,lastName"},
}

let mockLabels: string[] = []
let mockUserId = "reviewer"
let mockUsersFail = false
const isLike = (value: unknown, text: string) =>
    !value || text.toLowerCase().includes(String((value as {IsLike: string}).IsLike).toLowerCase())
const mockGetList = jest.fn(async (resource: string, params: {filter: Record<string, unknown>}) => {
    if (resource === "sequent_backend_election") {
        return {data: ELECTIONS, total: ELECTIONS.length}
    }
    if (mockUsersFail) throw new Error("refused")
    const {first_name, last_name} = params.filter
    const data = [JUAN, MARIA].filter(
        (voter) => isLike(first_name, voter.first_name) && isLike(last_name, voter.last_name)
    )
    return {data, total: data.length}
})

// react-router reads TextEncoder, which jsdom lacks.
jest.mock("react-router-dom", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-router-dom")
})
jest.mock("react-admin", () => ({
    useDataProvider: () => ({getList: mockGetList}),
    useGetOne: () => ({data: mockTask, isLoading: false, error: null}),
    useGetList: () => ({data: []}),
    useNotify: () => jest.fn(),
    useRefresh: () => jest.fn(),
}))
jest.mock("@apollo/client", () => ({
    gql: (s: TemplateStringsArray) => s.join(""),
    useQuery: () => ({data: undefined}),
    useMutation: () => [jest.fn()],
}))
jest.mock("@sequentech/ui-essentials", () => ({Dialog: () => null}), {virtual: true})
jest.mock("@/hooks/useSignedAction", () => ({useSignedAction: () => jest.fn()}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        get userId() {
            return mockUserId
        },
        get permissionLabels() {
            return mockLabels
        },
        isAuthorized: () => true,
    }),
}))
jest.mock("../ElectionEvent/useLogsPermissions", () => ({
    useLogsPermissions: () => ({canReadLogs: false}),
}))
jest.mock("./useSupportReference", () => ({useSupportReference: () => null}))

const i18n = i18next.createInstance()

beforeAll(async () => {
    await i18n.use(initReactI18next).init({
        lng: "en",
        defaultNS: "translations",
        resources: {en},
        interpolation: {escapeValue: false},
    })
})

beforeEach(() => {
    mockLabels = []
    mockUserId = "reviewer"
    mockUsersFail = false
    mockGetList.mockClear()
})

const renderReview = () => {
    render(
        <QueryClientProvider client={new QueryClient({defaultOptions: {queries: {retry: false}}})}>
            <I18nextProvider i18n={i18n}>
                <MemoryRouter>
                    <ViewApproval
                        electionEventId={EVENT}
                        currApprovalId="application-1"
                        goBack={jest.fn()}
                    />
                </MemoryRouter>
            </I18nextProvider>
        </QueryClientProvider>
    )
    fireEvent.click(screen.getByRole("button", {name: /Find the voter/}))
}

/** A registry voter offered in "Registry now", not the applicant's own name in the header. */
const findCandidate = (name: string) =>
    within(screen.getByRole("radiogroup", {name: "Voters in the registry"})).findByText(name)

const userFilters = () =>
    mockGetList.mock.calls
        .filter(([resource]) => resource === "user")
        .map(([, params]) => params.filter)

const NO_MATCH = "No voter in the registry matches. Try searching by name or email."
const OUT_OF_REACH =
    "Your permission labels don't reach this enrollment's Post, so its voters can't be looked up in the registry."

it("shows a labeled reviewer the registry now, looked up in their Post's election", async () => {
    mockLabels = ["post-a", "post-b"]
    renderReview()
    expect(await findCandidate("Juan Dela Cruz")).toBeInTheDocument()
    expect(screen.queryByText(NO_MATCH)).toBeNull()
    const filters = userFilters()
    expect(filters.length).toBeGreaterThan(0)
    filters.forEach((filter) =>
        expect(filter).toMatchObject({
            tenant_id: "tenant",
            election_event_id: EVENT,
            enabled: true,
            election_id: "election-a",
            authorized_to_election_alias: "POST-A",
        })
    )
})

it("searches a labeled reviewer's Post when they type", async () => {
    mockLabels = ["post-a"]
    renderReview()
    await findCandidate("Juan Dela Cruz")
    fireEvent.change(screen.getByRole("textbox", {name: /Search the registry by name or email/}), {
        target: {value: "Maria"},
    })
    expect(await findCandidate("Maria Santos")).toBeInTheDocument()
    expect(userFilters()).toContainEqual({
        tenant_id: "tenant",
        election_event_id: EVENT,
        enabled: true,
        first_name: {IsLike: "Maria"},
        election_id: "election-a",
        authorized_to_election_alias: "POST-A",
    })
    userFilters().forEach((filter) => expect(filter).toHaveProperty("election_id", "election-a"))
})

it("keeps the event-wide lookup for a user without labels", async () => {
    renderReview()
    expect(await findCandidate("Juan Dela Cruz")).toBeInTheDocument()
    userFilters().forEach((filter) => {
        expect(filter).not.toHaveProperty("election_id")
        expect(filter).not.toHaveProperty("authorized_to_election_alias")
    })
    expect(mockGetList).not.toHaveBeenCalledWith("sequent_backend_election", expect.anything())
})

it("looks nothing up before the reviewer's profile, and with it their labels, is known", async () => {
    mockUserId = ""
    renderReview()
    expect(
        await screen.findByRole("progressbar", {name: "Looking in the registry"})
    ).toBeInTheDocument()
    expect(screen.queryByText(NO_MATCH)).toBeNull()
    expect(mockGetList).not.toHaveBeenCalled()
})

it("says the Post is out of reach instead of finding nobody", async () => {
    mockLabels = ["post-b"]
    renderReview()
    expect(await screen.findByText(OUT_OF_REACH)).toBeInTheDocument()
    expect(screen.queryByText(NO_MATCH)).toBeNull()
    expect(userFilters()).toEqual([])
})

it("says the lookup failed instead of finding nobody", async () => {
    mockLabels = ["post-a"]
    mockUsersFail = true
    renderReview()
    expect(await screen.findByText("The registry could not be searched.")).toBeInTheDocument()
    await waitFor(() => expect(screen.queryByText(NO_MATCH)).toBeNull())
})
