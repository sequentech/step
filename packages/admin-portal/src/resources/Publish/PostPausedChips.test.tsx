/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {render, screen} from "@testing-library/react"
import {PostPausedChips} from "./PostPausedChips"

jest.mock("@sequentech/ui-core", () => require("../../../../ui-core/src/types/CoreTypes"))
// The English labels, to check what an administrator reads.
jest.mock("react-i18next", () => {
    const {translations} = require("@/translations/en").default
    return {
        useTranslation: () => ({
            t: (key: string) =>
                key
                    .split(".")
                    .reduce<unknown>(
                        (node, part) => (node as Record<string, unknown> | undefined)?.[part],
                        translations
                    ) ?? key,
        }),
    }
})

const OPEN = "OPEN"
const PAUSED = "PAUSED"
const CLOSED = "CLOSED"

const renderChips = (
    election: Record<string, string>,
    event: Record<string, string>
): ReturnType<typeof render> =>
    render(
        <PostPausedChips
            electionStatus={
                election as React.ComponentProps<typeof PostPausedChips>["electionStatus"]
            }
            eventStatus={event as React.ComponentProps<typeof PostPausedChips>["eventStatus"]}
        />
    )

it("shows Paused on a paused Post", () => {
    renderChips({voting_status: PAUSED}, {voting_status: OPEN})
    expect(screen.getByText("Paused")).toBeTruthy()
    expect(screen.queryByText("Paused at event level")).toBeNull()
})

it("shows Paused at event level on an open Post of a paused event", () => {
    renderChips({voting_status: OPEN}, {voting_status: PAUSED})
    expect(screen.getByText("Paused at event level")).toBeTruthy()
    expect(screen.queryByText("Paused")).toBeNull()
})

it("reads the kiosk channel too", () => {
    renderChips(
        {voting_status: CLOSED, kiosk_voting_status: OPEN},
        {voting_status: CLOSED, kiosk_voting_status: PAUSED}
    )
    expect(screen.getByText("Paused at event level")).toBeTruthy()
})

it("shows no chip when the Post and the event are open", () => {
    const {container} = renderChips(
        {voting_status: OPEN, kiosk_voting_status: OPEN},
        {voting_status: OPEN, kiosk_voting_status: OPEN}
    )
    expect(container.innerHTML).toBe("")
})

it("shows no event chip on a closed Post of a paused event", () => {
    const {container} = renderChips({voting_status: CLOSED}, {voting_status: PAUSED})
    expect(container.innerHTML).toBe("")
})
