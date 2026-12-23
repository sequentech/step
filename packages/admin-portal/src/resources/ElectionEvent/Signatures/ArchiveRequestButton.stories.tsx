// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {AdminStoryProvider, graphqlBoundary} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {SigningRequestStatus} from "@/lib/signing/types"
import {ArchiveRequestButton} from "./ArchiveRequestButton"

const EVENT_ID = "6d8f4d1e-2d6e-4b4f-9c33-0f2c4a1b7e01"
const REQUEST_ID = "1f0c2b7a-5a9e-4a51-8f43-2c6f8f2d9a10"

interface Scenario {
    status: SigningRequestStatus
    archived: boolean
}

let graphql: ReturnType<typeof graphqlBoundary>

const meta = {
    title: "Admin/Election event/Signatures/ArchiveRequestButton",
    component: ArchiveRequestButton,
    args: {status: SigningRequestStatus.Executed, archived: false},
    beforeEach: () => {
        graphql = graphqlBoundary({
            SigningArchiveRequest: () => ({
                data: {signingArchive: {request_id: REQUEST_ID, outcome: "changed"}},
            }),
            GetSigningRequests: () => ({data: {sequent_backend_signing_request: []}}),
        })
    },
    render: ({status, archived}) => (
        <AdminStoryProvider boundary={graphql}>
            <ArchiveRequestButton
                electionEventId={EVENT_ID}
                request={{
                    id: REQUEST_ID,
                    status,
                    archived_at: archived ? "2028-05-08T09:00:00Z" : null,
                }}
            />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const archiveCalls = () =>
    graphql.calls
        .filter(({name}) => name === "SigningArchiveRequest")
        .map(({variables, headers}) => ({variables, role: headers["x-hasura-role"]}))

/** A finished request is archived with the cancel permission's role. */
export const ArchivesAFinishedRequest: Story = {
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(
            await canvas.findByRole("button", {name: i18n.t("signing.requests.archive")})
        )
        await waitFor(() =>
            expect(archiveCalls()).toEqual([
                {
                    variables: {
                        election_event_id: EVENT_ID,
                        request_id: REQUEST_ID,
                        change: "archive",
                    },
                    role: "signing-requests-cancel",
                },
            ])
        )
    },
}

/** An archived request is brought back. */
export const RestoresAnArchivedRequest: Story = {
    args: {archived: true},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await userEvent.click(
            await canvas.findByRole("button", {name: i18n.t("signing.requests.unarchive")})
        )
        await waitFor(() => expect(archiveCalls()[0]?.variables.change).toBe("unarchive"))
    },
}

/** A waiting request may still need signatures: nothing is offered. */
export const OffersNothingWhileWaiting: Story = {
    args: {status: SigningRequestStatus.Waiting},
    play: async ({canvasElement}) => {
        await expect(within(canvasElement).queryByRole("button")).toBeNull()
    },
}
