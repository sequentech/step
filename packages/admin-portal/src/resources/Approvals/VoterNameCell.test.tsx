/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import {QueryClient, QueryClientProvider} from "@tanstack/react-query"
import i18next from "i18next"
import {I18nextProvider, initReactI18next} from "react-i18next"
import en from "@/translations/en"
import {MatchedVotersProvider, VoterNameCell, needsRegistryMiddleName} from "./VoterNameCell"

const EVENT = "event-1"
const ELECTIONS = [
    {id: "election-a", external_id: "POST-A", permission_label: "post-a"},
    {id: "election-b", external_id: "POST-B", permission_label: "post-b"},
]
const VOTERS = [
    {id: "voter-1", username: "ana", attributes: {middleName: ["Santos"]}},
    {id: "voter-2", username: "ben", attributes: {middleName: ["Reyes"]}},
    {id: "voter-3", username: "cora", attributes: {middleName: ["Lim"]}},
]

const application = (id: string, firstName: string, voterId: string, post: string) => ({
    id,
    tenant_id: "tenant",
    election_event_id: EVENT,
    applicant_id: voterId,
    permission_label: post,
    status: "ACCEPTED",
    verification_type: "MANUAL",
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:00Z",
    applicant_data: {firstName, lastName: "Example"},
})
const APPLICATIONS = [
    application("app-1", "Ana", "voter-1", "post-a"),
    application("app-2", "Ben", "voter-2", "post-a"),
    application("app-3", "Cora", "voter-3", "post-b"),
]

let mockLabels: string[] = []
let mockUserId = "reviewer"
const mockGetList = jest.fn(async (resource: string, params: {filter: Record<string, unknown>}) => {
    if (resource === "sequent_backend_election") {
        return {data: ELECTIONS, total: ELECTIONS.length}
    }
    const ids = params.filter.user_ids as string[]
    const data = VOTERS.filter((voter) => ids.includes(voter.id))
    return {data, total: data.length}
})

jest.mock("react-admin", () => ({useDataProvider: () => ({getList: mockGetList})}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        get userId() {
            return mockUserId
        },
        get permissionLabels() {
            return mockLabels
        },
    }),
}))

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
    mockGetList.mockClear()
})

const renderPage = () =>
    render(
        <QueryClientProvider client={new QueryClient({defaultOptions: {queries: {retry: false}}})}>
            <I18nextProvider i18n={i18n}>
                <MatchedVotersProvider electionEventId={EVENT} applications={APPLICATIONS}>
                    {APPLICATIONS.map((record) => (
                        <VoterNameCell key={record.id} record={record} />
                    ))}
                </MatchedVotersProvider>
            </I18nextProvider>
        </QueryClientProvider>
    )

const userFilters = () =>
    mockGetList.mock.calls
        .filter(([resource]) => resource === "user")
        .map(([, params]) => params.filter)

it("shows a labeled reviewer the registry's middle names, one lookup per election of their Posts", async () => {
    mockLabels = ["post-a"]
    renderPage()
    expect(await screen.findByText("Ana Santos Example")).toBeVisible()
    expect(screen.getByText("Ben Reyes Example")).toBeVisible()
    // Post B is outside the reviewer's labels: its row keeps the enrolled name.
    expect(screen.getByText("Cora Example")).toBeVisible()
    expect(screen.getAllByText("Middle name from voter list")).toHaveLength(2)
    expect(userFilters()).toEqual([
        {
            tenant_id: "tenant",
            election_event_id: EVENT,
            user_ids: ["voter-1", "voter-2"],
            election_id: "election-a",
            authorized_to_election_alias: "POST-A",
        },
    ])
})

it("looks every row's voter up at once, event-wide, for a user without labels", async () => {
    renderPage()
    expect(await screen.findByText("Cora Lim Example")).toBeVisible()
    expect(screen.getByText("Ana Santos Example")).toBeVisible()
    expect(userFilters()).toEqual([
        {
            tenant_id: "tenant",
            election_event_id: EVENT,
            user_ids: ["voter-1", "voter-2", "voter-3"],
        },
    ])
    expect(mockGetList).not.toHaveBeenCalledWith("sequent_backend_election", expect.anything())
})

it("asks nothing for a reviewer whose labels reach none of the rows' Posts", async () => {
    mockLabels = ["post-c"]
    renderPage()
    await waitFor(() =>
        expect(mockGetList).toHaveBeenCalledWith("sequent_backend_election", expect.anything())
    )
    expect(screen.getByText("Ana Example")).toBeVisible()
    expect(userFilters()).toEqual([])
})

it("needs the registry only for a matched voter without an enrolled middle name", () => {
    expect(needsRegistryMiddleName(APPLICATIONS[0])).toBe(true)
    expect(
        needsRegistryMiddleName({
            ...APPLICATIONS[0],
            applicant_data: {firstName: "Ana", middleName: "Cruz", lastName: "Example"},
        })
    ).toBe(false)
    expect(needsRegistryMiddleName({...APPLICATIONS[0], applicant_id: "null"})).toBe(false)
})
