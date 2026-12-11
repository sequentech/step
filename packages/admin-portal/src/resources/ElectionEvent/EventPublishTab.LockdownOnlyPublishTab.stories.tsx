// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The event's Publish tab for a user who may schedule the event's lockdown but
// has no Publish tab: "Lock down now" alone, and nothing of Publish (meta#15804).
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {RecordContextProvider} from "react-admin"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, EVENT_ID, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {eventRecord} from "@/__stories__/fixtures"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {IPermissions} from "@/types/keycloak"
import {LockdownOnlyPublishTab} from "./EventPublishTab"
import {readsOf, recordsOrPending} from "./__stories__/ElectionEventFixture"

interface Scenario {
    /** The signed-in user's roles. */
    roles: string[]
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof recordsOrPending>

const meta = {
    title: "Admin/Election event/LockdownOnlyPublishTab",
    component: LockdownOnlyPublishTab,
    args: {roles: [IPermissions.SCHEDULED_EVENT_WRITE]},
    beforeEach: async () => {
        // Any read, such as the event's publications, would stay loading and be recorded.
        data = recordsOrPending()
        graphql = graphqlBoundary(
            {
                ManageElectionDates: () => ({data: {manage_election_dates: {error_msg: null}}}),
            },
            {schema: true}
        )
        await graphql.ready
    },
    render: ({roles}) => (
        <AdminStoryProvider
            boundary={graphql}
            dataProvider={data.provider}
            roles={roles}
            auth={{isGoldUser: () => true}}
        >
            <RecordContextProvider value={eventRecord()}>
                <LockdownOnlyPublishTab />
            </RecordContextProvider>
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const now = (key: string) => String(i18n.t(`electionEventScreen.field.lockdownState.now.${key}`))
const scheduled = () => graphql.calls.filter(({name}) => name === "ManageElectionDates")

/** The tab holds Lock down now alone, which schedules the lockdown after a confirmation. */
export const LockDownNow: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        const button = canvas.getByRole("button", {name: now("start")})
        expect(canvas.getAllByRole("button")).toEqual([button])
        expect(canvas.queryByText("Publish History")).toBeNull()

        await userEvent.click(button)
        const dialog = await within(document.body).findByRole("dialog")
        await expect(dialog).toHaveTextContent(now("startConfirm"))
        expect(scheduled()).toEqual([])
        await userEvent.click(within(dialog).getByRole("button", {name: now("startOk")}))
        await waitFor(() => expect(scheduled()).toHaveLength(1))
        expect(scheduled()[0].variables).toEqual({
            electionEventId: EVENT_ID,
            electionId: null,
            eventProcessor: "START_LOCKDOWN_PERIOD",
            scheduledDate: expect.any(String),
        })
        const notice = await within(document.body).findByText(now("startScheduled"), {
            selector: ".MuiSnackbarContent-message",
        })
        await waitFor(() => expect(notice).toBeVisible())
        // No publication, seal or other record of Publish was read.
        expect(readsOf(data)).toEqual([])
        expect(graphql.calls.map(({name}) => name)).toEqual(["ManageElectionDates"])
    },
}
