/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {fireEvent, render, screen, waitFor} from "@testing-library/react"
import type {Sequent_Backend_Election_Event} from "@/gql/graphql"
import {LockdownNowButton} from "./LockdownNowButton"

const prefix = "electionEventScreen.field.lockdownState.now."
let mockWrite: boolean
const mockManage = jest.fn()
const mockNotify = jest.fn()
const mockRefresh = jest.fn()
let mockIsGold: boolean
const mockReauthWithGold = jest.fn()
jest.mock("react-admin", () => ({
    useNotify: () => mockNotify,
    useRefresh: () => mockRefresh,
}))
jest.mock("@apollo/client", () => ({
    gql: (s: TemplateStringsArray) => s.join(""),
    useMutation: () => [mockManage, {loading: false}],
}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({
        tenantId: "tenant",
        isAuthorized: (_strict: boolean, tenant: string, role: string) =>
            tenant === "tenant" && role === "scheduled-event-write" && mockWrite,
        isGoldUser: () => mockIsGold,
        reauthWithGold: (redirectUri: string) => mockReauthWithGold(redirectUri),
    }),
}))
jest.mock("@/types/keycloak", () => ({
    IPermissions: {SCHEDULED_EVENT_WRITE: "scheduled-event-write"},
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("../ScheduledEvents/CreateScheduledEvent", () => ({
    EventProcessors: {
        START_LOCKDOWN_PERIOD: "START_LOCKDOWN_PERIOD",
        END_LOCKDOWN_PERIOD: "END_LOCKDOWN_PERIOD",
    },
}))

const event = {
    id: "event",
    tenant_id: "tenant",
    is_archived: false,
} as unknown as Sequent_Backend_Election_Event

beforeEach(() => {
    jest.clearAllMocks()
    mockWrite = true
    mockIsGold = true
    mockManage.mockReset().mockResolvedValue({data: {manage_election_dates: {}}})
})

const sentAfterConfirm = async (action: string) => {
    fireEvent.click(screen.getByRole("button", {name: prefix + action}))
    expect(mockManage).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole("button", {name: prefix + action + "Ok"}))
    await waitFor(() => expect(mockManage).toHaveBeenCalledTimes(1))
    return mockManage.mock.calls[0][0].variables
}

it("locks down now: a START_LOCKDOWN_PERIOD at the current instant, after confirmation", async () => {
    const before = Date.now()
    render(<LockdownNowButton event={event} locked={false} />)
    expect(screen.queryByRole("button", {name: prefix + "end"})).toBeNull()
    const variables = await sentAfterConfirm("start")
    expect(variables).toMatchObject({
        electionEventId: "event",
        electionId: null,
        eventProcessor: "START_LOCKDOWN_PERIOD",
    })
    const at = Date.parse(variables.scheduledDate)
    expect(at).toBeGreaterThanOrEqual(before)
    expect(at).toBeLessThanOrEqual(Date.now())
    await waitFor(() =>
        expect(mockNotify).toHaveBeenCalledWith(prefix + "startScheduled", {type: "info"})
    )
    expect(mockRefresh).toHaveBeenCalled()
})

it("ends lockdown now: an END_LOCKDOWN_PERIOD at the current instant", async () => {
    render(<LockdownNowButton event={event} locked />)
    expect(screen.queryByRole("button", {name: prefix + "start"})).toBeNull()
    const variables = await sentAfterConfirm("end")
    expect(variables.eventProcessor).toBe("END_LOCKDOWN_PERIOD")
    expect(variables.electionId).toBeNull()
})

it("cancelling the confirmation schedules nothing", () => {
    render(<LockdownNowButton event={event} locked={false} />)
    fireEvent.click(screen.getByRole("button", {name: prefix + "start"}))
    fireEvent.click(screen.getByRole("button", {name: "common.label.cancel"}))
    expect(mockManage).not.toHaveBeenCalled()
})

it("asks for a fresh gold login before scheduling", async () => {
    mockIsGold = false
    render(<LockdownNowButton event={event} locked={false} />)
    fireEvent.click(screen.getByRole("button", {name: prefix + "start"}))
    fireEvent.click(screen.getByRole("button", {name: prefix + "startOk"}))
    await waitFor(() => expect(mockReauthWithGold).toHaveBeenCalledWith(window.location.href))
    expect(mockManage).not.toHaveBeenCalled()
})

it("shows the server's refusal", async () => {
    mockManage.mockResolvedValue({data: {manage_election_dates: {error_msg: "refused"}}})
    render(<LockdownNowButton event={event} locked />)
    await sentAfterConfirm("end")
    await waitFor(() => expect(mockNotify).toHaveBeenCalledWith("refused", {type: "error"}))
})

it("needs scheduled-event-write and an active event", () => {
    mockWrite = false
    const {container, rerender} = render(<LockdownNowButton event={event} locked={false} />)
    expect(container.innerHTML).toBe("")
    mockWrite = true
    rerender(<LockdownNowButton event={{...event, is_archived: true}} locked={false} />)
    expect(container.innerHTML).toBe("")
})
