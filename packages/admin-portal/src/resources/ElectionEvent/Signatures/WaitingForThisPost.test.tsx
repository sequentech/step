/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"

const mockOpen = jest.fn()
const mockReload = jest.fn()
let mockRoles: string[] = ["sign-open-voting"]
let mockSigning: {open: jest.Mock} | null = {open: mockOpen}
let mockRequests: any[] = []

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
    }),
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({userId: "me"}),
}))
jest.mock("@/hooks/useSignedAction", () => ({useOptionalSigningRequest: () => mockSigning}))
jest.mock("./useSigningSettings", () => ({
    useListedSignPermissions: () => mockRoles,
    useWaitingSigningRequests: () => ({requests: mockRequests, reload: mockReload}),
}))

import {WaitingForThisPost} from "./WaitingForThisPost"

const request = (id: string, overrides: Record<string, unknown> = {}) => ({
    id,
    action: "open-voting",
    election_id: "post",
    code: `CODE-${id}`,
    required: 2,
    approvals: [{user_id: "admin"}],
    created_at: "2028-05-08T10:00:00Z",
    expires_at: null,
    ...overrides,
})

const shownIds = () =>
    Array.from(document.querySelectorAll("[data-request]")).map((node) =>
        node.getAttribute("data-request")
    )

describe("a Post's requests waiting for my signature", () => {
    beforeEach(() => {
        mockOpen.mockReset()
        mockRoles = ["sign-open-voting"]
        mockSigning = {open: mockOpen}
        mockRequests = []
    })

    it("lists only this Post's open requests", () => {
        mockRequests = [
            request("here"),
            request("other-post", {election_id: "elsewhere"}),
            request("event-wide", {election_id: null}),
            request("expired", {expires_at: "2000-01-01T00:00:00Z"}),
        ]
        render(<WaitingForThisPost electionEventId="event" electionId="post" />)
        expect(shownIds()).toEqual(["here"])
        expect(screen.getByText(/CODE-here/).textContent).toContain("signing.waiting.postNotice ")
    })

    it("opens the request's panel ready to sign", () => {
        mockRequests = [request("here")]
        render(<WaitingForThisPost electionEventId="event" electionId="post" />)
        fireEvent.click(screen.getByText("signing.waiting.open"))
        expect(mockOpen).toHaveBeenCalledWith("here", {
            sign: true,
            eventId: "event",
            electionId: "post",
            onChange: mockReload,
        })
    })

    it("says so, and only shows the panel, once I have signed", () => {
        mockRequests = [request("here", {approvals: [{user_id: "me"}]})]
        render(<WaitingForThisPost electionEventId="event" electionId="post" />)
        expect(screen.getByText(/CODE-here/).textContent).toContain(
            "signing.waiting.postNoticeSigned"
        )
        fireEvent.click(screen.getByText("signing.waiting.open"))
        expect(mockOpen).toHaveBeenCalledWith("here", expect.objectContaining({sign: false}))
    })

    it.each([
        ["without a sign permission", () => (mockRoles = [])],
        ["outside the signing provider", () => (mockSigning = null)],
    ])("shows nothing %s", (_label, setUp) => {
        mockRequests = [request("here")]
        setUp()
        render(<WaitingForThisPost electionEventId="event" electionId="post" />)
        expect(screen.queryByTestId("waiting-for-this-post")).toBeNull()
    })
})
