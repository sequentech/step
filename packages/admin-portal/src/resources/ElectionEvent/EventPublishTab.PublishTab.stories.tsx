// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The event's ordinary Publish tab: its seal banner and Publish, with "Lock
// down now" on Publish's toolbar for a user who may schedule it (meta#15804).
// Publish and its toolbar have their own sections; their reads stay loading here.
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {RecordContextProvider} from "react-admin"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import {eventRecord} from "@/__stories__/fixtures"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {SigningProvider} from "@/components/signing/SigningProvider"
import {IPermissions} from "@/types/keycloak"
import {PublishTab} from "./EventPublishTab"
import {answerOrPending, readsOf, recordsOrPending} from "./__stories__/ElectionEventFixture"
import {idleSigningApi} from "./Signatures/__stories__/SignaturesFixture"
// Publish loads lazily; load it with the stories, as the event tabs' stories do.
import "@/resources/Publish/Publish"

interface Scenario {
    /** Whether the user may schedule the event's lockdown. */
    schedules: boolean
}

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof recordsOrPending>
const signingApi = idleSigningApi()

/** Publish's reads load lazily, which a cold dev server serves slowly. */
const LAZY_LOAD_MS = 10_000

const meta = {
    title: "Admin/Election event/PublishTab",
    component: PublishTab,
    args: {schedules: true},
    beforeEach: async () => {
        data = recordsOrPending({sequent_backend_election_event: [eventRecord()]})
        graphql = graphqlBoundary(answerOrPending(), {schema: true})
        await graphql.ready
    },
    render: ({schedules}) => (
        <AdminStoryProvider
            boundary={graphql}
            dataProvider={data.provider}
            roles={[
                IPermissions.ELECTION_EVENT_PUBLISH_TAB,
                IPermissions.PUBLISH_READ,
                ...(schedules ? [IPermissions.SCHEDULED_EVENT_WRITE] : []),
            ]}
        >
            {/* The portal mounts the signing widget around every screen. */}
            <SigningProvider api={signingApi}>
                <RecordContextProvider value={eventRecord()}>
                    <PublishTab />
                </RecordContextProvider>
            </SigningProvider>
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const lockdownNow = () => String(i18n.t("electionEventScreen.field.lockdownState.now.start"))

/** Publish shows the event's publications, read as the tab mounts. */
async function publishShown(canvasElement: HTMLElement) {
    await expect(
        await within(canvasElement).findByText("Publish History", {}, {timeout: LAZY_LOAD_MS})
    ).toBeVisible()
    expect(readsOf(data)).toContain("getList sequent_backend_ballot_publication")
}

/** Lock down now sits on Publish's toolbar, once. */
export const SchedulerGetsLockdownOnTheToolbar: Story = {
    play: async ({canvasElement}) => {
        await publishShown(canvasElement)
        const [button, ...others] = await within(canvasElement).findAllByRole("button", {
            name: lockdownNow(),
        })
        expect(others).toEqual([])
        expect(button.closest(".list-actions")).not.toBeNull()
        expect(graphql.calls.filter(({name}) => name === "ManageElectionDates")).toEqual([])
    },
}

/** A publisher who may not schedule the event sees Publish without Lock down now. */
export const PublisherWhoMayNotSchedule: Story = {
    args: {schedules: false},
    play: async ({canvasElement}) => {
        await publishShown(canvasElement)
        expect(within(canvasElement).queryByRole("button", {name: lockdownNow()})).toBeNull()
    },
}
