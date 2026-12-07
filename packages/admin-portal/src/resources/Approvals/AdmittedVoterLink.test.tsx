/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render, screen, waitFor} from "@testing-library/react"
import "@testing-library/jest-dom"
import {MemoryRouter} from "react-router-dom"
import {QueryClient, QueryClientProvider} from "@tanstack/react-query"
import i18next from "i18next"
import {I18nextProvider, initReactI18next} from "react-i18next"
import en from "@/translations/en"
import {AdmittedVoterLink} from "./AdmittedVoterLink"

const EVENT = "event-1"
const VOTER = {id: "voter-1", username: "juan.delacruz", first_name: "Juan", last_name: "Cruz"}
const ELECTIONS = [
    {id: "election-a", external_id: "POST-A", permission_label: "post-a"},
    {id: "election-b", external_id: "POST-B", permission_label: "post-b"},
]

let mockLabels: string[] = []
let mockUserId = "reviewer"
let mockElectionsFail = false
let mockUsersFail = false
const mockGetList = jest.fn(async (resource: string, params: {filter: Record<string, unknown>}) => {
    if (resource === "sequent_backend_election") {
        if (mockElectionsFail) throw new Error("elections")
        return {data: ELECTIONS, total: ELECTIONS.length}
    }
    if (mockUsersFail) throw new Error("refused")
    const ids = params.filter.user_ids as string[]
    return {data: ids.includes(VOTER.id) ? [VOTER] : [], total: 1}
})

// react-router reads TextEncoder, which jsdom lacks.
jest.mock("react-router-dom", () => {
    const {TextEncoder, TextDecoder} = jest.requireActual("node:util")
    Object.assign(globalThis, {TextEncoder, TextDecoder})
    return jest.requireActual("react-router-dom")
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
    mockElectionsFail = false
    mockUsersFail = false
    mockGetList.mockClear()
})

const renderLink = (postLabel: string | null = "post-a") =>
    render(
        <QueryClientProvider client={new QueryClient({defaultOptions: {queries: {retry: false}}})}>
            <I18nextProvider i18n={i18n}>
                <MemoryRouter>
                    <AdmittedVoterLink
                        electionEventId={EVENT}
                        voterId={VOTER.id}
                        postLabel={postLabel}
                    />
                </MemoryRouter>
            </I18nextProvider>
        </QueryClientProvider>
    )

const userFilters = () =>
    mockGetList.mock.calls
        .filter(([resource]) => resource === "user")
        .map(([, params]) => params.filter)

it("shows a labeled reviewer the enrolled voter, looked up in their Post's election", async () => {
    mockLabels = ["post-a"]
    renderLink()
    expect(await screen.findByRole("link", {name: "Juan Cruz (juan.delacruz)"})).toHaveAttribute(
        "href",
        `/sequent_backend_election_event/${EVENT}?tabId=voters&voter=juan.delacruz`
    )
    expect(userFilters()).toEqual([
        {
            tenant_id: "tenant",
            election_event_id: EVENT,
            user_ids: [VOTER.id],
            election_id: "election-a",
            authorized_to_election_alias: "POST-A",
        },
    ])
})

it("keeps the event-wide lookup for a user without labels", async () => {
    renderLink()
    expect(await screen.findByRole("link", {name: "Juan Cruz (juan.delacruz)"})).toBeVisible()
    expect(userFilters()).toEqual([
        {tenant_id: "tenant", election_event_id: EVENT, user_ids: [VOTER.id]},
    ])
    expect(mockGetList).not.toHaveBeenCalledWith("sequent_backend_election", expect.anything())
})

it("asks nothing before the reviewer's profile, and with it their labels, is known", async () => {
    mockUserId = ""
    renderLink()
    await new Promise((resolve) => setTimeout(resolve, 50))
    expect(mockGetList).not.toHaveBeenCalled()
    expect(screen.queryByRole("link")).toBeNull()
})

it("says the Post is out of reach, without asking for the voter", async () => {
    mockLabels = ["post-b"]
    renderLink()
    expect(
        await screen.findByText(
            "Your permission labels don't reach this enrollment's Post, so its voters can't be looked up in the registry."
        )
    ).toBeVisible()
    expect(userFilters()).toEqual([])
})

it("says so when the lookup fails", async () => {
    mockLabels = ["post-a"]
    mockUsersFail = true
    renderLink()
    expect(await screen.findByText("The registry could not be searched.")).toBeVisible()
    expect(screen.queryByRole("link")).toBeNull()
})

it("says so when the Post's elections can't be read", async () => {
    mockLabels = ["post-a"]
    mockElectionsFail = true
    renderLink()
    expect(await screen.findByText("The registry could not be searched.")).toBeVisible()
    await waitFor(() => expect(userFilters()).toEqual([]))
})
