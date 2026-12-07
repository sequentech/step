// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import React from "react"
import type {StoryObj} from "@storybook/react-vite"
import {expect, waitFor, within} from "storybook/test"
import {EVENT_ID} from "@/__stories__/AdminStoryProvider"
import {STORY_IDS} from "@/__stories__/fixtures"
import type {WidgetMeta} from "@/__stories__/widgetStory"
import {MatchedVotersProvider, VoterNameCell} from "./VoterNameCell"
import {BOB_VOTER_ID, REGISTRY_VOTERS, applications} from "./__stories__/ApprovalsFixture"
import {
    ApprovalsScreen,
    listFilters,
    reads,
    setUpApprovals,
    type ApprovalServices,
} from "./__stories__/ApprovalsScreenFixture"

interface Scenario extends ApprovalServices {
    /** The signed-in administrator's Post labels; none for an unrestricted one. */
    userLabels?: string[]
    /** The permission label of the enrollments' Post; the event's election has none. */
    post: string | null
}

/** Bob's registry voter, with the middle name his enrollment left out. */
const VOTERS = REGISTRY_VOTERS.map((voter) =>
    voter.id === BOB_VOTER_ID
        ? {...voter, attributes: {...voter.attributes, middleName: ["Santos"]}}
        : voter
)

const meta = {
    title: "Admin/Approvals/VoterNameCell",
    component: VoterNameCell,
    args: {reads: "records", empty: false, voters: VOTERS, post: null},
    beforeEach: async ({args}) => {
        await setUpApprovals(args)
    },
    render: ({userLabels, post}) => {
        const records = applications().map((record) => ({...record, permission_label: post}))
        return (
            <ApprovalsScreen permissionLabels={userLabels}>
                <MatchedVotersProvider electionEventId={EVENT_ID} applications={records}>
                    <ul aria-label="Enrollments">
                        {records.map((record) => (
                            <li key={record.id}>
                                <VoterNameCell record={record} />
                            </li>
                        ))}
                    </ul>
                </MatchedVotersProvider>
            </ApprovalsScreen>
        )
    },
} satisfies WidgetMeta<Scenario>
export default meta
type Story = StoryObj<Scenario>

const MIDDLE_FROM_REGISTRY = "Middle name from voter list"

/** The page's matched voters, looked up in one call rather than one per row. */
export const MiddleNameFromTheRegistry: Story = {
    parameters: {widgets: ["MatchedVotersProvider"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Bob Santos Example")).toBeVisible()
        await expect(canvas.getByText(MIDDLE_FROM_REGISTRY)).toBeVisible()
        expect(listFilters("user")).toHaveLength(1)
        expect(listFilters("user")[0]).not.toHaveProperty("election_id")
        expect(listFilters("user")[0].user_ids).toContain(BOB_VOTER_ID)
    },
}

/**
 * A Post-limited administrator looks the matched voters up in the elections of the Posts
 * their labels reach, the only lookup harvest answers them (sequentech/meta#15728).
 */
export const PostLimited: Story = {
    args: {userLabels: ["post-1"]},
    parameters: {widgets: ["MatchedVotersProvider"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await expect(await canvas.findByText("Bob Santos Example")).toBeVisible()
        await expect(canvas.getByText(MIDDLE_FROM_REGISTRY)).toBeVisible()
        expect(listFilters("user")).toEqual([
            expect.objectContaining({
                election_id: STORY_IDS.election,
                authorized_to_election_alias: STORY_IDS.election,
                user_ids: expect.arrayContaining([BOB_VOTER_ID]),
            }),
        ])
    },
}

/** Without an election of the enrollments' Post in reach, the rows keep the enrolled names. */
export const PostOutOfReach: Story = {
    args: {userLabels: ["post-1"], post: "post-2"},
    parameters: {widgets: ["MatchedVotersProvider"]},
    play: async ({canvasElement}) => {
        const canvas = within(canvasElement)
        await waitFor(() => expect(reads("getList", "sequent_backend_election")).toHaveLength(1))
        await expect(await canvas.findByText("Bob Example")).toBeVisible()
        expect(canvas.queryByText(MIDDLE_FROM_REGISTRY)).toBeNull()
        expect(listFilters("user")).toEqual([])
    },
}
