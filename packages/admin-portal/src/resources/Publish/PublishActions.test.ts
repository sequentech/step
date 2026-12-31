/** @jest-environment jsdom */
// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import {fireEvent, render, screen} from "@testing-library/react"
import {PublishActions, PublishActionsProps} from "./PublishActions"
import {PublishStatus} from "./EPublishStatus"
import {EPublishActionsType, EPublishType} from "./EPublishType"

jest.mock("react-admin", () => ({
    Button: ({
        label,
        children,
        ...props
    }: React.ButtonHTMLAttributes<HTMLButtonElement> & {label: string}) =>
        require("react").createElement("button", props, label, children),
    useRecordContext: () => ({}),
}))
jest.mock("react-i18next", () => ({useTranslation: () => ({t: (key: string) => key})}))
jest.mock("@/providers/TenantContextProvider", () => ({useTenantStore: () => ["tenant"]}))
jest.mock("@/providers/AuthContextProvider", () => ({
    AuthContext: require("react").createContext({isAuthorized: () => true, isGoldUser: () => true}),
}))
jest.mock("./usePublishPermissions", () => ({
    usePublishPermissions: () => ({
        canPublishChanges: true,
        canPublishStartVoting: true,
        canPublishPauseVoting: true,
        canPublishStopVoting: true,
    }),
}))
jest.mock(
    "@sequentech/ui-essentials",
    () => ({
        Dialog: ({
            open,
            handleClose,
        }: {
            open: boolean
            handleClose: (confirmed: boolean) => void
        }) =>
            open
                ? require("react").createElement(
                      "button",
                      {onClick: () => handleClose(true)},
                      "Confirm publication"
                  )
                : null,
    }),
    {virtual: true}
)
jest.mock("@sequentech/ui-core", () => ({
    ...require("../../../../ui-core/src/types/CoreTypes"),
    ...require("../../../../ui-core/src/types/ElectionPresentation"),
}))
jest.mock("./PublishExport", () => ({__esModule: true, default: () => null}))
jest.mock("@/gql/graphql", () => ({
    VotingStatusChannel: {
        Online: "ONLINE",
        Kiosk: "KIOSK",
        EarlyVoting: "EARLY_VOTING",
        Telephone: "TELEPHONE",
    },
}))

it.each([PublishStatus.Stopped, PublishStatus.Paused, PublishStatus.Started])(
    "allows publishing changes in voting state %s",
    (status) => {
        const onGenerate = jest.fn()
        const channel = {is_channel_enabled: false} as PublishActionsProps["onlineModeEnabled"]
        render(
            React.createElement(PublishActions, {
                status,
                publishType: EPublishType.Election,
                type: EPublishActionsType.List,
                electionStatus: null,
                electionPresentation: null,
                changingStatus: false,
                onlineModeEnabled: channel,
                kioskModeEnabled: channel,
                earlyVotingEnabled: channel,
                telephoneVotingEnabled: channel,
                onGenerate,
            })
        )
        const button = screen.getByRole("button", {
            name: "publish.action.publish",
        }) as HTMLButtonElement
        expect(button.disabled).toBe(false)
        fireEvent.click(button)
        fireEvent.click(screen.getByRole("button", {name: "Confirm publication"}))
        expect(onGenerate).toHaveBeenCalledTimes(1)
    }
)

describe("The Publish History toolbar", () => {
    const channel = (enabled: boolean, status: string) =>
        ({is_channel_enabled: enabled, status}) as PublishActionsProps["onlineModeEnabled"]
    const renderToolbar = (online: PublishActionsProps["onlineModeEnabled"]) =>
        render(
            React.createElement(PublishActions, {
                status: PublishStatus.Started,
                publishType: EPublishType.Event,
                type: EPublishActionsType.List,
                electionStatus: null,
                electionPresentation: null,
                changingStatus: false,
                onlineModeEnabled: online,
                kioskModeEnabled: channel(false, "NOT_STARTED"),
                earlyVotingEnabled: channel(false, "NOT_STARTED"),
                telephoneVotingEnabled: channel(false, "NOT_STARTED"),
                onGenerate: jest.fn(),
            })
        )
    const button = (name: string) => screen.getByRole("button", {name}) as HTMLButtonElement

    it("shows only icons, each named by its action", () => {
        renderToolbar(channel(true, "OPEN"))
        const buttons = screen.getAllByRole("button")
        expect(buttons.map((element) => element.getAttribute("aria-label"))).toEqual([
            "publish.action.startVotingPeriod",
            "publish.action.pauseVotingPeriod",
            "publish.action.stopVotingPeriod",
            "publish.action.publish",
        ])
        expect(buttons.map((element) => element.textContent)).toEqual(["", "", "", ""])
    })

    it("shows the tooltip of a disabled button", async () => {
        renderToolbar(channel(true, "NOT_STARTED"))
        const stop = button("publish.action.stopVotingPeriod")
        expect(stop.disabled).toBe(true)
        fireEvent.mouseOver(stop.parentElement as HTMLElement)
        expect((await screen.findByRole("tooltip")).textContent).toBe(
            "publish.action.stopVotingPeriod"
        )
    })

    it("opens the menu of a voting button and still asks for confirmation", () => {
        renderToolbar(channel(true, "OPEN"))
        const stop = button("publish.action.stopVotingPeriod")
        expect(stop.getAttribute("aria-haspopup")).toBe("menu")
        expect(stop.getAttribute("aria-expanded")).toBe("false")
        fireEvent.click(stop)
        expect(stop.getAttribute("aria-expanded")).toBe("true")
        fireEvent.click(screen.getByText("publish.action.stopOnlineVoting"))
        expect(screen.getByText("Confirm publication")).toBeTruthy()
    })
})
