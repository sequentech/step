/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import {render, screen} from "@testing-library/react"
import {VoteNotificationStatusPanel} from "./VoteNotificationStatusPanel"

jest.mock("@apollo/client", () => ({
    gql: () => ({}),
    useApolloClient: () => ({}),
    useQuery: () => ({loading: false}),
}))
jest.mock("react-admin", () => ({
    useGetList: () => ({isLoading: false, error: new Error("not in allowed roles")}),
    useNotify: () => jest.fn(),
}))
jest.mock("react-i18next", () => ({
    useTranslation: () => ({
        t: (key: string, options?: {error: string}) => (options ? `${key}: ${options.error}` : key),
    }),
}))
jest.mock("@/hooks/useAliasRenderer", () => ({useAliasRenderer: () => jest.fn()}))

it("says why the election events could not be listed", () => {
    render(React.createElement(VoteNotificationStatusPanel, {tenantId: "tenant"}))
    expect(screen.getByRole("alert").textContent).toBe(
        "integrationsScreen.voteNotifications.status.eventsLoadError: not in allowed roles"
    )
})
