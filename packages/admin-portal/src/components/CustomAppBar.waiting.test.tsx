/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render} from "@testing-library/react"
import {SettingsContext} from "@/providers/SettingsContextProvider"

jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Header: ({actions}: any) => <div>{actions}</div>,
        adminTheme: {palette: {lightBackground: "#fff"}},
    }),
    {virtual: true}
)
jest.mock("@sequentech/ui-essentials/public/Sequent_logo.svg", () => "logo", {virtual: true})
jest.mock("@sequentech/ui-essentials/public/blank_logo.svg", () => "blank", {virtual: true})

let mockPath = "/"
const mockGetOne = jest.fn()
jest.mock("react-admin", () => ({
    AppBar: ({children}: any) => <div>{children}</div>,
    useGetOne: (resource: string, params: {id: string}, options?: {enabled?: boolean}) =>
        mockGetOne(resource, params, options),
}))
jest.mock("react-router-dom", () => ({
    useMatch: (pattern: string) => {
        const [, resource, id] = mockPath.split("/")
        const [, wanted] = pattern.split("/")
        if (resource !== wanted || !id) return null
        const key = pattern.includes(":eventId") ? "eventId" : "electionId"
        return {params: {[key]: id}}
    },
}))
const waitingFor: string[] = []
jest.mock("@/resources/ElectionEvent/Signatures/WaitingForMySignature", () => ({
    WaitingForMySignature: ({electionEventId}: {electionEventId: string}) => {
        waitingFor.push(electionEventId)
        return null
    },
}))
jest.mock("@sequentech/ui-core", () => ({
    getValueFromCookie: () => undefined,
    setCookie: () => {},
    USER_LANGUAGE_COOKIE_NAME: "lang",
}))
jest.mock("@/providers/TenantContextProvider", () => ({
    TenantContext: require("react").createContext({
        tenantId: "t",
        tenant: undefined,
        setTenant: () => {},
    }),
}))
jest.mock("../providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthenticated: false}),
}))

import {CustomAppBar} from "./CustomAppBar"

const renderAt = (path: string) => {
    mockPath = path
    waitingFor.length = 0
    render(
        <SettingsContext.Provider value={{loaded: true, globalSettings: {} as any}}>
            <CustomAppBar />
        </SettingsContext.Provider>
    )
}

describe("the header's waiting-for-my-signature icon", () => {
    beforeEach(() => {
        mockGetOne.mockReset()
        mockGetOne.mockImplementation((resource: string, params: {id: string}) => ({
            data:
                resource === "sequent_backend_election" && params.id === "post"
                    ? {id: "post", election_event_id: "event"}
                    : undefined,
        }))
    })

    it("shows on an event's pages", () => {
        renderAt("/sequent_backend_election_event/event/show")
        expect(waitingFor).toContain("event")
    })

    it("shows on a Post's pages, for the Post's event", () => {
        renderAt("/sequent_backend_election/post/show/2")
        expect(waitingFor).toContain("event")
        expect(mockGetOne).toHaveBeenCalledWith(
            "sequent_backend_election",
            {id: "post"},
            {enabled: true}
        )
    })

    it("doesn't look a Post up while one is being created", () => {
        renderAt("/sequent_backend_election/create")
        expect(waitingFor).toEqual([])
        expect(mockGetOne).toHaveBeenCalledWith(
            "sequent_backend_election",
            {id: "create"},
            {enabled: false}
        )
    })

    it("stays hidden elsewhere", () => {
        renderAt("/sequent_backend_tenant")
        expect(waitingFor).toEqual([])
    })
})
