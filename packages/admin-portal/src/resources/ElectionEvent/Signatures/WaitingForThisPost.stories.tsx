// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, userEvent, waitFor, within} from "storybook/test"
import {i18n} from "@sequentech/ui-core"
import {
    AdminStoryProvider,
    EVENT_ID,
    TENANT_ID,
    graphqlBoundary,
} from "@/__stories__/AdminStoryProvider"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {fakeApi, makePanel} from "@/components/signing/__stories__/fixtures"
import {IPermissions} from "@/types/keycloak"
import {WaitingForThisPost} from "./WaitingForThisPost"
import {
    Organization,
    applyOverrides,
    organizationOf,
    signingHandlers,
    signingRecords,
    userIdOf,
} from "./__stories__/SignaturesFixture"

interface Scenario {
    /** The signed-in member, by username. */
    username: string
    /** What they hold: sign permissions, never the Signatures tab. */
    permissions: IPermissions[]
    /** The Post whose page shows the notices, by its position in the event. */
    post: number
}

/** An SBEI of the overseas event: the Post actions, without the Signatures tab. */
const SBEI = [
    IPermissions.ELECTION_EVENT_READ,
    IPermissions.SIGN_OPEN_VOTING,
    IPermissions.SIGN_CLOSE_VOTING,
    IPermissions.SIGN_GENERATE_ELECTION_RETURNS,
]

const overseas = () => organizationOf(Organization.Overseas)

let graphql: ReturnType<typeof graphqlBoundary>
let data: ReturnType<typeof signingRecords>
let signingApi: ReturnType<typeof fakeApi>

const meta = {
    title: "Admin/Election event/Signatures/WaitingForThisPost",
    component: WaitingForThisPost,
    args: {username: "sbei-wellington-1", permissions: SBEI, post: 1},
    beforeEach: async ({args}) => {
        const organization = overseas()
        signingApi = fakeApi(await makePanel({}))
        graphql = graphqlBoundary(signingHandlers(organization, {roles: args.permissions}))
        data = signingRecords(organization)
        return applyOverrides(organization)
    },
    render: ({username, permissions, post}) => (
        <AdminStoryProvider
            boundary={graphql}
            dataProvider={data.provider}
            roles={permissions}
            auth={{
                isAuthenticated: true,
                userId: userIdOf(username),
                username,
                tenantId: TENANT_ID,
            }}
            signingApi={signingApi}
        >
            <WaitingForThisPost electionEventId={EVENT_ID} electionId={overseas().posts[post].id} />
        </AdminStoryProvider>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const label = (key: string, options?: Record<string, unknown>) => i18n.t(`signing.${key}`, options)

/** The notices shown, by their request id. */
const notices = (canvasElement: HTMLElement): HTMLElement[] =>
    Array.from(canvasElement.querySelectorAll<HTMLElement>("[data-request]"))

/** Waits long enough for the waiting requests to have loaded. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 200))

export const SignedByMe: Story = {
    parameters: {widgets: ["WaitingNotices"]},
    play: async ({canvasElement}) => {
        // Wellington's close voting, which this member signed: one of two.
        const [closing] = overseas().requests
        const canvas = within(canvasElement)
        await expect(
            await canvas.findByText(
                label("waiting.postNoticeSigned", {
                    action: label("actions.close-voting.short"),
                    count: 1,
                    total: closing.required,
                    code: closing.code,
                })
            )
        ).toBeVisible()
        expect(notices(canvasElement).map((notice) => notice.dataset.request)).toEqual([closing.id])

        // Its button opens the request's panel.
        await userEvent.click(canvas.getByRole("button", {name: label("waiting.open")}))
        await waitFor(() => expect(signingApi.getRequest).toHaveBeenCalledWith(closing.id))
    },
}

export const ToSign: Story = {
    args: {username: "sbei-madrid-2", post: 0},
    parameters: {widgets: ["WaitingNotices"]},
    play: async ({canvasElement}) => {
        // Madrid's election returns, not yet signed by anyone; Madrid's
        // executed and cancelled requests aren't waiting.
        const returns = overseas().requests[1]
        await expect(
            await within(canvasElement).findByText(
                label("waiting.postNotice", {
                    action: label("actions.generate-election-returns.short"),
                    count: 0,
                    total: returns.required,
                    code: returns.code,
                })
            )
        ).toBeVisible()
        expect(notices(canvasElement).map((notice) => notice.dataset.request)).toEqual([returns.id])
    },
}

export const OnlyExpired: Story = {
    args: {username: "sbei-dili-1", post: 2},
    play: async ({canvasElement}) => {
        // Dili's only waiting request is past its time: no notice.
        await settle()
        expect(notices(canvasElement)).toEqual([])
    },
}

export const WithoutSignPermission: Story = {
    args: {permissions: [IPermissions.ELECTION_EVENT_READ, IPermissions.SIGNING_REQUESTS_READ]},
    play: async ({canvasElement}) => {
        // Nothing the user can sign: no notice, and no query.
        await settle()
        expect(notices(canvasElement)).toEqual([])
        expect(graphql.calls.filter(({name}) => name === "SigningWaitingRequests")).toEqual([])
    },
}
