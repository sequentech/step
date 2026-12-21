// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, within} from "storybook/test"
import {EVENT_ID, TENANT_ID} from "@/__stories__/AdminStoryProvider"
import {STORY_IDS} from "@/__stories__/fixtures"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {AdmittedVoterLink} from "./AdmittedVoterLink"
import {BOB_VOTER_ID} from "./__stories__/ApprovalsFixture"
import {
    ApprovalsScreen,
    listFilters,
    setUpApprovals,
    type ApprovalServices,
} from "./__stories__/ApprovalsScreenFixture"

interface Scenario extends ApprovalServices {
    /** The signed-in administrator's Post labels; none for an unrestricted one. */
    userLabels?: string[]
    /** The permission label of the enrollment's Post; the event's election has none. */
    post: string | null
}

const meta = {
    title: "Admin/Approvals/AdmittedVoterLink",
    component: AdmittedVoterLink,
    args: {reads: "records", empty: false, post: null},
    argTypes: {registry: {control: "inline-radio", options: ["records", "loading", "error"]}},
    beforeEach: async ({args}) => {
        await setUpApprovals(args)
    },
    render: ({userLabels, post}) => (
        <ApprovalsScreen permissionLabels={userLabels}>
            <AdmittedVoterLink electionEventId={EVENT_ID} voterId={BOB_VOTER_ID} postLabel={post} />
        </ApprovalsScreen>
    ),
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const VOTER = "Robert Example (bob.example)"

export const EnrolledVoter: Story = {
    play: async ({canvasElement}) => {
        const voter = await within(canvasElement).findByRole("link", {name: VOTER})
        expect(voter).toHaveAttribute(
            "href",
            `/sequent_backend_election_event/${EVENT_ID}?tabId=voters&voter=bob.example`
        )
        expect(listFilters("user")).toEqual([
            {tenant_id: TENANT_ID, election_event_id: EVENT_ID, user_ids: [BOB_VOTER_ID]},
        ])
    },
}

/** A Post-limited administrator finds the voter in their Post's election (sequentech/meta#15728). */
export const PostLimited: Story = {
    args: {userLabels: ["post-1"]},
    play: async ({canvasElement}) => {
        await expect(await within(canvasElement).findByRole("link", {name: VOTER})).toBeVisible()
        expect(listFilters("user")).toEqual([
            {
                tenant_id: TENANT_ID,
                election_event_id: EVENT_ID,
                user_ids: [BOB_VOTER_ID],
                election_id: STORY_IDS.election,
                authorized_to_election_alias: STORY_IDS.election,
            },
        ])
    },
}

export const PostOutOfReach: Story = {
    args: {userLabels: ["post-1"], post: "post-2"},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText(
                "Your permission labels don't reach this enrollment's Post, so its voters can't be looked up in the registry."
            )
        ).toBeVisible()
        expect(listFilters("user")).toEqual([])
    },
}

export const LookupFails: Story = {
    args: {registry: "error"},
    play: async ({canvasElement}) => {
        await expect(
            await within(canvasElement).findByText("The registry could not be searched.")
        ).toBeVisible()
    },
}
