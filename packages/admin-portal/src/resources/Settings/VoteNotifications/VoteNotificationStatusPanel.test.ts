/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen, within} from "@testing-library/react"
import {IVoteNotificationStatus} from "./types"
import {VoteNotificationStatusPanel} from "./VoteNotificationStatusPanel"

const NOTHING_UNSENT: IVoteNotificationStatus = {
    pending: 1,
    delivered: 2,
    failed: 0,
    expired: 0,
    not_due: 3,
    off: 0,
}

let mockEvents: {data?: Array<{id: string}>; error?: Error}
let mockStatus: IVoteNotificationStatus
jest.mock("@apollo/client", () => ({
    gql: () => ({}),
    useApolloClient: () => ({}),
    useQuery: (_query: unknown, options: {skip: boolean}) => ({
        loading: false,
        data: options.skip ? undefined : {vote_notification_status: mockStatus},
    }),
}))
jest.mock("react-admin", () => ({
    useGetList: () => ({isLoading: false, ...mockEvents}),
    useNotify: () => jest.fn(),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {error: string}) => (options ? `${key}: ${options.error}` : key),
    }),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({
    useAliasRenderer: () => (electionEvent: {id: string}) => electionEvent.id,
}))
jest.mock("./ResendVoteNotificationsDialog", () => ({
    hasUnsentNotifications: (status: IVoteNotificationStatus) => status.off > 0,
    ResendVoteNotificationsDialog: ({electionEventId}: {electionEventId: string}) =>
        require("react").createElement("div", {role: "dialog"}, electionEventId),
}))

const open = () => render(React.createElement(VoteNotificationStatusPanel, {tenantId: "tenant"}))
const choose = (electionEvent: string) => {
    fireEvent.mouseDown(screen.getByRole("combobox"))
    fireEvent.click(within(screen.getByRole("listbox")).getByText(electionEvent))
}
const resend = () => screen.getByRole("button", {name: /resend\.button/}) as HTMLButtonElement

it("says why the election events could not be listed", () => {
    mockEvents = {error: new Error("not in allowed roles")}
    open()
    expect(screen.getByRole("alert").textContent).toBe(
        "integrationsScreen.voteNotifications.status.eventsLoadError: not in allowed roles"
    )
})

it("offers to send notifications again only when the election event has unsent ones", () => {
    mockEvents = {data: [{id: "event-1"}, {id: "event-2"}]}
    mockStatus = NOTHING_UNSENT
    open()
    expect(resend().disabled).toBe(true)
    choose("event-1")
    expect(resend().disabled).toBe(true)

    mockStatus = {...NOTHING_UNSENT, off: 7}
    choose("event-2")
    expect(screen.getByText("7")).toBeTruthy()
    expect(screen.queryByRole("dialog")).toBeNull()
    fireEvent.click(resend())
    expect(screen.getByRole("dialog").textContent).toBe("event-2")
})
