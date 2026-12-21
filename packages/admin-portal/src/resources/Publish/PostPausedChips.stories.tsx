// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// VOTE-FREEZE: a Post says it is paused, on its own or because its event is,
// on either voting channel. The Publish header and the elections list show it.
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {EVotingStatus, type IElectionEventStatus, type IElectionStatus} from "@sequentech/ui-core"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {PostPausedChips} from "./PostPausedChips"

interface Scenario {
    electionStatus: Partial<IElectionStatus>
    eventStatus: Partial<IElectionEventStatus>
}

const statusOptions = {control: "object"} as const

const meta = {
    title: "Admin/Publish/PostPausedChips",
    component: PostPausedChips,
    args: {
        electionStatus: {voting_status: EVotingStatus.PAUSED},
        eventStatus: {voting_status: EVotingStatus.OPEN},
    },
    argTypes: {electionStatus: statusOptions, eventStatus: statusOptions},
    render: ({electionStatus, eventStatus}) => (
        <PostPausedChips electionStatus={electionStatus} eventStatus={eventStatus} />
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

/** The chips' labels, in the order shown. */
const chips = (canvasElement: HTMLElement) =>
    Array.from(canvasElement.querySelectorAll(".post-paused-chips .MuiChip-label")).map(
        (label) => label.textContent
    )

/** The Post's own voting is paused. */
export const PausedPost: Story = {
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByText("Paused")).toBeVisible()
        await expect(chips(canvasElement)).toEqual(["Paused"])
    },
}

/** The Post is open, but its event is paused: the Post's voters can't vote either. */
export const PausedAtEventLevel: Story = {
    args: {
        electionStatus: {voting_status: EVotingStatus.OPEN},
        eventStatus: {voting_status: EVotingStatus.PAUSED},
    },
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByText("Paused at event level")).toBeVisible()
        await expect(chips(canvasElement)).toEqual(["Paused at event level"])
    },
}

/** The kiosk channel counts too: paused online at the Post, and at the event for kiosks. */
export const BothOnDifferentChannels: Story = {
    args: {
        electionStatus: {
            voting_status: EVotingStatus.PAUSED,
            kiosk_voting_status: EVotingStatus.OPEN,
        },
        eventStatus: {
            voting_status: EVotingStatus.OPEN,
            kiosk_voting_status: EVotingStatus.PAUSED,
        },
    },
    play: async ({canvasElement}) => {
        await expect(chips(canvasElement)).toEqual(["Paused", "Paused at event level"])
    },
}

/** A closed Post of a paused event shows nothing: the event's pause does not reach it. */
export const ClosedPostOfPausedEvent: Story = {
    args: {
        electionStatus: {voting_status: EVotingStatus.CLOSED},
        eventStatus: {voting_status: EVotingStatus.PAUSED},
    },
    play: async ({canvasElement}) => {
        expect(canvasElement.querySelector(".post-paused-chips")).toBeNull()
        expect(within(canvasElement).queryByText(/Paused/)).toBeNull()
    },
}

/** An open Post of an open event shows nothing. */
export const NotPaused: Story = {
    args: {
        electionStatus: {voting_status: EVotingStatus.OPEN},
        eventStatus: {voting_status: EVotingStatus.OPEN},
    },
    play: async ({canvasElement}) => {
        expect(canvasElement.querySelector(".post-paused-chips")).toBeNull()
    },
}
