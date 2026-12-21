// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import type {IRetainedSignedClose} from "@/types/lifecycle"
import {RetainedSignedCloses} from "./RetainedSignedCloses"
import {overseasConfiguration} from "./__fixtures__/configurations"
import {signedClosePattern} from "./__fixtures__/signedClosePattern"

const post = overseasConfiguration().elections[0]
// An event-wide close signed for the next year, with the scheduler's default
// channels for a row that names none.
const close: IRetainedSignedClose = {
    scheduled_event_id: "55555555-5555-4555-8555-000000000021",
    election_id: post.id,
    fingerprint: "signed-close-fixture",
    scheduled_at: "2027-12-20T09:00:00Z",
    channels: ["ONLINE", "KIOSK"],
    authorized_by: {
        request_id: "signed-configuration",
        code: "SCHEDULE-2",
        signers: ["Schedule trustee", "Second trustee"],
    },
}
const signed = {code: "SCHEDULE-2", signers: "Schedule trustee, Second trustee"}
const channelsText = (...names: Array<string>) =>
    i18n.t("lifecycle.signedClose.channels", {
        channels: names.map((name) => i18n.t(`common.channel.${name}`)).join(", "),
    })

interface Scenario {
    /** The Post's `status` column. */
    status: Record<string, string>
    /** The Post's `voting_channels` column. */
    votingChannels: Record<string, boolean> | null
    /** The close's channels; null leaves the scope unset. */
    channels: Array<string> | null
    processed: boolean
    unavailable: boolean
}
let boundary: ReturnType<typeof graphqlBoundary>
const meta = {
    title: "Admin/Timezones/RetainedSignedCloses",
    component: RetainedSignedCloses,
    args: {
        status: {voting_status: "OPEN"},
        votingChannels: {online: true},
        channels: ["ONLINE", "KIOSK"],
        processed: false,
        unavailable: false,
    },
    beforeEach: () => {
        boundary = graphqlBoundary({})
    },
    render: ({status, votingChannels, channels, processed, unavailable}) => (
        <AdminStoryProvider boundary={boundary}>
            <RetainedSignedCloses
                closes={[
                    {
                        ...close,
                        channels,
                        fired_at: processed ? "2027-12-20T09:00:04Z" : undefined,
                    },
                ]}
                electionOf={() => ({status, voting_channels: votingChannels})}
                zoneOf={() => "Asia/Manila"}
                nameOf={() => "Post"}
                unavailable={unavailable}
            />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

export const OpenPostListsOnlyItsEnabledChannels: Story = {
    parameters: {widgets: ["RetainedSignedCloseNotice"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(
            canvas.getByText(signedClosePattern("lifecycle.signedClose.notice", signed))
        ).toBeVisible()
        await expect(canvas.getByText(channelsText("online"))).toBeVisible()
        await expect(canvas.queryByText(new RegExp(i18n.t("common.channel.kiosk")))).toBeNull()
    },
}
export const ClosedPostShowsNoNotice: Story = {
    args: {status: {voting_status: "CLOSED"}},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.queryByTestId("retained-signed-closes")).toBeNull()
        await expect(
            canvas.queryByText(signedClosePattern("lifecycle.signedClose.notice", signed))
        ).toBeNull()
    },
}
export const NoScopeCoversEveryEnabledChannel: Story = {
    args: {
        status: {voting_status: "OPEN", kiosk_voting_status: "NOT_STARTED"},
        votingChannels: {online: true, kiosk: true},
        channels: null,
    },
    parameters: {widgets: ["RetainedSignedCloseNotice"]},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).getByText(channelsText("online", "kiosk"))).toBeVisible()
    },
}
export const RetainedListUnavailable: Story = {
    args: {processed: true, unavailable: true, status: {voting_status: "CLOSED"}},
    parameters: {widgets: ["RetainedSignedCloseNotice"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(canvas.getByText(i18n.t("lifecycle.signedClose.unavailable"))).toBeVisible()
        await expect(
            canvas.getByText(signedClosePattern("lifecycle.signedClose.result", signed))
        ).toBeVisible()
    },
}
