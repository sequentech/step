/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {act, fireEvent, render, screen} from "@testing-library/react"
import {
    hasUnsentNotifications,
    ResendVoteNotificationsDialog,
} from "./ResendVoteNotificationsDialog"
import {IVoteNotificationStatus} from "./types"

const TASK = {data: {resend_vote_notifications: {task_execution: {id: "task-1"}}}}

const mockResend = jest.fn()
const mockAddWidget = jest.fn(() => ({identifier: "widget-1"}))
const mockSetWidgetTaskId = jest.fn()
jest.mock("@apollo/client", () => ({
    gql: () => ({}),
    useMutation: () => [mockResend, {loading: false}],
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {error: string}) => (options ? `${key}: ${options.error}` : key),
    }),
}))
jest.mock("@/providers/WidgetsContextProvider", () => ({
    useWidgetStore: () => [mockAddWidget, mockSetWidgetTaskId],
}))

const status = (unsent: Partial<IVoteNotificationStatus>): IVoteNotificationStatus => ({
    pending: 1,
    delivered: 1,
    failed: 0,
    expired: 0,
    not_due: 1,
    off: 0,
    ...unsent,
})

const onClose = jest.fn()
const onResent = jest.fn()
const open = (unsent: Partial<IVoteNotificationStatus>) =>
    render(
        React.createElement(ResendVoteNotificationsDialog, {
            electionEventId: "event",
            status: status(unsent),
            onClose,
            onResent,
        })
    )
const option = (unsent: string) =>
    screen.getByRole("checkbox", {name: new RegExp(`status\\.${unsent}`)}) as HTMLInputElement
const submit = () => screen.getByRole("button", {name: /resend\.button/}) as HTMLButtonElement
const send = () => act(async () => void fireEvent.click(submit()))

beforeEach(() => {
    jest.clearAllMocks()
    mockResend.mockResolvedValue(TASK)
})

it("knows whether some notification can be sent again", () => {
    expect(hasUnsentNotifications(status({}))).toBe(false)
    for (const unsent of [{failed: 1}, {expired: 1}, {off: 1}]) {
        expect(hasUnsentNotifications(status(unsent))).toBe(true)
    }
})

it("sends again what was refused or expired, unless told otherwise", async () => {
    open({failed: 2, expired: 3, off: 4})
    expect([option("failed").checked, option("expired").checked]).toEqual([true, true])
    expect(option("off").checked).toBe(false)
    await send()
    expect(mockResend).toHaveBeenCalledWith({
        variables: {electionEventId: "event", unsent: ["failed", "expired"]},
    })
    expect(mockSetWidgetTaskId).toHaveBeenCalledWith("widget-1", "task-1", onResent)
    expect(onClose).toHaveBeenCalled()
})

it("sends again only what is chosen among what there is", async () => {
    open({failed: 2, off: 4})
    expect([option("expired").checked, option("expired").disabled]).toEqual([false, true])
    fireEvent.click(option("failed"))
    expect(submit().disabled).toBe(true)
    fireEvent.click(option("off"))
    await send()
    expect(mockResend).toHaveBeenCalledWith({
        variables: {electionEventId: "event", unsent: ["off"]},
    })
})

it.each([
    ["is refused", () => mockResend.mockRejectedValue(new Error("they are off")), "they are off"],
    [
        "has no answer",
        () => mockResend.mockResolvedValue({data: {resend_vote_notifications: null}}),
        "integrationsScreen.voteNotifications.noAnswer",
    ],
])("stays open and says why when the request %s", async (_case, prepare, reason) => {
    prepare()
    open({failed: 2})
    await send()
    expect(screen.getByRole("alert").textContent).toBe(
        `integrationsScreen.voteNotifications.resend.error: ${reason}`
    )
    expect(mockAddWidget).not.toHaveBeenCalled()
    expect(onClose).not.toHaveBeenCalled()
})
