/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"

const mockOpen = jest.fn()
const mockReload = jest.fn()
const mockMutate = jest.fn()
let mockUserId = "me"
let mockRequests: any[] = []

jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: Record<string, unknown>) =>
            options ? `${key} ${JSON.stringify(options)}` : key,
    }),
}))
jest.mock("@apollo/client", () => ({
    ...jest.requireActual("@apollo/client"),
    useMutation: () => [mockMutate, {loading: false}],
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({}),
}))
jest.mock("@/hooks/useSignedAction", () => ({useOptionalSigningRequest: () => ({open: mockOpen})}))
jest.mock("@/resources/Reports/heldReportRequests", () => ({
    useHeldReportTitles: () => () => undefined,
}))
jest.mock("@/components/signing/format", () => ({
    useSigningFormat: () => ({dateTime: (value: string) => value}),
}))
jest.mock("./useSigningSettings", () => ({
    useListedSignPermissions: () => ["sign-open-voting"],
    useWaitingSigningRequests: () => ({requests: mockRequests, error: null, reload: mockReload}),
    useSigningEventInfo: () => ({timeZone: "UTC"}),
    useScopeNames: () => ({postName: () => "Post", countryName: () => "Country"}),
}))

import {AuthContext} from "@/providers/AuthContextProvider"
import {WaitingForMySignature} from "./WaitingForMySignature"
import {dismissedKey} from "./dismissedRequests"

const request = (id: string, overrides: Record<string, unknown> = {}) => ({
    id,
    action: "open-voting",
    election_id: "post",
    code: `CODE-${id}`,
    required: 2,
    approvals: [],
    created_at: "2028-05-08T10:00:00Z",
    expires_at: null,
    ...overrides,
})

const renderPanel = () =>
    render(
        <AuthContext.Provider value={{userId: mockUserId} as any}>
            <WaitingForMySignature electionEventId="event" presentation="header" />
        </AuthContext.Provider>
    )

const openPanel = () => fireEvent.click(screen.getByRole("button", {name: /buttonCount/}))
const shownIds = () =>
    Array.from(document.querySelectorAll("[data-request]")).map((node) =>
        node.getAttribute("data-request")
    )
// The open drawer hides the header button from the accessibility tree.
const badge = () =>
    screen.getByRole("button", {name: /buttonCount/, hidden: true}).getAttribute("aria-label")

describe("Waiting for my signature: dismissing a request", () => {
    beforeEach(() => {
        localStorage.clear()
        mockOpen.mockReset()
        mockMutate.mockReset()
        mockUserId = "me"
        mockRequests = [request("a"), request("b")]
    })

    it("hides the card from my list and lowers the badge", () => {
        renderPanel()
        openPanel()
        expect(shownIds()).toEqual(["a", "b"])
        expect(badge()).toContain('"count":2')
        fireEvent.click(screen.getAllByRole("button", {name: "signing.waiting.dismiss"})[0])
        expect(shownIds()).toEqual(["b"])
        expect(badge()).toContain('"count":1')
        expect(JSON.parse(localStorage.getItem(dismissedKey("me"))!)).toEqual(["a"])
    })

    it("calls no signing or cancel mutation", () => {
        renderPanel()
        openPanel()
        fireEvent.click(screen.getAllByRole("button", {name: "signing.waiting.dismiss"})[0])
        expect(mockMutate).not.toHaveBeenCalled()
        expect(mockOpen).not.toHaveBeenCalled()
    })

    it("leaves another user's list as it is", () => {
        localStorage.setItem(dismissedKey("me"), JSON.stringify(["a"]))
        mockUserId = "other"
        renderPanel()
        openPanel()
        expect(shownIds()).toEqual(["a", "b"])
        expect(badge()).toContain('"count":2')
        expect(localStorage.getItem(dismissedKey("other"))).toBeNull()
    })

    it("brings a dismissed request back with Show dismissed", () => {
        localStorage.setItem(dismissedKey("me"), JSON.stringify(["a"]))
        renderPanel()
        openPanel()
        expect(shownIds()).toEqual(["b"])
        fireEvent.click(screen.getByText(/signing.waiting.showDismissed/))
        expect(shownIds()).toEqual(["a", "b"])
        fireEvent.click(screen.getByRole("button", {name: "signing.waiting.restore"}))
        expect(screen.queryByText("signing.waiting.hideDismissed")).toBeNull()
        expect(shownIds()).toEqual(["a", "b"])
        expect(badge()).toContain('"count":2')
        expect(JSON.parse(localStorage.getItem(dismissedKey("me"))!)).toEqual([])
    })

    it("doesn't list an expired request", () => {
        mockRequests = [request("a"), request("old", {expires_at: "2000-01-01T00:00:00Z"})]
        renderPanel()
        openPanel()
        expect(shownIds()).toEqual(["a"])
    })
})
