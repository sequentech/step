/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {MockedProvider} from "@apollo/client/testing"
import {fireEvent, render, screen, waitFor} from "@testing-library/react"
import {GET_VOTE_NOTIFICATION_SETTINGS} from "@/queries/GetVoteNotificationSettings"
import {SAVE_VOTE_NOTIFICATION_SETTINGS} from "@/queries/SaveVoteNotificationSettings"
import {SettingsVoteNotifications} from "./SettingsVoteNotifications"

jest.mock("react-admin", () => ({useNotify: () => jest.fn(), useRefresh: () => jest.fn()}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("./VoteNotifications/VoteNotificationStatusPanel", () => ({
    VoteNotificationStatusPanel: () => null,
}))

const SAVE_MS = 50

const settings = {
    policy: "enabled",
    keys: [],
    webhook: {endpoint: "https://receiver.test", issuer: "platform", audience: "receiver"},
}
const output = {settings, keys: []}

const openControls = () =>
    ["textbox", "spinbutton", "combobox"]
        .flatMap((role) => screen.getAllByRole(role))
        .concat(screen.getByRole("button", {name: /importButton/}))
        .filter((control) => !control.matches(":disabled, [aria-disabled=true]"))

it("locks the form while its settings are being saved", async () => {
    const mocks = [
        {
            request: {query: GET_VOTE_NOTIFICATION_SETTINGS},
            result: {data: {vote_notification_settings: output}},
        },
        {
            request: {query: SAVE_VOTE_NOTIFICATION_SETTINGS, variables: {settings}},
            result: {data: {save_vote_notification_settings: output}},
            delay: SAVE_MS,
        },
    ]
    render(
        React.createElement(
            MockedProvider,
            {mocks, addTypename: false},
            React.createElement(SettingsVoteNotifications, {tenantId: "tenant"})
        )
    )
    const save = await screen.findByRole("button", {
        name: "integrationsScreen.voteNotifications.save",
    })
    const editable = openControls().length
    expect(editable).toBeGreaterThan(0)

    fireEvent.click(save)
    await waitFor(() => expect(openControls()).toEqual([]))
    await waitFor(() => expect(openControls()).toHaveLength(editable))
})
